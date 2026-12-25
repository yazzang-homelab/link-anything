//! Dedicated real-time OS thread ("Control Island") owning `Box<dyn InputInjector>` exclusively.
//!
//! Decouples OS input injection (`SendInput` / `uinput` / `CGEventPost`) from Tokio async worker
//! threads and video capture/encode locks:
//! - Priority bounded FIFO (cap 256) for clicks (with atomic position barrier), keys, scroll, text,
//!   and display updates.
//! - Latest-only motion mailbox for `MouseMoveAbs` so bursts of pointer moves coalesce to 1 latest
//!   coordinate and never queue behind stale moves or delay clicks/keys.
//! - Revocation `control_epoch` check immediately before OS injection so revoked/kicked sessions
//!   cannot replay stale queued events.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use link_capture::{CaptureError, ClipboardProvider, InputInjector};
use link_protocol::{
    BinaryInputAck, DisplayInfo, InputEvent, KeyModifiers, MouseBtn, INPUT_ACK_DENIED,
    INPUT_ACK_FAILED, INPUT_ACK_INJECTED,
};
use tokio::sync::mpsc;

pub const RELIABLE_QUEUE_CAP: usize = 256;
/// Releases are accepted beyond [`RELIABLE_QUEUE_CAP`], up to this many events in total.
const RELEASE_QUEUE_CAP: usize = 4096;

/// Time for the focused host app to publish its selection after a forwarded copy/cut shortcut
/// before the clipboard is read back.
const CLIPBOARD_READBACK_SETTLE: Duration = Duration::from_millis(120);

/// Receives host clipboard text produced by an ordered [`ExecutorPayload::ClipboardReadback`].
pub type ClipboardReplyFn = Box<dyn FnOnce(String) + Send>;

pub enum ExecutorPayload {
    MouseButtonWithPos {
        button: MouseBtn,
        down: bool,
        pos: Option<(f64, f64)>,
        display_id: Option<String>,
    },
    MouseMoveRel {
        dx: f64,
        dy: f64,
    },
    MouseScroll {
        dx: f64,
        dy: f64,
    },
    Key {
        code: String,
        key: String,
        down: bool,
        modifiers: KeyModifiers,
    },
    Text {
        text: String,
    },
    ImeToggle,
    RawEvent(InputEvent),
    UpdateDisplays(Vec<DisplayInfo>),
    /// Ordered clipboard write: completes before any later queued input is injected, so a
    /// following paste shortcut reads `text`.
    ClipboardSet {
        text: String,
    },
    /// Ordered clipboard read: runs after every earlier queued input (e.g. a forwarded copy
    /// shortcut) and hands the host clipboard text to `reply`.
    ClipboardReadback {
        reply: ClipboardReplyFn,
    },
}

impl ExecutorPayload {
    /// Letting go of a key or button. Never dropped: a lost press costs one letter, a lost release
    /// leaves the key held down on the host.
    fn is_release(&self) -> bool {
        matches!(
            self,
            Self::MouseButtonWithPos { down: false, .. }
                | Self::Key { down: false, .. }
                | Self::RawEvent(
                    InputEvent::MouseButton { down: false, .. }
                        | InputEvent::Key { down: false, .. }
                )
        )
    }
}

/// How an event relates to a pointer move that is still waiting.
enum PointerUse {
    /// It happens wherever the pointer is, so the move has to come first.
    Current,
    /// It says itself where it happens. The older move would only pull the pointer back.
    Own,
    None,
}

impl ExecutorPayload {
    fn pointer_use(&self) -> PointerUse {
        match self {
            Self::MouseButtonWithPos { pos: Some(_), .. }
            | Self::RawEvent(InputEvent::MouseMoveAbs { .. }) => PointerUse::Own,
            Self::MouseButtonWithPos { pos: None, .. }
            | Self::MouseMoveRel { .. }
            | Self::MouseScroll { .. }
            | Self::RawEvent(
                InputEvent::MouseButton { .. }
                | InputEvent::MouseMoveRel { .. }
                | InputEvent::MouseScroll { .. },
            ) => PointerUse::Current,
            _ => PointerUse::None,
        }
    }
}

impl std::fmt::Debug for ExecutorPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MouseButtonWithPos {
                button,
                down,
                pos,
                display_id,
            } => f
                .debug_struct("MouseButtonWithPos")
                .field("button", button)
                .field("down", down)
                .field("pos", pos)
                .field("display_id", display_id)
                .finish(),
            Self::MouseMoveRel { dx, dy } => f
                .debug_struct("MouseMoveRel")
                .field("dx", dx)
                .field("dy", dy)
                .finish(),
            Self::MouseScroll { dx, dy } => f
                .debug_struct("MouseScroll")
                .field("dx", dx)
                .field("dy", dy)
                .finish(),
            Self::Key {
                code,
                key,
                down,
                modifiers,
            } => f
                .debug_struct("Key")
                .field("code", code)
                .field("key", key)
                .field("down", down)
                .field("modifiers", modifiers)
                .finish(),
            Self::Text { text } => f.debug_struct("Text").field("len", &text.len()).finish(),
            Self::ImeToggle => f.write_str("ImeToggle"),
            Self::RawEvent(ev) => f.debug_tuple("RawEvent").field(ev).finish(),
            Self::UpdateDisplays(d) => f.debug_tuple("UpdateDisplays").field(&d.len()).finish(),
            Self::ClipboardSet { text } => f
                .debug_struct("ClipboardSet")
                .field("len", &text.len())
                .finish(),
            Self::ClipboardReadback { .. } => f.write_str("ClipboardReadback"),
        }
    }
}

struct QueuedReliable {
    epoch: Option<u64>,
    seq: u32,
    client_ts_ms: u32,
    enqueued_at: Instant,
    payload: ExecutorPayload,
    ack_tx: Option<mpsc::Sender<BinaryInputAck>>,
    done_tx: Option<std::sync::mpsc::SyncSender<()>>,
}

struct QueuedMove {
    epoch: u64,
    seq: u32,
    client_ts_ms: u32,
    enqueued_at: Instant,
    x: f64,
    y: f64,
    display_id: Option<String>,
    ack_tx: Option<mpsc::Sender<BinaryInputAck>>,
}

struct ExecutorQueueState {
    reliable: VecDeque<QueuedReliable>,
    latest_move: Option<QueuedMove>,
    shutdown: bool,
}

impl ExecutorQueueState {
    /// Queues an event. Moves wait in a mailbox that events overtake, so the waiting one is settled
    /// here; otherwise a tap would land where the pointer was before. Returns whether it was dropped.
    fn push(&mut self, item: QueuedReliable) -> bool {
        let mut superseded = false;
        match item.payload.pointer_use() {
            PointerUse::Current => {
                if let Some(mv) = self.latest_move.take() {
                    self.reliable.push_back(QueuedReliable {
                        epoch: Some(mv.epoch),
                        seq: mv.seq,
                        client_ts_ms: mv.client_ts_ms,
                        enqueued_at: mv.enqueued_at,
                        payload: ExecutorPayload::RawEvent(InputEvent::MouseMoveAbs {
                            x: mv.x,
                            y: mv.y,
                            display_id: mv.display_id,
                        }),
                        ack_tx: mv.ack_tx,
                        done_tx: None,
                    });
                }
            }
            PointerUse::Own => superseded = self.latest_move.take().is_some(),
            PointerUse::None => {}
        }
        self.reliable.push_back(item);
        superseded
    }
}

pub struct InputExecutor {
    shared: Arc<(Mutex<ExecutorQueueState>, Condvar)>,
    control_epoch: Arc<AtomicU64>,
    coalesced_moves: Arc<AtomicU64>,
    dropped_reliable: Arc<AtomicU64>,
    injected_count: Arc<AtomicU64>,
    last_injection: Arc<Mutex<Option<Instant>>>,
    shutdown_flag: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

/// Notes when input was last passed to the system.
struct TimedInjector {
    inner: Box<dyn InputInjector>,
    last_injection: Arc<Mutex<Option<Instant>>>,
}

impl InputInjector for TimedInjector {
    fn inject(&mut self, event: &InputEvent) -> Result<(), CaptureError> {
        let result = self.inner.inject(event);
        *self.last_injection.lock().expect("injection time lock") = Some(Instant::now());
        result
    }

    fn update_displays(&mut self, displays: &[DisplayInfo]) {
        self.inner.update_displays(displays);
    }

    fn backend_name(&self) -> &'static str {
        self.inner.backend_name()
    }
}

impl InputExecutor {
    pub fn new(
        injector: Box<dyn InputInjector>,
        clipboard: Arc<dyn ClipboardProvider>,
        control_epoch: Arc<AtomicU64>,
    ) -> Self {
        let shared = Arc::new((
            Mutex::new(ExecutorQueueState {
                reliable: VecDeque::with_capacity(64),
                latest_move: None,
                shutdown: false,
            }),
            Condvar::new(),
        ));
        let coalesced_moves = Arc::new(AtomicU64::new(0));
        let dropped_reliable = Arc::new(AtomicU64::new(0));
        let injected_count = Arc::new(AtomicU64::new(0));
        let shutdown_flag = Arc::new(AtomicBool::new(false));

        let shared_bg = Arc::clone(&shared);
        let epoch_bg = Arc::clone(&control_epoch);
        let injected_bg = Arc::clone(&injected_count);
        let last_injection = Arc::default();
        let injector = Box::new(TimedInjector {
            inner: injector,
            last_injection: Arc::clone(&last_injection),
        });
        let worker = std::thread::Builder::new()
            .name("link-input-island".into())
            .spawn(move || {
                executor_thread_loop(injector, clipboard, shared_bg, epoch_bg, injected_bg);
            })
            .ok();

        Self {
            shared,
            control_epoch,
            coalesced_moves,
            dropped_reliable,
            injected_count,
            last_injection,
            shutdown_flag,
            worker,
        }
    }

    pub fn last_injection(&self) -> Option<Instant> {
        *self.last_injection.lock().expect("injection time lock")
    }

    #[allow(clippy::too_many_arguments)]
    pub fn submit_move(
        &self,
        epoch: u64,
        seq: u32,
        client_ts_ms: u32,
        x: f64,
        y: f64,
        display_id: Option<String>,
        ack_tx: Option<mpsc::Sender<BinaryInputAck>>,
    ) {
        let (lock, cv) = &*self.shared;
        if let Ok(mut st) = lock.lock() {
            if st.shutdown {
                return;
            }
            if st.latest_move.is_some() {
                self.coalesced_moves.fetch_add(1, Ordering::Relaxed);
            }
            st.latest_move = Some(QueuedMove {
                epoch,
                seq,
                client_ts_ms,
                enqueued_at: Instant::now(),
                x,
                y,
                display_id,
                ack_tx,
            });
            cv.notify_one();
        }
    }

    pub fn submit_reliable(
        &self,
        epoch: u64,
        seq: u32,
        client_ts_ms: u32,
        payload: ExecutorPayload,
        ack_tx: Option<mpsc::Sender<BinaryInputAck>>,
    ) -> bool {
        let (lock, cv) = &*self.shared;
        if let Ok(mut st) = lock.lock() {
            if st.shutdown {
                return false;
            }
            let cap = if payload.is_release() {
                RELEASE_QUEUE_CAP
            } else {
                RELIABLE_QUEUE_CAP
            };
            if st.reliable.len() >= cap {
                self.dropped_reliable.fetch_add(1, Ordering::Relaxed);
                return false;
            }
            let superseded = st.push(QueuedReliable {
                epoch: Some(epoch),
                seq,
                client_ts_ms,
                enqueued_at: Instant::now(),
                payload,
                ack_tx,
                done_tx: None,
            });
            if superseded {
                self.coalesced_moves.fetch_add(1, Ordering::Relaxed);
            }
            cv.notify_one();
            return true;
        }
        false
    }

    /// Synchronously injects an `InputEvent` through the dedicated thread and waits for completion.
    /// Preserves deterministic ordering for legacy text WS handlers and unit tests while keeping
    /// `Box<dyn InputInjector>` exclusively owned by `"link-input-island"`.
    pub fn submit_sync_event(&self, ev: &InputEvent) {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let (lock, cv) = &*self.shared;
        if let Ok(mut st) = lock.lock() {
            if st.shutdown {
                return;
            }
            st.push(QueuedReliable {
                epoch: None,
                seq: 0,
                client_ts_ms: 0,
                enqueued_at: Instant::now(),
                payload: ExecutorPayload::RawEvent(ev.clone()),
                ack_tx: None,
                done_tx: Some(tx),
            });
            cv.notify_one();
        } else {
            return;
        }
        let _ = rx.recv_timeout(Duration::from_millis(250));
    }

    pub fn update_displays(&self, displays: Vec<DisplayInfo>) {
        let (lock, cv) = &*self.shared;
        if let Ok(mut st) = lock.lock() {
            if st.shutdown {
                return;
            }
            st.reliable.push_back(QueuedReliable {
                epoch: None,
                seq: 0,
                client_ts_ms: 0,
                enqueued_at: Instant::now(),
                payload: ExecutorPayload::UpdateDisplays(displays),
                ack_tx: None,
                done_tx: None,
            });
            cv.notify_one();
        }
    }

    pub fn coalesced_moves(&self) -> u64 {
        self.coalesced_moves.load(Ordering::Relaxed)
    }

    pub fn dropped_reliable(&self) -> u64 {
        self.dropped_reliable.load(Ordering::Relaxed)
    }

    pub fn injected_count(&self) -> u64 {
        self.injected_count.load(Ordering::Relaxed)
    }

    pub fn current_epoch(&self) -> u64 {
        self.control_epoch.load(Ordering::Acquire)
    }
}

impl Drop for InputExecutor {
    fn drop(&mut self) {
        self.shutdown_flag.store(true, Ordering::SeqCst);
        let (lock, cv) = &*self.shared;
        if let Ok(mut st) = lock.lock() {
            st.shutdown = true;
            cv.notify_all();
        }
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

fn executor_thread_loop(
    mut injector: Box<dyn InputInjector>,
    clipboard: Arc<dyn ClipboardProvider>,
    shared: Arc<(Mutex<ExecutorQueueState>, Condvar)>,
    control_epoch: Arc<AtomicU64>,
    injected_count: Arc<AtomicU64>,
) {
    let (lock, cv) = &*shared;
    loop {
        let (reliable_batch, move_item) = {
            let mut st = match lock.lock() {
                Ok(g) => g,
                Err(_) => break,
            };
            while !st.shutdown && st.reliable.is_empty() && st.latest_move.is_none() {
                st = match cv.wait(st) {
                    Ok(g) => g,
                    Err(_) => return,
                };
            }
            if st.shutdown && st.reliable.is_empty() && st.latest_move.is_none() {
                break;
            }
            // Drain up to 8 reliable events first (clicks/keys preempt motion floods), then
            // take the latest move mailbox so pointer motion never starves.
            let mut batch = Vec::with_capacity(8);
            for _ in 0..8 {
                if let Some(item) = st.reliable.pop_front() {
                    batch.push(item);
                } else {
                    break;
                }
            }
            let mv = st.latest_move.take();
            (batch, mv)
        };

        for item in reliable_batch {
            let status = if let Some(req_epoch) = item.epoch {
                if req_epoch != control_epoch.load(Ordering::Acquire) && !item.payload.is_release()
                {
                    INPUT_ACK_DENIED
                } else {
                    execute_reliable_payload(
                        &mut *injector,
                        clipboard.as_ref(),
                        item.payload,
                        &injected_count,
                    )
                }
            } else {
                execute_reliable_payload(
                    &mut *injector,
                    clipboard.as_ref(),
                    item.payload,
                    &injected_count,
                )
            };

            if let Some(ack_tx) = item.ack_tx {
                let host_exec_us =
                    item.enqueued_at.elapsed().as_micros().min(u32::MAX as u128) as u32;
                let _ = ack_tx.try_send(BinaryInputAck {
                    status,
                    seq: item.seq,
                    client_ts_ms: item.client_ts_ms,
                    host_exec_us,
                });
            }
            if let Some(done) = item.done_tx {
                let _ = done.send(());
            }
        }

        if let Some(mv) = move_item {
            let status = if mv.epoch != control_epoch.load(Ordering::Acquire) {
                INPUT_ACK_DENIED
            } else {
                let ev = InputEvent::MouseMoveAbs {
                    x: mv.x,
                    y: mv.y,
                    display_id: mv.display_id,
                };
                match injector.inject(&ev) {
                    Ok(()) => {
                        injected_count.fetch_add(1, Ordering::Relaxed);
                        INPUT_ACK_INJECTED
                    }
                    Err(_) => INPUT_ACK_FAILED,
                }
            };
            if let Some(ack_tx) = mv.ack_tx {
                let host_exec_us =
                    mv.enqueued_at.elapsed().as_micros().min(u32::MAX as u128) as u32;
                let _ = ack_tx.try_send(BinaryInputAck {
                    status,
                    seq: mv.seq,
                    client_ts_ms: mv.client_ts_ms,
                    host_exec_us,
                });
            }
        }
    }
}

fn execute_reliable_payload(
    injector: &mut dyn InputInjector,
    clipboard: &dyn ClipboardProvider,
    payload: ExecutorPayload,
    injected_count: &AtomicU64,
) -> u8 {
    match payload {
        ExecutorPayload::UpdateDisplays(displays) => {
            injector.update_displays(&displays);
            INPUT_ACK_INJECTED
        }
        ExecutorPayload::ClipboardSet { text } => match clipboard.set_text(&text) {
            Ok(()) => INPUT_ACK_INJECTED,
            Err(e) => {
                tracing::warn!(error = %e, "ordered clipboard set failed");
                INPUT_ACK_FAILED
            }
        },
        ExecutorPayload::ClipboardReadback { reply } => {
            std::thread::sleep(CLIPBOARD_READBACK_SETTLE);
            match clipboard.get_text() {
                Ok(text) => {
                    reply(text);
                    INPUT_ACK_INJECTED
                }
                Err(e) => {
                    tracing::warn!(error = %e, "ordered clipboard readback failed");
                    INPUT_ACK_FAILED
                }
            }
        }
        ExecutorPayload::MouseButtonWithPos {
            button,
            down,
            pos,
            display_id,
        } => {
            if let Some((x, y)) = pos {
                let _ = injector.inject(&InputEvent::MouseMoveAbs { x, y, display_id });
            }
            match injector.inject(&InputEvent::MouseButton { button, down }) {
                Ok(()) => {
                    injected_count.fetch_add(1, Ordering::Relaxed);
                    INPUT_ACK_INJECTED
                }
                Err(_) => INPUT_ACK_FAILED,
            }
        }
        ExecutorPayload::MouseMoveRel { dx, dy } => {
            match injector.inject(&InputEvent::MouseMoveRel { dx, dy }) {
                Ok(()) => {
                    injected_count.fetch_add(1, Ordering::Relaxed);
                    INPUT_ACK_INJECTED
                }
                Err(_) => INPUT_ACK_FAILED,
            }
        }
        ExecutorPayload::MouseScroll { dx, dy } => {
            match injector.inject(&InputEvent::MouseScroll { dx, dy }) {
                Ok(()) => {
                    injected_count.fetch_add(1, Ordering::Relaxed);
                    INPUT_ACK_INJECTED
                }
                Err(_) => INPUT_ACK_FAILED,
            }
        }
        ExecutorPayload::Key {
            code,
            key,
            down,
            modifiers,
        } => {
            match injector.inject(&InputEvent::Key {
                code,
                key,
                down,
                modifiers,
            }) {
                Ok(()) => {
                    injected_count.fetch_add(1, Ordering::Relaxed);
                    INPUT_ACK_INJECTED
                }
                Err(_) => INPUT_ACK_FAILED,
            }
        }
        ExecutorPayload::Text { text } => match injector.inject(&InputEvent::Text { text }) {
            Ok(()) => {
                injected_count.fetch_add(1, Ordering::Relaxed);
                INPUT_ACK_INJECTED
            }
            Err(_) => INPUT_ACK_FAILED,
        },
        ExecutorPayload::ImeToggle => match injector.inject(&InputEvent::ImeToggle) {
            Ok(()) => {
                injected_count.fetch_add(1, Ordering::Relaxed);
                INPUT_ACK_INJECTED
            }
            Err(_) => INPUT_ACK_FAILED,
        },
        ExecutorPayload::RawEvent(ev) => match injector.inject(&ev) {
            Ok(()) => {
                injected_count.fetch_add(1, Ordering::Relaxed);
                INPUT_ACK_INJECTED
            }
            Err(_) => INPUT_ACK_FAILED,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use link_capture::headless::MemoryClipboard;

    /// Blocks on the first event until told to go on, so that a test can fill the queue behind it.
    struct GatedInjector {
        gate: std::sync::mpsc::Receiver<()>,
        waited: bool,
        seen: Arc<Mutex<Vec<InputEvent>>>,
    }

    impl InputInjector for GatedInjector {
        fn inject(&mut self, event: &InputEvent) -> Result<(), CaptureError> {
            if !std::mem::replace(&mut self.waited, true) {
                let _ = self.gate.recv();
            }
            self.seen.lock().unwrap().push(event.clone());
            Ok(())
        }
        fn backend_name(&self) -> &'static str {
            "gated"
        }
    }

    fn key(code: &str, down: bool) -> ExecutorPayload {
        ExecutorPayload::Key {
            code: code.into(),
            key: String::new(),
            down,
            modifiers: KeyModifiers::default(),
        }
    }

    type Seen = Arc<Mutex<Vec<InputEvent>>>;

    fn gated_executor(
        epoch: &Arc<AtomicU64>,
    ) -> (InputExecutor, std::sync::mpsc::Sender<()>, Seen) {
        let (open_gate, gate) = std::sync::mpsc::channel();
        let seen = Seen::default();
        let exec = InputExecutor::new(
            Box::new(GatedInjector {
                gate,
                waited: false,
                seen: Arc::clone(&seen),
            }),
            Arc::new(MemoryClipboard::default()),
            Arc::clone(epoch),
        );
        (exec, open_gate, seen)
    }

    #[test]
    fn a_click_lands_where_the_pointer_was_sent_before() {
        let button = |down: bool, pos: Option<(f64, f64)>| ExecutorPayload::MouseButtonWithPos {
            button: MouseBtn::Left,
            down,
            pos,
            display_id: None,
        };
        let epoch = Arc::new(AtomicU64::new(1));
        let (exec, open_gate, seen) = gated_executor(&epoch);
        assert!(exec.submit_reliable(1, 0, 0, key("ShiftLeft", true), None));

        // A tap: the pointer goes there, then the button without a position.
        exec.submit_move(1, 0, 0, 0.1, 0.1, None, None);
        exec.submit_move(1, 0, 0, 0.2, 0.2, None, None);
        assert!(exec.submit_reliable(1, 0, 0, button(true, None), None));
        assert!(exec.submit_reliable(1, 0, 0, button(false, None), None));
        // A click that says where it happens must not be followed by the older move.
        exec.submit_move(1, 0, 0, 0.3, 0.3, None, None);
        assert!(exec.submit_reliable(1, 0, 0, button(true, Some((0.4, 0.4))), None));
        assert!(exec.submit_reliable(1, 0, 0, button(false, Some((0.4, 0.4))), None));
        open_gate.send(()).unwrap();
        exec.submit_sync_event(&InputEvent::ImeToggle);

        let seen: Vec<String> = seen
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                InputEvent::MouseMoveAbs { x, .. } => Some(format!("move {x}")),
                InputEvent::MouseButton { down: true, .. } => Some("down".into()),
                InputEvent::MouseButton { down: false, .. } => Some("up".into()),
                _ => None,
            })
            .collect();
        assert_eq!(
            seen,
            ["move 0.2", "down", "up", "move 0.4", "down", "move 0.4", "up"]
        );
    }

    #[test]
    fn releases_survive_a_full_queue_and_a_leaving_viewer() {
        let epoch = Arc::new(AtomicU64::new(1));
        let (exec, open_gate, seen) = gated_executor(&epoch);
        assert!(exec.submit_reliable(1, 0, 0, key("ShiftLeft", true), None));
        // The worker takes a few events with it before it blocks; fill whatever is left.
        while exec.submit_reliable(1, 0, 0, key("KeyA", true), None) {}
        assert!(exec.submit_reliable(1, 0, 0, key("ShiftLeft", false), None));
        epoch.store(2, Ordering::Release);
        open_gate.send(()).unwrap();
        exec.submit_sync_event(&InputEvent::ImeToggle);

        let seen = seen.lock().unwrap();
        let released = |code: &str| {
            seen.iter()
                .any(|e| matches!(e, InputEvent::Key { code: c, down: false, .. } if c == code))
        };
        assert!(released("ShiftLeft"), "{} events", seen.len());
        let presses = seen
            .iter()
            .filter(|e| matches!(e, InputEvent::Key { down: true, .. }))
            .count();
        assert!(presses < RELIABLE_QUEUE_CAP, "old presses must be dropped");
    }
}
