//! Screen capture through `org.freedesktop.portal.ScreenCast` and PipeWire.
//!
//! The portal session lives on a thread of its own: the portal ends it together with its D-Bus
//! connection, and someone may take any time to answer the portal's dialog.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::os::fd::OwnedFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use link_protocol::{CaptureState, DisplayInfo};
use tokio::sync::oneshot;
use tokio::time::timeout;
use zbus::proxy::SignalStream;
use zbus::zvariant::{DynamicType, ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, Proxy};

use super::pipewire_dl::{self, PipeWireVideoReceiver};
use super::session_lock::LockProbe;
use crate::{
    CaptureArcStatus, CaptureError, CaptureStatus, RawFrame, ScreenCapturer, SetupProgress,
};

const PORTAL_DEST: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const SCREENCAST_IFACE: &str = "org.freedesktop.portal.ScreenCast";
const SESSION_IFACE: &str = "org.freedesktop.portal.Session";
const REQUEST_IFACE: &str = "org.freedesktop.portal.Request";
const RESTORE_TOKEN_FILE: &str = "wayland_portal_token";

const CALL_TIMEOUT: Duration = Duration::from_secs(10);
/// The first call may have to start the portal.
const FIRST_CALL_TIMEOUT: Duration = Duration::from_secs(25);

type Wakeup = Arc<dyn Fn() + Send + Sync>;

/// Why a portal capture could not be set up.
#[derive(Debug)]
pub enum SetupError {
    /// This desktop has no ScreenCast portal, so trying again is pointless.
    NoPortal(String),
    Failed(CaptureError),
}

impl From<CaptureError> for SetupError {
    fn from(e: CaptureError) -> Self {
        Self::Failed(e)
    }
}

impl From<SetupError> for CaptureError {
    fn from(e: SetupError) -> Self {
        match e {
            SetupError::NoPortal(reason) => Self::Unavailable(reason),
            SetupError::Failed(e) => e,
        }
    }
}

/// What the setup depends on. Tests use a private bus and short waits.
struct PortalEnv {
    /// `None` is the session bus of the user.
    bus: Option<String>,
    token_dir: Option<PathBuf>,
    needs_pipewire: bool,
    ask_logind: bool,
    /// How often the lock state is checked and `SetupProgress` is called.
    interval: Duration,
    /// How long an abandoned setup may go on to receive its new restore token.
    rescue: Duration,
    /// Held while a restore token is in use, because it works only once.
    turn: Arc<tokio::sync::Mutex<()>>,
}

impl PortalEnv {
    fn user_session() -> Self {
        static TURN: LazyLock<Arc<tokio::sync::Mutex<()>>> = LazyLock::new(Arc::default);
        Self {
            bus: None,
            token_dir: default_config_dir(),
            needs_pipewire: true,
            ask_logind: true,
            interval: Duration::from_millis(900),
            rescue: Duration::from_secs(3),
            turn: Arc::clone(&TURN),
        }
    }
}

/// Why a running session ended, and whom to wake when it does.
#[derive(Default)]
struct SessionEnd {
    reason: OnceLock<String>,
    wakeup: Mutex<Option<Wakeup>>,
}

impl SessionEnd {
    fn set(&self, reason: &str) {
        tracing::warn!("screen capture session ended: {reason}");
        let _ = self.reason.set(reason.to_string());
        let wakeup = self.wakeup.lock().ok().and_then(|w| w.clone());
        if let Some(wakeup) = wakeup {
            wakeup();
        }
    }

    fn check(&self) -> Result<(), CaptureError> {
        match self.reason.get() {
            Some(reason) => Err(CaptureError::Lost(reason.clone())),
            None => Ok(()),
        }
    }
}

struct PortalStream {
    display: DisplayInfo,
    /// Width in desktop coordinates. Scaled monitors have more pixels than that.
    logical_width: Option<u32>,
    receiver: PipeWireVideoReceiver,
    last_seq: u64,
}

/// `size` is the picture in pixels, while the portal reports position and size of a monitor in
/// desktop coordinates. `scale` is the factor between them.
fn apply_frame_size(display: &mut DisplayInfo, logical_width: Option<u32>, size: (u32, u32)) {
    let (width, height) = size;
    if width == 0 || height == 0 {
        return;
    }
    display.width = width;
    display.height = height;
    display.scale = logical_width.map_or(1.0, |logical| width as f32 / logical.max(1) as f32);
}

/// Captures the monitors that were chosen in the portal's dialog.
pub struct WaylandPortalCapturer {
    // The streams have to be gone before the session is closed, so the order matters.
    streams: Vec<PortalStream>,
    end: Arc<SessionEnd>,
    _session: SessionThread,
}

impl WaylandPortalCapturer {
    /// Waits as long as the screen is locked or the portal's dialog is unanswered, for as long as
    /// `progress` returns `true`.
    pub fn connect(progress: &SetupProgress) -> Result<Self, SetupError> {
        let end = Arc::new(SessionEnd::default());
        let (session, screens) =
            SessionThread::open(PortalEnv::user_session(), progress, Arc::clone(&end))?;

        let mut streams = Vec::with_capacity(screens.monitors.len());
        let mut last_err = None;
        for monitor in screens.monitors {
            let node_id = monitor.node_id;
            let receiver = screens
                .remote
                .try_clone()
                .map_err(CaptureError::Io)
                .and_then(|fd| PipeWireVideoReceiver::start(fd, node_id));
            match receiver {
                Ok(receiver) => streams.push(PortalStream {
                    logical_width: monitor.has_size.then_some(monitor.display.width),
                    display: monitor.display,
                    receiver,
                    last_seq: 0,
                }),
                Err(e) => {
                    tracing::warn!(node_id, "PipeWire stream start failed: {e}");
                    last_err = Some(e);
                }
            }
        }
        if streams.is_empty() {
            return Err(last_err
                .unwrap_or_else(|| CaptureError::Unavailable("the portal shared nothing".into()))
                .into());
        }

        let mut capturer = Self {
            streams,
            end,
            _session: session,
        };
        capturer.ensure_primary();
        Ok(capturer)
    }

    fn ensure_primary(&mut self) {
        if !self.streams.iter().any(|s| s.display.primary) {
            if let Some(first) = self.streams.first_mut() {
                first.display.primary = true;
            }
        }
    }

    fn select_stream_index(&self, display_id: Option<&str>) -> Result<usize, CaptureError> {
        match display_id {
            Some(id) => self
                .streams
                .iter()
                .position(|s| s.display.id == id)
                .ok_or_else(|| CaptureError::InvalidDisplay(id.to_string())),
            None => Ok(self
                .streams
                .iter()
                .position(|s| s.display.primary)
                .unwrap_or(0)),
        }
    }

    fn capture_with<T>(
        &mut self,
        display_id: Option<&str>,
        capture: impl FnOnce(&mut PortalStream) -> Result<T, CaptureError>,
    ) -> Result<T, CaptureError> {
        self.end.check()?;
        let idx = self.select_stream_index(display_id)?;
        match capture(&mut self.streams[idx]) {
            // One of several monitors is gone; the others go on.
            Err(CaptureError::Lost(_)) if self.streams.len() > 1 => {
                let gone = self.streams.remove(idx);
                self.ensure_primary();
                Err(CaptureError::InvalidDisplay(gone.display.id))
            }
            result => result,
        }
    }
}

impl ScreenCapturer for WaylandPortalCapturer {
    fn displays(&self) -> Vec<DisplayInfo> {
        self.streams.iter().map(|s| s.display.clone()).collect()
    }

    fn capture_frame(&mut self, display_id: Option<&str>) -> Result<RawFrame, CaptureError> {
        let mut frame = RawFrame::default();
        self.capture_into(display_id, &mut frame)?;
        Ok(frame)
    }

    fn capture_into(
        &mut self,
        display_id: Option<&str>,
        out: &mut RawFrame,
    ) -> Result<CaptureStatus, CaptureError> {
        self.capture_with(display_id, |stream| {
            let status = stream.receiver.capture_into(
                &mut stream.last_seq,
                out,
                Duration::from_millis(500),
            )?;
            if matches!(status, CaptureStatus::Captured { .. }) {
                let size = (out.width, out.height);
                apply_frame_size(&mut stream.display, stream.logical_width, size);
            }
            Ok(status)
        })
    }

    fn set_frame_wakeup(&mut self, wakeup: Wakeup) {
        for stream in &self.streams {
            stream.receiver.set_wakeup(Arc::clone(&wakeup));
        }
        if let Ok(mut slot) = self.end.wakeup.lock() {
            *slot = Some(wakeup);
        }
    }

    fn capture_arc(
        &mut self,
        display_id: Option<&str>,
        _scratch: &mut RawFrame,
    ) -> Result<CaptureArcStatus, CaptureError> {
        self.capture_with(display_id, |stream| {
            let status = stream
                .receiver
                .capture_arc(&mut stream.last_seq, Duration::from_millis(500))?;
            if let CaptureArcStatus::Captured { ref frame, .. } = status {
                let size = (frame.width, frame.height);
                apply_frame_size(&mut stream.display, stream.logical_width, size);
            }
            Ok(status)
        })
    }

    fn backend_name(&self) -> &'static str {
        "wayland-portal-pipewire"
    }
}

/// Checks whether `org.freedesktop.portal.ScreenCast` is exposed on the session D-Bus.
pub fn is_screencast_portal_available() -> bool {
    let check = || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()?;
        rt.block_on(async {
            let conn = connect_bus(None).await.ok()?;
            check_portal(&conn).await.ok()
        })
    };
    // On a thread of its own, because the caller may be inside another runtime.
    std::thread::Builder::new()
        .name("link-portal-probe".into())
        .spawn(check)
        .ok()
        .and_then(|probe| probe.join().ok().flatten())
        .is_some()
}

/// A monitor that is being shared.
struct SharedMonitor {
    node_id: u32,
    display: DisplayInfo,
    has_size: bool,
}

/// What the portal handed out for a session.
struct SharedScreens {
    remote: OwnedFd,
    monitors: Vec<SharedMonitor>,
}

enum SetupEvent {
    /// Someone has to do something before the setup can go on.
    Waiting(CaptureState),
    /// The likely reason if the next steps take long.
    Likely(CaptureState),
    Done(Result<SharedScreens, SetupError>),
}

/// The thread that keeps the portal session open. Dropping this closes the session.
struct SessionThread {
    stop: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl SessionThread {
    /// Returns as soon as `progress` gives up; the thread then ends by itself.
    fn open(
        env: PortalEnv,
        progress: &SetupProgress,
        end: Arc<SessionEnd>,
    ) -> Result<(Self, SharedScreens), SetupError> {
        let interval = env.interval;
        let (events_tx, events) = mpsc::channel();
        let (stop, stopped) = oneshot::channel();
        let thread = std::thread::Builder::new()
            .name("link-portal-session".into())
            .spawn(move || {
                match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(rt) => rt.block_on(run_session(env, events_tx, stopped, end)),
                    Err(e) => {
                        let _ = events_tx.send(SetupEvent::Done(Err(CaptureError::Io(e).into())));
                    }
                }
            })
            .map_err(CaptureError::Io)?;
        let screens = wait_for_setup(&events, progress, interval)?;
        let session = Self {
            stop: Some(stop),
            thread: Some(thread),
        };
        Ok((session, screens))
    }
}

impl Drop for SessionThread {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn wait_for_setup(
    events: &mpsc::Receiver<SetupEvent>,
    progress: &SetupProgress,
    interval: Duration,
) -> Result<SharedScreens, SetupError> {
    let mut state = CaptureState::Unavailable;
    let mut next_call = Instant::now() + interval;
    loop {
        match events.recv_timeout(next_call.saturating_duration_since(Instant::now())) {
            Ok(SetupEvent::Done(result)) => return result,
            Ok(SetupEvent::Likely(new)) => {
                state = new;
                continue;
            }
            Ok(SetupEvent::Waiting(new)) if new == state => continue,
            Ok(SetupEvent::Waiting(new)) => state = new,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Err(CaptureError::Other("portal session thread failed".into()).into())
            }
        }
        if !progress(state) {
            let reason = match state {
                CaptureState::Locked => "the computer is locked",
                CaptureState::AwaitingPermission => "screen sharing was not allowed yet",
                _ => "the desktop portal takes too long",
            };
            return Err(CaptureError::Unavailable(reason.into()).into());
        }
        next_call = Instant::now() + interval;
    }
}

/// Opens a session and keeps it until `stopped`, or until it ends on its own.
async fn run_session(
    env: PortalEnv,
    events: mpsc::Sender<SetupEvent>,
    mut stopped: oneshot::Receiver<()>,
    end: Arc<SessionEnd>,
) {
    let mut session = match open_session(&env, &events, &mut stopped).await {
        Ok((session, screens)) => {
            let _ = events.send(SetupEvent::Done(Ok(screens)));
            session
        }
        Err(e) => {
            let _ = events.send(SetupEvent::Done(Err(e)));
            return;
        }
    };
    tokio::select! {
        _ = stopped => session.close().await,
        signal = session.closed.next() => end.set(match signal {
            Some(_) => "screen sharing was stopped at the computer",
            None => "the connection to the desktop was lost",
        }),
    }
}

async fn open_session(
    env: &PortalEnv,
    events: &mpsc::Sender<SetupEvent>,
    stopped: &mut oneshot::Receiver<()>,
) -> Result<(PortalSession, SharedScreens), SetupError> {
    let abandoned = || CaptureError::Unavailable("screen capture is not wanted any more".into());

    let mut session = tokio::select! {
        session = prepare_session(env, events) => session?,
        _ = &mut *stopped => return Err(abandoned().into()),
    };
    let _turn = tokio::select! {
        turn = env.turn.lock() => turn,
        _ = &mut *stopped => return Err(abandoned().into()),
    };

    let token = env.token_dir.as_deref().and_then(load_restore_token);
    let screens = {
        let share = session.share(env, events, token.as_deref());
        tokio::pin!(share);
        tokio::select! {
            screens = &mut share => screens?,
            _ = &mut *stopped => {
                // The portal forgot the old token when it saw it. Without the new one, someone
                // would have to answer the dialog again for the next viewer.
                if token.is_some() {
                    let _ = timeout(env.rescue, share).await;
                }
                return Err(abandoned().into());
            }
        }
    };
    Ok((session, screens))
}

/// Everything that can be done before the restore token is presented.
async fn prepare_session(
    env: &PortalEnv,
    events: &mpsc::Sender<SetupEvent>,
) -> Result<PortalSession, SetupError> {
    let conn = connect_bus(env.bus.as_deref()).await?;
    check_portal(&conn).await?;
    if env.needs_pipewire {
        pipewire_dl::check_library()?;
    }
    let lock = LockProbe::new(conn.clone(), env.ask_logind).await;

    // A locked desktop cannot restore the session, and the token would be used up for nothing.
    // After an unlock, look once more before going on.
    let mut was_locked = false;
    loop {
        if lock.is_locked().await {
            was_locked = true;
            let _ = events.send(SetupEvent::Waiting(CaptureState::Locked));
        } else if was_locked {
            was_locked = false;
        } else {
            break;
        }
        tokio::time::sleep(env.interval).await;
    }

    Ok(PortalSession::create(conn, lock).await?)
}

/// Whether there is a session bus at all, reachable or not.
fn has_session_bus() -> bool {
    let set = |name| std::env::var_os(name).filter(|v| !v.is_empty());
    set("DBUS_SESSION_BUS_ADDRESS").is_some()
        || set("XDG_RUNTIME_DIR").is_some_and(|dir| Path::new(&dir).join("bus").exists())
}

async fn connect_bus(address: Option<&str>) -> Result<Connection, SetupError> {
    let connect = async {
        match address {
            Some(address) => zbus::connection::Builder::address(address)?.build().await,
            None => Connection::session().await,
        }
    };
    let reason = match timeout(CALL_TIMEOUT, connect).await {
        Ok(Ok(conn)) => return Ok(conn),
        Ok(Err(e)) => e.to_string(),
        Err(_) => "no answer".into(),
    };
    let message = format!("session D-Bus unavailable: {reason}");
    if address.is_none() && !has_session_bus() {
        return Err(SetupError::NoPortal(message));
    }
    Err(CaptureError::Unavailable(message).into())
}

async fn check_portal(conn: &Connection) -> Result<(), SetupError> {
    let query = conn.call_method(
        Some(PORTAL_DEST),
        PORTAL_PATH,
        Some("org.freedesktop.DBus.Properties"),
        "Get",
        &(SCREENCAST_IFACE, "version"),
    );
    match timeout(FIRST_CALL_TIMEOUT, query).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) if is_missing_interface(&e) => Err(SetupError::NoPortal(format!(
            "no ScreenCast desktop portal: {e}"
        ))),
        Ok(Err(e)) => {
            Err(CaptureError::Unavailable(format!("ScreenCast portal failed: {e}")).into())
        }
        Err(_) => {
            Err(CaptureError::Unavailable("the desktop portal does not answer".into()).into())
        }
    }
}

/// Tells "not installed" from failures that may pass. GLib answers `InvalidArgs` when the portal
/// runs, but has no ScreenCast implementation for this desktop.
fn is_missing_interface(e: &zbus::Error) -> bool {
    let zbus::Error::MethodError(name, _, _) = e else {
        return false;
    };
    let Some(name) = name.as_str().strip_prefix("org.freedesktop.DBus.Error.") else {
        return false;
    };
    matches!(
        name,
        "ServiceUnknown"
            | "UnknownObject"
            | "UnknownInterface"
            | "UnknownMethod"
            | "UnknownProperty"
            | "InvalidArgs"
    )
}

/// An open ScreenCast session. The portal also ends it when `conn` is closed.
struct PortalSession {
    conn: Connection,
    lock: LockProbe,
    path: OwnedObjectPath,
    closed: SignalStream<'static>,
}

impl PortalSession {
    async fn create(conn: Connection, lock: LockProbe) -> Result<Self, CaptureError> {
        let handle = handle_token();
        let options = HashMap::from([
            ("handle_token", Value::from(handle.as_str())),
            ("session_handle_token", Value::from(handle.as_str())),
        ]);
        let mut responses = request(&conn, "CreateSession", &handle, &(options,)).await?;
        let response = timeout(CALL_TIMEOUT, responses.next())
            .await
            .map_err(|_| CaptureError::Unavailable("portal CreateSession timed out".into()))?;
        let (code, results) = read_response(response)?;
        let path = extract_string(&results, "session_handle")
            .and_then(|handle| ObjectPath::try_from(handle).ok())
            .filter(|_| code == 0)
            .ok_or_else(|| {
                CaptureError::Unavailable(format!("portal CreateSession failed (code {code})"))
            })?;
        let closed = signals(&conn, path.as_str(), SESSION_IFACE, "Closed")
            .await
            .map_err(|e| CaptureError::Unavailable(format!("portal session failed: {e}")))?;
        Ok(Self {
            conn,
            lock,
            path: path.into(),
            closed,
        })
    }

    /// Asks for the monitors. The portal shows a dialog unless `token` restores an earlier choice.
    async fn share(
        &mut self,
        env: &PortalEnv,
        events: &mpsc::Sender<SetupEvent>,
        token: Option<&str>,
    ) -> Result<SharedScreens, CaptureError> {
        // Without a token, someone has to answer. With one, only if the portal does not accept it.
        let ask = CaptureState::AwaitingPermission;
        let _ = events.send(match token {
            Some(_) => SetupEvent::Likely(ask),
            None => SetupEvent::Waiting(ask),
        });

        let handle = handle_token();
        let mut options = HashMap::from([
            ("handle_token", Value::from(handle.as_str())),
            ("types", Value::from(1u32)), // monitors
            ("multiple", Value::from(true)),
            ("cursor_mode", Value::from(2u32)), // part of the picture
            ("persist_mode", Value::from(2u32)), // until revoked
        ]);
        if let Some(token) = token {
            options.insert("restore_token", Value::from(token));
        }
        let body = (&self.path, options);
        let responses = request(&self.conn, "SelectSources", &handle, &body).await?;
        self.answer("SelectSources", responses, env, events).await?;

        let handle = handle_token();
        let options = HashMap::from([("handle_token", Value::from(handle.as_str()))]);
        let body = (&self.path, "", options);
        let responses = request(&self.conn, "Start", &handle, &body).await?;
        let results = self.answer("Start", responses, env, events).await?;

        // First of all, because the old token is void by now.
        if let Some(token) = extract_string(&results, "restore_token") {
            if let Some(Err(e)) = env
                .token_dir
                .as_deref()
                .map(|dir| save_restore_token(dir, &token))
            {
                tracing::warn!("could not save the screen sharing permission: {e}");
            }
        }
        let monitors = parse_portal_streams(&results)?;
        let remote = self.open_remote().await?;
        Ok(SharedScreens { remote, monitors })
    }

    /// Waits for the answer to a request that may need someone at the computer.
    async fn answer(
        &mut self,
        method: &str,
        mut responses: SignalStream<'static>,
        env: &PortalEnv,
        events: &mpsc::Sender<SetupEvent>,
    ) -> Result<HashMap<String, OwnedValue>, CaptureError> {
        let first_check = tokio::time::Instant::now() + env.interval;
        let mut checks = tokio::time::interval_at(first_check, env.interval);
        let response = loop {
            tokio::select! {
                // In this order, because the portal sends its answer before it closes the session.
                biased;
                response = responses.next() => break response,
                _ = self.closed.next() => {
                    return Err(CaptureError::Unavailable(format!(
                        "the portal closed the session during {method}"
                    )));
                }
                _ = checks.tick() => {
                    let state = if self.lock.is_locked().await {
                        CaptureState::Locked
                    } else {
                        CaptureState::AwaitingPermission
                    };
                    let _ = events.send(SetupEvent::Waiting(state));
                }
            }
        };
        match read_response(response)? {
            (0, results) => Ok(results),
            // "The user cancelled the interaction", unless the lock screen did.
            (1, _) if !self.lock.is_locked().await => Err(CaptureError::PermissionDenied(
                "screen sharing was refused at the computer".into(),
            )),
            (code, _) => Err(CaptureError::Unavailable(format!(
                "portal {method} failed (code {code})"
            ))),
        }
    }

    async fn open_remote(&self) -> Result<OwnedFd, CaptureError> {
        let call = async {
            let options = HashMap::<&str, Value<'_>>::new();
            let reply = self
                .conn
                .call_method(
                    Some(PORTAL_DEST),
                    PORTAL_PATH,
                    Some(SCREENCAST_IFACE),
                    "OpenPipeWireRemote",
                    &(&self.path, options),
                )
                .await?;
            reply.body().deserialize::<zbus::zvariant::OwnedFd>()
        };
        match timeout(CALL_TIMEOUT, call).await {
            Ok(Ok(fd)) => Ok(fd.into()),
            Ok(Err(e)) => Err(CaptureError::Unavailable(format!(
                "portal OpenPipeWireRemote failed: {e}"
            ))),
            Err(_) => Err(CaptureError::Unavailable(
                "portal OpenPipeWireRemote timed out".into(),
            )),
        }
    }

    async fn close(self) {
        let close = self.conn.call_method(
            Some(PORTAL_DEST),
            &self.path,
            Some(SESSION_IFACE),
            "Close",
            &(),
        );
        let _ = timeout(Duration::from_secs(1), close).await;
    }
}

fn handle_token() -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    format!("link_{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

async fn signals(
    conn: &Connection,
    path: &str,
    interface: &'static str,
    signal: &'static str,
) -> zbus::Result<SignalStream<'static>> {
    let proxy = Proxy::new(conn, PORTAL_DEST, path, interface).await?;
    proxy.receive_signal(signal).await
}

/// Calls a portal method and returns the stream that will bring its `Response`.
async fn request<B>(
    conn: &Connection,
    method: &str,
    handle: &str,
    body: &B,
) -> Result<SignalStream<'static>, CaptureError>
where
    B: serde::Serialize + DynamicType,
{
    let call = async {
        let sender = conn.unique_name().map_or("", |name| name.as_str());
        let sender = sender.trim_start_matches(':').replace('.', "_");
        let expected = format!("{PORTAL_PATH}/request/{sender}/{handle}");
        // Subscribe first, or a quick answer would be missed.
        let responses = signals(conn, &expected, REQUEST_IFACE, "Response").await?;
        let reply = conn
            .call_method(
                Some(PORTAL_DEST),
                PORTAL_PATH,
                Some(SCREENCAST_IFACE),
                method,
                body,
            )
            .await?;
        let path: OwnedObjectPath = reply.body().deserialize()?;
        if path.as_str() == expected {
            return Ok(responses);
        }
        signals(conn, path.as_str(), REQUEST_IFACE, "Response").await
    };
    match timeout(CALL_TIMEOUT, call).await {
        Ok(Ok(responses)) => Ok(responses),
        Ok(Err::<_, zbus::Error>(e)) => Err(CaptureError::Unavailable(format!(
            "portal {method} failed: {e}"
        ))),
        Err(_) => Err(CaptureError::Unavailable(format!(
            "portal {method} timed out"
        ))),
    }
}

fn read_response(
    response: Option<zbus::Message>,
) -> Result<(u32, HashMap<String, OwnedValue>), CaptureError> {
    response
        .ok_or_else(|| CaptureError::Unavailable("the desktop portal went away".into()))?
        .body()
        .deserialize()
        .map_err(|e| CaptureError::Other(format!("portal response decode failed: {e}")))
}

fn default_config_dir() -> Option<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed).join("link-anything"));
        }
    }
    std::env::var("HOME")
        .ok()
        .filter(|h| !h.trim().is_empty())
        .map(|h| PathBuf::from(h).join(".config").join("link-anything"))
}

/// The token of an earlier session. The portal decides whether it is still good; a stale one only
/// makes it show its dialog, so there is never a reason to delete it here.
fn load_restore_token(dir: &Path) -> Option<String> {
    let raw = fs::read_to_string(dir.join(RESTORE_TOKEN_FILE)).ok()?;
    let token = raw.trim();
    (!token.is_empty()).then(|| token.to_string())
}

/// Replaces the token file in one step, so that a crash cannot leave a damaged one.
fn save_restore_token(dir: &Path, token: &str) -> std::io::Result<()> {
    let token = token.trim();
    if token.is_empty() {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    let new = dir.join(format!("{RESTORE_TOKEN_FILE}.new"));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&new)?;
    file.write_all(token.as_bytes())?;
    file.sync_all()?;
    fs::rename(&new, dir.join(RESTORE_TOKEN_FILE))
}

fn extract_string(map: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    match map.get(key).map(|v| &**v) {
        Some(Value::Str(s)) => Some(s.as_str().to_string()),
        _ => None,
    }
}

fn parse_portal_streams(
    results: &HashMap<String, OwnedValue>,
) -> Result<Vec<SharedMonitor>, CaptureError> {
    let streams_val = results
        .get("streams")
        .ok_or_else(|| CaptureError::Unavailable("portal Start returned no streams".into()))?;

    let Value::Array(arr) = &**streams_val else {
        return Err(CaptureError::Unavailable(
            "portal Start streams is not an array".into(),
        ));
    };

    if arr.is_empty() {
        return Err(CaptureError::Unavailable(
            "portal returned empty stream list".into(),
        ));
    }

    let mut parsed: Vec<SharedMonitor> = Vec::with_capacity(arr.len());
    let mut fallback_x = 0i32;

    for (idx, item) in arr.iter().enumerate() {
        let Value::Structure(st) = item else {
            return Err(CaptureError::Unavailable(
                "portal stream element is not a struct".into(),
            ));
        };

        let fields = st.fields();
        let node_id = match fields.first() {
            Some(Value::U32(id)) => *id,
            _ => {
                return Err(CaptureError::Unavailable(
                    "portal stream missing u32 node_id".into(),
                ))
            }
        };

        let mut width = 1280u32;
        let mut height = 720u32;
        let mut has_size = false;
        let mut pos_opt: Option<(i32, i32)> = None;
        let mut label_opt: Option<String> = None;

        if let Some(Value::Dict(dict)) = fields.get(1) {
            if let Ok(Some(Value::Structure(sz))) = dict.get::<_, Value<'_>>(&Value::from("size")) {
                let sz_fields = sz.fields();
                if let (Some(Value::I32(w)), Some(Value::I32(h))) =
                    (sz_fields.first(), sz_fields.get(1))
                {
                    width = (*w).max(1) as u32;
                    height = (*h).max(1) as u32;
                    has_size = true;
                }
            }
            if let Ok(Some(Value::Structure(pos))) =
                dict.get::<_, Value<'_>>(&Value::from("position"))
            {
                let pos_fields = pos.fields();
                if let (Some(Value::I32(px)), Some(Value::I32(py))) =
                    (pos_fields.first(), pos_fields.get(1))
                {
                    pos_opt = Some((*px, *py));
                }
            }
            if let Ok(Some(Value::Str(s))) = dict.get::<_, Value<'_>>(&Value::from("id")) {
                let trimmed = s.as_str().trim();
                if !trimmed.is_empty() {
                    label_opt = Some(trimmed.to_string());
                }
            }
        }

        let (x, y) = match pos_opt {
            Some((px, py)) => {
                fallback_x = fallback_x.max(px.saturating_add(width as i32));
                (px, py)
            }
            None => {
                let x = fallback_x;
                fallback_x = fallback_x.saturating_add(width as i32);
                (x, 0)
            }
        };

        // Node ids change with every session. The portal's own id stays, and so does the order, so
        // that a viewer keeps its monitor when the capture has to be set up again.
        let id = label_opt
            .as_ref()
            .map(|label| format!("pw-{label}"))
            .filter(|id| parsed.iter().all(|m| m.display.id != *id))
            .unwrap_or_else(|| format!("pw-#{}", idx + 1));
        let name =
            label_opt.unwrap_or_else(|| format!("Wayland Display {} ({width}x{height})", idx + 1));

        parsed.push(SharedMonitor {
            node_id,
            display: DisplayInfo {
                id,
                name,
                width,
                height,
                x,
                y,
                scale: 1.0,
                primary: idx == 0,
            },
            has_size,
        });
    }

    Ok(parsed)
}

#[cfg(test)]
mod mock_portal_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use zbus::zvariant::{Array, StructureBuilder};

    fn make_stream_entry<'a>(
        node_id: u32,
        id_label: Option<&'a str>,
        pos: Option<(i32, i32)>,
        size: Option<(i32, i32)>,
    ) -> Value<'a> {
        let mut dict: HashMap<&'a str, Value<'a>> = HashMap::new();
        if let Some(lbl) = id_label {
            dict.insert("id", Value::from(lbl));
        }
        if let Some((px, py)) = pos {
            let p_struct = StructureBuilder::new().add_field(px).add_field(py).build();
            dict.insert("position", Value::Structure(p_struct));
        }
        if let Some((w, h)) = size {
            let s_struct = StructureBuilder::new().add_field(w).add_field(h).build();
            dict.insert("size", Value::Structure(s_struct));
        }
        let st = StructureBuilder::new()
            .add_field(node_id)
            .add_field(dict)
            .build();
        Value::Structure(st)
    }

    #[test]
    fn parse_portal_streams_parses_multiple_with_explicit_and_fallback_positions() {
        let s0 = make_stream_entry(42, Some("DP-1"), Some((0, 0)), Some((1920, 1080)));
        let s1 = make_stream_entry(43, Some("HDMI-A-1"), Some((-1920, 0)), Some((1920, 1080)));
        let s2 = make_stream_entry(44, None, None, Some((1280, 720)));

        let sig = s0.value_signature().to_owned();
        let mut arr = Array::new(sig);
        arr.append(s0).unwrap();
        arr.append(s1).unwrap();
        arr.append(s2).unwrap();

        let mut results = HashMap::new();
        results.insert(
            "streams".to_string(),
            OwnedValue::try_from(Value::Array(arr)).unwrap(),
        );

        let parsed = parse_portal_streams(&results).expect("parse multi streams");
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].node_id, 42);
        let d = &parsed[0].display;
        assert_eq!((d.id.as_str(), d.name.as_str()), ("pw-DP-1", "DP-1"));
        assert_eq!((d.x, d.y), (0, 0));
        assert!(d.primary);

        assert_eq!(parsed[1].node_id, 43);
        let d = &parsed[1].display;
        assert_eq!(d.id, "pw-HDMI-A-1");
        assert_eq!((d.x, d.y), (-1920, 0));
        assert!(!d.primary);

        assert_eq!(parsed[2].node_id, 44);
        let d = &parsed[2].display;
        assert_eq!(d.id, "pw-#3");
        assert_eq!((d.x, d.y), (1920, 0));
        assert_eq!((d.width, d.height), (1280, 720));
        assert!(parsed.iter().all(|m| m.has_size));
    }

    #[test]
    fn parse_portal_streams_sequential_x_fallback_when_all_positions_omitted() {
        let s0 = make_stream_entry(10, None, None, Some((2560, 1440)));
        let s1 = make_stream_entry(11, None, None, Some((1920, 1080)));

        let sig = s0.value_signature().to_owned();
        let mut arr = Array::new(sig);
        arr.append(s0).unwrap();
        arr.append(s1).unwrap();

        let mut results = HashMap::new();
        results.insert(
            "streams".to_string(),
            OwnedValue::try_from(Value::Array(arr)).unwrap(),
        );

        let parsed = parse_portal_streams(&results).expect("parse streams");
        assert_eq!((parsed[0].display.x, parsed[0].display.y), (0, 0));
        assert_eq!((parsed[1].display.x, parsed[1].display.y), (2560, 0));
    }

    #[test]
    fn display_ids_stay_the_same_across_sessions_and_unique_within_one() {
        let ids = |nodes: [u32; 3]| -> Vec<String> {
            let entries = [
                make_stream_entry(nodes[0], None, Some((0, 0)), None),
                make_stream_entry(nodes[1], Some("same"), None, Some((800, 600))),
                make_stream_entry(nodes[2], Some("same"), None, Some((800, 600))),
            ];
            let mut arr = Array::new(entries[0].value_signature().to_owned());
            for entry in entries {
                arr.append(entry).unwrap();
            }
            let streams = OwnedValue::try_from(Value::Array(arr)).unwrap();
            let parsed = parse_portal_streams(&HashMap::from([("streams".into(), streams)]))
                .expect("parse streams");
            assert!(!parsed[0].has_size);
            parsed.into_iter().map(|m| m.display.id).collect()
        };
        assert_eq!(ids([50, 51, 52]), ["pw-#1", "pw-same", "pw-#3"]);
        assert_eq!(ids([50, 51, 52]), ids([80, 81, 82]));
    }

    #[test]
    fn frame_size_changes_pixels_and_scale_but_not_the_position() {
        let mut display = DisplayInfo {
            id: "pw-DP-1".into(),
            name: "DP-1".into(),
            width: 1536,
            height: 864,
            x: 1536,
            y: 0,
            scale: 1.0,
            primary: false,
        };
        apply_frame_size(&mut display, Some(1536), (1920, 1080));
        assert_eq!((display.width, display.height), (1920, 1080));
        assert_eq!((display.x, display.scale), (1536, 1.25));
        apply_frame_size(&mut display, Some(1536), (0, 0));
        assert_eq!((display.width, display.height), (1920, 1080));
        // The portal did not tell the size, so there is nothing to compare with.
        apply_frame_size(&mut display, None, (2560, 1440));
        assert_eq!((display.width, display.scale), (2560, 1.0));
    }

    #[test]
    fn restore_token_file_is_private_and_replaced_as_a_whole() {
        let dir = std::env::temp_dir().join(format!("link_portal_token_{}", std::process::id()));
        assert_eq!(load_restore_token(&dir), None);
        for token in ["first-and-longer", " second\n"] {
            save_restore_token(&dir, token).unwrap();
            assert_eq!(load_restore_token(&dir).as_deref(), Some(token.trim()));
        }
        // An empty answer does not overwrite a token.
        save_restore_token(&dir, " ").unwrap();
        assert_eq!(load_restore_token(&dir).as_deref(), Some("second"));

        let files: Vec<_> = fs::read_dir(&dir).unwrap().map(|f| f.unwrap()).collect();
        assert_eq!(files.len(), 1);
        let mode = files[0].metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        fs::remove_dir_all(&dir).unwrap();
    }
}
