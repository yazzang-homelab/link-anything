//! Runs the portal client against a mock portal on a message bus of its own, so that no test can
//! reach the real desktop. Skipped where `dbus-daemon` is not installed.

use std::process::{Child, Command, Stdio};
use std::sync::atomic::AtomicBool;

use zbus::message::Header;
use zbus::{fdo, interface};

use super::*;

const TICK: Duration = Duration::from_millis(20);

struct Bus {
    daemon: Child,
    dir: PathBuf,
}

impl Bus {
    fn start() -> Option<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("link_bus_{}_{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let config = dir.join("bus.conf");
        let xml = format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><listen>unix:path={}/bus</listen><policy context="default">
<allow send_destination="*"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>"#,
            dir.display()
        );
        fs::write(&config, xml).unwrap();
        let daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--nopidfile"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let Ok(daemon) = daemon else {
            eprintln!("skipped: dbus-daemon is not installed");
            let _ = fs::remove_dir_all(&dir);
            return None;
        };
        let bus = Self { daemon, dir };
        wait_until("the message bus is up", || {
            std::os::unix::net::UnixStream::connect(bus.dir.join("bus")).is_ok()
        });
        Some(bus)
    }

    fn address(&self) -> String {
        format!("unix:path={}/bus", self.dir.display())
    }

    fn kill(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        self.kill();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "waited: {what}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// What the mock portal does once it is asked to start sharing.
#[derive(Clone, Copy, PartialEq)]
enum OnStart {
    Answer(u32),
    FailToOpenRemote,
    /// Show a dialog until `Desktop::answer` is released.
    Ask,
}

struct Desktop {
    on_start: OnStart,
    token_dir: PathBuf,
    locked: AtomicBool,
    answer: tokio::sync::Semaphore,
    /// Portal calls in order, with the token that they show.
    calls: Mutex<Vec<String>>,
    session: Mutex<Option<(String, OwnedObjectPath)>>,
}

impl Desktop {
    fn new(on_start: OnStart, token_dir: PathBuf, locked: bool) -> Arc<Self> {
        Arc::new(Self {
            on_start,
            token_dir,
            locked: AtomicBool::new(locked),
            answer: tokio::sync::Semaphore::new(0),
            calls: Mutex::default(),
            session: Mutex::default(),
        })
    }

    fn log(&self, call: &str, token: Option<String>) {
        let entry = token.map_or(call.to_string(), |t| format!("{call} {t}"));
        self.calls.lock().unwrap().push(entry);
    }
}

type Options = HashMap<String, OwnedValue>;

/// Sends the `Response` of a request after the method has returned, like the real portal.
fn respond(
    conn: &Connection,
    header: &Header<'_>,
    options: &Options,
    dialog: Option<Arc<Desktop>>,
    code: u32,
    results: HashMap<&'static str, Value<'static>>,
) -> OwnedObjectPath {
    let sender = header.sender().unwrap().to_owned();
    let handle = extract_string(options, "handle_token").unwrap();
    let peer = sender.trim_start_matches(':').replace('.', "_");
    let path = ObjectPath::try_from(format!("{PORTAL_PATH}/request/{peer}/{handle}")).unwrap();
    let (conn, request) = (conn.clone(), path.to_owned());
    tokio::spawn(async move {
        if let Some(desktop) = dialog {
            desktop.answer.acquire().await.unwrap().forget();
        }
        let body = (code, results);
        conn.emit_signal(Some(sender), request, REQUEST_IFACE, "Response", &body)
            .await
    });
    path.into()
}

struct MockSession(Arc<Desktop>);

#[interface(name = "org.freedesktop.portal.Session")]
impl MockSession {
    fn close(&self) {
        self.0.log("Close", None);
    }
}

struct MockPortal(Arc<Desktop>);

#[interface(name = "org.freedesktop.portal.ScreenCast")]
impl MockPortal {
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        5
    }

    async fn create_session(
        &self,
        options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> OwnedObjectPath {
        self.0.log("CreateSession", None);
        let handle = extract_string(&options, "session_handle_token").unwrap();
        let path = format!("{PORTAL_PATH}/session/mock/{handle}");
        let object = OwnedObjectPath::try_from(path.clone()).unwrap();
        let sender = header.sender().unwrap().to_string();
        *self.0.session.lock().unwrap() = Some((sender, object.clone()));
        let (server, session) = (conn.clone(), MockSession(Arc::clone(&self.0)));
        tokio::spawn(async move { server.object_server().at(object, session).await });
        let results = HashMap::from([("session_handle", Value::from(path))]);
        respond(conn, &header, &options, None, 0, results)
    }

    async fn select_sources(
        &self,
        _session: OwnedObjectPath,
        options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> OwnedObjectPath {
        let token = extract_string(&options, "restore_token");
        self.0.log("SelectSources", token);
        respond(conn, &header, &options, None, 0, HashMap::new())
    }

    async fn start(
        &self,
        _session: OwnedObjectPath,
        _parent: String,
        options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> OwnedObjectPath {
        self.0.log("Start", None);
        let (dialog, code) = match self.0.on_start {
            OnStart::Answer(code) => (None, code),
            OnStart::FailToOpenRemote => (None, 0),
            OnStart::Ask => (Some(Arc::clone(&self.0)), 0),
        };
        let mut results = HashMap::new();
        if code == 0 {
            let monitor = HashMap::from([
                ("position", Value::from((0i32, 0i32))),
                ("size", Value::from((1536i32, 864i32))),
            ]);
            results.insert("streams", Value::from(vec![(42u32, monitor)]));
            results.insert("restore_token", Value::from("new"));
        }
        respond(conn, &header, &options, dialog, code, results)
    }

    #[zbus(name = "OpenPipeWireRemote")]
    fn open_pipewire_remote(
        &self,
        _session: OwnedObjectPath,
        _options: Options,
    ) -> fdo::Result<zbus::zvariant::OwnedFd> {
        self.0
            .log("OpenPipeWireRemote", load_restore_token(&self.0.token_dir));
        if self.0.on_start == OnStart::FailToOpenRemote {
            return Err(fdo::Error::Failed("no PipeWire".into()));
        }
        Ok(OwnedFd::from(fs::File::open("/dev/null").unwrap()).into())
    }
}

struct MockLocker(Arc<Desktop>);

#[interface(name = "org.freedesktop.ScreenSaver")]
impl MockLocker {
    fn get_active(&self) -> bool {
        self.0.locked.load(Ordering::SeqCst)
    }
}

/// A desktop with a portal and a screen locker, where an earlier session left the token `old`.
struct Fixture {
    desktop: Arc<Desktop>,
    turn: Arc<tokio::sync::Mutex<()>>,
    conn: Connection,
    rt: tokio::runtime::Runtime,
    bus: Bus,
}

impl Fixture {
    fn start(on_start: OnStart, locked: bool) -> Option<Self> {
        let bus = Bus::start()?;
        let desktop = Desktop::new(on_start, bus.dir.join("config"), locked);
        save_restore_token(&desktop.token_dir, "old").unwrap();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let conn = rt
            .block_on(async {
                zbus::connection::Builder::address(bus.address().as_str())?
                    .serve_at(PORTAL_PATH, MockPortal(Arc::clone(&desktop)))?
                    .serve_at(
                        "/org/freedesktop/ScreenSaver",
                        MockLocker(Arc::clone(&desktop)),
                    )?
                    .name(PORTAL_DEST)?
                    .name("org.freedesktop.ScreenSaver")?
                    .build()
                    .await
            })
            .unwrap();
        Some(Self {
            desktop,
            turn: Arc::default(),
            conn,
            rt,
            bus,
        })
    }

    fn open(
        &self,
        progress: impl Fn(CaptureState) -> bool + Send + Sync + 'static,
    ) -> Result<(SessionThread, SharedScreens, Arc<SessionEnd>), SetupError> {
        let env = PortalEnv {
            bus: Some(self.bus.address()),
            token_dir: Some(self.desktop.token_dir.clone()),
            needs_pipewire: false,
            ask_logind: false,
            interval: TICK,
            rescue: Duration::from_secs(5),
            turn: Arc::clone(&self.turn),
        };
        let end = Arc::new(SessionEnd::default());
        let progress: SetupProgress = Arc::new(progress);
        let (session, screens) = SessionThread::open(env, &progress, Arc::clone(&end))?;
        Ok((session, screens, end))
    }

    fn calls(&self) -> Vec<String> {
        self.desktop.calls.lock().unwrap().clone()
    }

    fn token(&self) -> Option<String> {
        load_restore_token(&self.desktop.token_dir)
    }
}

fn error_of<T>(result: Result<T, SetupError>) -> SetupError {
    match result {
        Ok(_) => panic!("the setup should have failed"),
        Err(e) => e,
    }
}

#[test]
fn restores_the_session_and_saves_the_new_token_first() {
    let Some(desk) = Fixture::start(OnStart::Answer(0), false) else {
        return;
    };
    let (session, screens, end) = desk.open(|_| true).unwrap();
    assert_eq!(screens.monitors.len(), 1);
    assert_eq!(screens.monitors[0].node_id, 42);
    assert!(end.check().is_ok());
    // The new token is on disk when PipeWire is opened, which may fail.
    let mut expected = vec![
        "CreateSession",
        "SelectSources old",
        "Start",
        "OpenPipeWireRemote new",
    ];
    assert_eq!(desk.calls(), expected);

    drop(session);
    expected.push("Close");
    assert_eq!(desk.calls(), expected);
}

#[test]
fn failures_neither_delete_the_token_nor_ask_again_without_it() {
    let Some(desk) = Fixture::start(OnStart::Answer(2), false) else {
        return;
    };
    let err = error_of(desk.open(|_| true));
    assert!(
        matches!(err, SetupError::Failed(CaptureError::Unavailable(_))),
        "{err:?}"
    );
    assert_eq!(
        desk.calls(),
        ["CreateSession", "SelectSources old", "Start"]
    );
    assert_eq!(desk.token().as_deref(), Some("old"));

    // The portal has replaced the token, but the capture still fails.
    let desk = Fixture::start(OnStart::FailToOpenRemote, false).unwrap();
    let err = error_of(desk.open(|_| true));
    assert!(matches!(
        err,
        SetupError::Failed(CaptureError::Unavailable(_))
    ));
    assert_eq!(desk.token().as_deref(), Some("new"));
}

#[test]
fn only_a_refusal_at_the_computer_is_reported_as_denied() {
    let Some(desk) = Fixture::start(OnStart::Answer(1), false) else {
        return;
    };
    let err = error_of(desk.open(|_| true));
    assert!(
        matches!(err, SetupError::Failed(CaptureError::PermissionDenied(_))),
        "{err:?}"
    );
    assert_eq!(desk.token().as_deref(), Some("old"));
}

#[test]
fn waits_for_the_unlock_before_it_shows_the_token() {
    let Some(desk) = Fixture::start(OnStart::Answer(0), true) else {
        return;
    };
    let desktop = Arc::clone(&desk.desktop);
    let calls_while_locked = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&calls_while_locked);
    let result = desk.open(move |state| {
        if state == CaptureState::Unavailable {
            return true; // still connecting
        }
        let mut seen = seen.lock().unwrap();
        seen.push((state, desktop.calls.lock().unwrap().len()));
        if seen.len() == 5 {
            desktop.locked.store(false, Ordering::SeqCst);
        }
        true
    });
    assert!(result.is_ok());
    let seen = calls_while_locked.lock().unwrap();
    assert_eq!(seen[..5], [(CaptureState::Locked, 0); 5]);
    assert_eq!(desk.calls()[1], "SelectSources old");
}

#[test]
fn giving_up_on_an_unanswered_dialog_is_quick_and_ends_the_request() {
    let Some(desk) = Fixture::start(OnStart::Ask, false) else {
        return;
    };
    fs::remove_file(desk.desktop.token_dir.join(RESTORE_TOKEN_FILE)).unwrap();
    let desktop = Arc::clone(&desk.desktop);
    let states = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&states);
    let gave_up = Arc::new(OnceLock::new());
    let gave_up_at = Arc::clone(&gave_up);
    let err = error_of(desk.open(move |state| {
        if state == CaptureState::Unavailable {
            return true; // still connecting
        }
        let mut seen = seen.lock().unwrap();
        if seen.last() != Some(&state) {
            seen.push(state);
        }
        // Someone locks the computer without answering, and later unlocks it again.
        match seen.len() {
            1 => desktop.locked.store(true, Ordering::SeqCst),
            2 => desktop.locked.store(false, Ordering::SeqCst),
            _ => {
                let _ = gave_up_at.set(Instant::now());
                return false;
            }
        }
        true
    }));
    assert!(gave_up.get().unwrap().elapsed() < Duration::from_secs(1));
    assert!(
        matches!(err, SetupError::Failed(CaptureError::Unavailable(_))),
        "{err:?}"
    );
    assert_eq!(
        *states.lock().unwrap(),
        [
            CaptureState::AwaitingPermission,
            CaptureState::Locked,
            CaptureState::AwaitingPermission
        ]
    );
    assert_eq!(desk.calls(), ["CreateSession", "SelectSources", "Start"]);
    // The portal closes its dialog when the client leaves the bus.
    let client = desk.desktop.session.lock().unwrap().clone().unwrap().0;
    let bus = desk.rt.block_on(fdo::DBusProxy::new(&desk.conn)).unwrap();
    wait_until("the client has left", || {
        let name = client.as_str().try_into().unwrap();
        !desk.rt.block_on(bus.name_has_owner(name)).unwrap()
    });
}

#[test]
fn giving_up_does_not_waste_a_presented_token() {
    let Some(desk) = Fixture::start(OnStart::Ask, false) else {
        return;
    };
    let desktop = Arc::clone(&desk.desktop);
    let err = error_of(desk.open(move |_| desktop.calls.lock().unwrap().len() < 3));
    assert!(matches!(err, SetupError::Failed(_)));
    assert_eq!(desk.token().as_deref(), Some("old"));

    // The next viewer comes at once and must not present the used token.
    desk.desktop.answer.add_permits(2);
    let (_session, ..) = desk.open(|_| true).unwrap();
    let shown: Vec<_> = desk
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("Select"))
        .collect();
    assert_eq!(shown, ["SelectSources old", "SelectSources new"]);
}

#[test]
fn an_ended_session_is_reported_as_lost() {
    let Some(mut desk) = Fixture::start(OnStart::Answer(0), false) else {
        return;
    };
    let lost = |end: &SessionEnd| {
        let woken = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&woken);
        *end.wakeup.lock().unwrap() = Some(Arc::new(move || flag.store(true, Ordering::SeqCst)));
        woken
    };

    // Someone clicks "stop sharing".
    let (session, _, end) = desk.open(|_| true).unwrap();
    let woken = lost(&end);
    assert!(end.check().is_ok());
    let (client, path) = desk.desktop.session.lock().unwrap().clone().unwrap();
    let details = (HashMap::<&str, Value<'_>>::new(),);
    let closed = desk.conn.emit_signal(
        Some(client.as_str()),
        path,
        SESSION_IFACE,
        "Closed",
        &details,
    );
    desk.rt.block_on(closed).unwrap();
    wait_until("the end is reported", || end.check().is_err());
    assert!(matches!(end.check(), Err(CaptureError::Lost(_))));
    wait_until("the waiting capture loop is woken", || {
        woken.load(Ordering::SeqCst)
    });
    drop(session);

    // The whole desktop session goes away.
    let (_session, _, end) = desk.open(|_| true).unwrap();
    let woken = lost(&end);
    desk.bus.kill();
    wait_until("the end is reported", || end.check().is_err());
    wait_until("the waiting capture loop is woken", || {
        woken.load(Ordering::SeqCst)
    });
}

#[test]
fn tells_a_missing_portal_from_a_broken_one() {
    let Some(bus) = Bus::start() else {
        return;
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let conn = connect_bus(Some(&bus.address())).await.unwrap();
        // Not installed.
        let err = check_portal(&conn).await.unwrap_err();
        assert!(matches!(err, SetupError::NoPortal(_)), "{err:?}");

        // Installed, but without screen sharing for this desktop.
        let portal = connect_bus(Some(&bus.address())).await.unwrap();
        let locker = MockLocker(Desktop::new(OnStart::Ask, PathBuf::new(), false));
        portal
            .object_server()
            .at(PORTAL_PATH, locker)
            .await
            .unwrap();
        portal.request_name(PORTAL_DEST).await.unwrap();
        let err = check_portal(&conn).await.unwrap_err();
        assert!(matches!(err, SetupError::NoPortal(_)), "{err:?}");

        // A bus that cannot be reached may come back.
        let err = connect_bus(Some("unix:path=/nonexistent/link-test"))
            .await
            .unwrap_err();
        assert!(matches!(err, SetupError::Failed(_)), "{err:?}");
    });
}
