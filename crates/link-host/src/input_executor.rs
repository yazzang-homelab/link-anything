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

use link_capture::InputInjector;
use link_protocol::{
    BinaryInputAck, DisplayInfo, InputEvent, KeyModifiers, MouseBtn, INPUT_ACK_DENIED,
    INPUT_ACK_FAILED, INPUT_ACK_INJECTED,
};
use tokio::sync::mpsc;

pub const RELIABLE_QUEUE_CAP: usize = 256;

#[derive(Debug, Clone)]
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

pub struct InputExecutor {
    shared: Arc<(Mutex<ExecutorQueueState>, Condvar)>,
    control_epoch: Arc<AtomicU64>,
    coalesced_moves: Arc<AtomicU64>,
    dropped_reliable: Arc<AtomicU64>,
    injected_count: Arc<AtomicU64>,
    shutdown_flag: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl InputExecutor {
    pub fn new(injector: Box<dyn InputInjector>, control_epoch: Arc<AtomicU64>) -> Self {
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
        let worker = std::thread::Builder::new()
            .name("link-input-island".into())
            .spawn(move || {
                executor_thread_loop(injector, shared_bg, epoch_bg, injected_bg);
            })
            .ok();

        Self {
            shared,
            control_epoch,
            coalesced_moves,
            dropped_reliable,
            injected_count,
            shutdown_flag,
            worker,
        }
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
            if st.reliable.len() >= RELIABLE_QUEUE_CAP {
                self.dropped_reliable.fetch_add(1, Ordering::Relaxed);
                return false;
            }
            st.reliable.push_back(QueuedReliable {
                epoch: Some(epoch),
                seq,
                client_ts_ms,
                enqueued_at: Instant::now(),
                payload,
                ack_tx,
                done_tx: None,
            });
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
            st.reliable.push_back(QueuedReliable {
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
                if req_epoch != control_epoch.load(Ordering::Acquire) {
                    INPUT_ACK_DENIED
                } else {
                    execute_reliable_payload(&mut *injector, &item.payload, &injected_count)
                }
            } else {
                execute_reliable_payload(&mut *injector, &item.payload, &injected_count)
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
    payload: &ExecutorPayload,
    injected_count: &AtomicU64,
) -> u8 {
    match payload {
        ExecutorPayload::UpdateDisplays(displays) => {
            injector.update_displays(displays);
            INPUT_ACK_INJECTED
        }
        ExecutorPayload::MouseButtonWithPos {
            button,
            down,
            pos,
            display_id,
        } => {
            if let Some((x, y)) = pos {
                let _ = injector.inject(&InputEvent::MouseMoveAbs {
                    x: *x,
                    y: *y,
                    display_id: display_id.clone(),
                });
            }
            match injector.inject(&InputEvent::MouseButton {
                button: *button,
                down: *down,
            }) {
                Ok(()) => {
                    injected_count.fetch_add(1, Ordering::Relaxed);
                    INPUT_ACK_INJECTED
                }
                Err(_) => INPUT_ACK_FAILED,
            }
        }
        ExecutorPayload::MouseMoveRel { dx, dy } => {
            match injector.inject(&InputEvent::MouseMoveRel { dx: *dx, dy: *dy }) {
                Ok(()) => {
                    injected_count.fetch_add(1, Ordering::Relaxed);
                    INPUT_ACK_INJECTED
                }
                Err(_) => INPUT_ACK_FAILED,
            }
        }
        ExecutorPayload::MouseScroll { dx, dy } => {
            match injector.inject(&InputEvent::MouseScroll { dx: *dx, dy: *dy }) {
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
                code: code.clone(),
                key: key.clone(),
                down: *down,
                modifiers: *modifiers,
            }) {
                Ok(()) => {
                    injected_count.fetch_add(1, Ordering::Relaxed);
                    INPUT_ACK_INJECTED
                }
                Err(_) => INPUT_ACK_FAILED,
            }
        }
        ExecutorPayload::Text { text } => {
            match injector.inject(&InputEvent::Text { text: text.clone() }) {
                Ok(()) => {
                    injected_count.fetch_add(1, Ordering::Relaxed);
                    INPUT_ACK_INJECTED
                }
                Err(_) => INPUT_ACK_FAILED,
            }
        }
        ExecutorPayload::ImeToggle => match injector.inject(&InputEvent::ImeToggle) {
            Ok(()) => {
                injected_count.fetch_add(1, Ordering::Relaxed);
                INPUT_ACK_INJECTED
            }
            Err(_) => INPUT_ACK_FAILED,
        },
        ExecutorPayload::RawEvent(ev) => match injector.inject(ev) {
            Ok(()) => {
                injected_count.fetch_add(1, Ordering::Relaxed);
                INPUT_ACK_INJECTED
            }
            Err(_) => INPUT_ACK_FAILED,
        },
    }
}
