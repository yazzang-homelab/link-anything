//! Dynamic `libpipewire-0.3.so.0` loader and SPA 0.2 format negotiation for
//! receiving Wayland ScreenCast video frames without requiring C `-dev` headers.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::os::fd::{AsRawFd, OwnedFd};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use libloading::{Library, Symbol};

use crate::{CaptureError, CaptureStatus, DirtyRect, PixelFormat, RawFrame};

// PipeWire / SPA ABI 0.2 / 0.3 constants (verified against libpipewire-0.3.so.0).
const PW_DIRECTION_INPUT: u32 = 0;
const PW_STREAM_FLAG_AUTOCONNECT: u32 = 1 << 0;
const PW_STREAM_FLAG_MAP_BUFFERS: u32 = 1 << 2;
const PW_VERSION_STREAM_EVENTS: u32 = 2;

const SPA_TYPE_ID: u32 = 3;
const SPA_TYPE_RECTANGLE: u32 = 10;
const SPA_TYPE_FRACTION: u32 = 11;
const SPA_TYPE_OBJECT: u32 = 15;
const SPA_TYPE_CHOICE: u32 = 19;

const SPA_CHOICE_RANGE: u32 = 1;
const SPA_CHOICE_ENUM: u32 = 3;

const SPA_PARAM_ENUM_FORMAT: u32 = 3;
const SPA_PARAM_FORMAT: u32 = 4;

const SPA_TYPE_OBJECT_FORMAT: u32 = 0x0004_0003;
const SPA_FORMAT_MEDIA_TYPE: u32 = 0x0000_0001;
const SPA_FORMAT_MEDIA_SUBTYPE: u32 = 0x0000_0002;
const SPA_FORMAT_VIDEO_FORMAT: u32 = 0x0002_0001;
const SPA_FORMAT_VIDEO_SIZE: u32 = 0x0002_0003;
const SPA_FORMAT_VIDEO_FRAMERATE: u32 = 0x0002_0004;

const SPA_MEDIA_TYPE_VIDEO: u32 = 2;
const SPA_MEDIA_SUBTYPE_RAW: u32 = 1;

const SPA_VIDEO_FORMAT_RGBX: u32 = 7;
const SPA_VIDEO_FORMAT_BGRX: u32 = 8;
const SPA_VIDEO_FORMAT_RGBA: u32 = 11;
const SPA_VIDEO_FORMAT_BGRA: u32 = 12;

const SPA_DATA_MEM_PTR: u32 = 1;
const SPA_DATA_MEM_FD: u32 = 2;
const SPA_DATA_DMA_BUF: u32 = 3;

#[repr(C)]
#[derive(Default, Copy, Clone)]
pub struct SpaHook {
    _link: [usize; 2],
    _funcs: [usize; 2],
    _removed: usize,
    _priv: usize,
}

#[repr(C)]
#[derive(Copy, Clone, Debug)]
struct SpaPodHeader {
    size: u32,
    kind: u32,
}

#[repr(C)]
struct SpaChunk {
    offset: u32,
    size: u32,
    stride: i32,
    _flags: i32,
}

#[repr(C)]
struct SpaData {
    kind: u32,
    flags: u32,
    fd: i64,
    mapoffset: u32,
    maxsize: u32,
    data: *mut c_void,
    chunk: *mut SpaChunk,
}

#[repr(C)]
struct SpaBuffer {
    n_metas: u32,
    n_datas: u32,
    _metas: *mut c_void,
    datas: *mut SpaData,
}

#[repr(C)]
struct PwBuffer {
    buffer: *mut SpaBuffer,
    _user_data: *mut c_void,
    _size: u64,
    _requested: u64,
}

#[repr(C)]
struct PwStreamEvents {
    version: u32,
    _pad: u32,
    destroy: Option<unsafe extern "C" fn(*mut c_void)>,
    state_changed: Option<unsafe extern "C" fn(*mut c_void, c_int, c_int, *const c_char)>,
    control_info: Option<unsafe extern "C" fn(*mut c_void, u32, *const c_void)>,
    io_changed: Option<unsafe extern "C" fn(*mut c_void, u32, *mut c_void, u32)>,
    param_changed: Option<unsafe extern "C" fn(*mut c_void, u32, *const SpaPodHeader)>,
    add_buffer: Option<unsafe extern "C" fn(*mut c_void, *mut PwBuffer)>,
    remove_buffer: Option<unsafe extern "C" fn(*mut c_void, *mut PwBuffer)>,
    process: Option<unsafe extern "C" fn(*mut c_void)>,
    drained: Option<unsafe extern "C" fn(*mut c_void)>,
    command: Option<unsafe extern "C" fn(*mut c_void, *const c_void)>,
    trigger_done: Option<unsafe extern "C" fn(*mut c_void)>,
}

type PwInitFn = unsafe extern "C" fn(*mut c_int, *mut *mut *mut c_char);
type PwThreadLoopNewFn = unsafe extern "C" fn(*const c_char, *const c_void) -> *mut c_void;
type PwThreadLoopStartFn = unsafe extern "C" fn(*mut c_void) -> c_int;
type PwThreadLoopStopFn = unsafe extern "C" fn(*mut c_void);
type PwThreadLoopDestroyFn = unsafe extern "C" fn(*mut c_void);
type PwThreadLoopLockFn = unsafe extern "C" fn(*mut c_void);
type PwThreadLoopUnlockFn = unsafe extern "C" fn(*mut c_void);
type PwThreadLoopGetLoopFn = unsafe extern "C" fn(*mut c_void) -> *mut c_void;

type PwContextNewFn = unsafe extern "C" fn(*mut c_void, *mut c_void, usize) -> *mut c_void;
type PwContextDestroyFn = unsafe extern "C" fn(*mut c_void);
type PwContextConnectFdFn =
    unsafe extern "C" fn(*mut c_void, c_int, *mut c_void, usize) -> *mut c_void;
type PwCoreDisconnectFn = unsafe extern "C" fn(*mut c_void) -> c_int;

type PwPropertiesNewFn = unsafe extern "C" fn(*const c_char, ...) -> *mut c_void;
type PwPropertiesSetFn = unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int;

type PwStreamNewFn = unsafe extern "C" fn(*mut c_void, *const c_char, *mut c_void) -> *mut c_void;
type PwStreamDestroyFn = unsafe extern "C" fn(*mut c_void);
type PwStreamAddListenerFn =
    unsafe extern "C" fn(*mut c_void, *mut SpaHook, *const PwStreamEvents, *mut c_void);
type PwStreamConnectFn =
    unsafe extern "C" fn(*mut c_void, u32, u32, u32, *mut *const SpaPodHeader, u32) -> c_int;
type PwStreamDequeueBufferFn = unsafe extern "C" fn(*mut c_void) -> *mut PwBuffer;
type PwStreamQueueBufferFn = unsafe extern "C" fn(*mut c_void, *mut PwBuffer) -> c_int;

struct PipeWireApi {
    _lib: Library,
    pw_init: PwInitFn,
    pw_thread_loop_new: PwThreadLoopNewFn,
    pw_thread_loop_start: PwThreadLoopStartFn,
    pw_thread_loop_stop: PwThreadLoopStopFn,
    pw_thread_loop_destroy: PwThreadLoopDestroyFn,
    pw_thread_loop_lock: PwThreadLoopLockFn,
    pw_thread_loop_unlock: PwThreadLoopUnlockFn,
    pw_thread_loop_get_loop: PwThreadLoopGetLoopFn,
    pw_context_new: PwContextNewFn,
    pw_context_destroy: PwContextDestroyFn,
    pw_context_connect_fd: PwContextConnectFdFn,
    pw_core_disconnect: PwCoreDisconnectFn,
    pw_properties_new: PwPropertiesNewFn,
    pw_properties_set: PwPropertiesSetFn,
    pw_stream_new: PwStreamNewFn,
    pw_stream_destroy: PwStreamDestroyFn,
    pw_stream_add_listener: PwStreamAddListenerFn,
    pw_stream_connect: PwStreamConnectFn,
    pw_stream_dequeue_buffer: PwStreamDequeueBufferFn,
    pw_stream_queue_buffer: PwStreamQueueBufferFn,
}

impl PipeWireApi {
    unsafe fn load() -> Result<Self, CaptureError> {
        let lib = Library::new("libpipewire-0.3.so.0").map_err(|e| {
            CaptureError::Unavailable(format!("failed to load libpipewire-0.3.so.0: {e}"))
        })?;

        macro_rules! sym {
            ($name:literal, $ty:ty) => {{
                let s: Symbol<'_, $ty> = lib.get($name).map_err(|e| {
                    CaptureError::Unavailable(format!(
                        "missing PipeWire symbol {}: {e}",
                        String::from_utf8_lossy($name)
                    ))
                })?;
                *s
            }};
        }

        Ok(Self {
            pw_init: sym!(b"pw_init\0", PwInitFn),
            pw_thread_loop_new: sym!(b"pw_thread_loop_new\0", PwThreadLoopNewFn),
            pw_thread_loop_start: sym!(b"pw_thread_loop_start\0", PwThreadLoopStartFn),
            pw_thread_loop_stop: sym!(b"pw_thread_loop_stop\0", PwThreadLoopStopFn),
            pw_thread_loop_destroy: sym!(b"pw_thread_loop_destroy\0", PwThreadLoopDestroyFn),
            pw_thread_loop_lock: sym!(b"pw_thread_loop_lock\0", PwThreadLoopLockFn),
            pw_thread_loop_unlock: sym!(b"pw_thread_loop_unlock\0", PwThreadLoopUnlockFn),
            pw_thread_loop_get_loop: sym!(b"pw_thread_loop_get_loop\0", PwThreadLoopGetLoopFn),
            pw_context_new: sym!(b"pw_context_new\0", PwContextNewFn),
            pw_context_destroy: sym!(b"pw_context_destroy\0", PwContextDestroyFn),
            pw_context_connect_fd: sym!(b"pw_context_connect_fd\0", PwContextConnectFdFn),
            pw_core_disconnect: sym!(b"pw_core_disconnect\0", PwCoreDisconnectFn),
            pw_properties_new: sym!(b"pw_properties_new\0", PwPropertiesNewFn),
            pw_properties_set: sym!(b"pw_properties_set\0", PwPropertiesSetFn),
            pw_stream_new: sym!(b"pw_stream_new\0", PwStreamNewFn),
            pw_stream_destroy: sym!(b"pw_stream_destroy\0", PwStreamDestroyFn),
            pw_stream_add_listener: sym!(b"pw_stream_add_listener\0", PwStreamAddListenerFn),
            pw_stream_connect: sym!(b"pw_stream_connect\0", PwStreamConnectFn),
            pw_stream_dequeue_buffer: sym!(b"pw_stream_dequeue_buffer\0", PwStreamDequeueBufferFn),
            pw_stream_queue_buffer: sym!(b"pw_stream_queue_buffer\0", PwStreamQueueBufferFn),
            _lib: lib,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NegotiatedVideoFormat {
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
}

type LatestFrameSlot = Arc<(Mutex<(u64, Option<RawFrame>)>, Condvar)>;

struct StreamState {
    dequeue_fn: PwStreamDequeueBufferFn,
    queue_fn: PwStreamQueueBufferFn,
    stream: *mut c_void,
    format: Mutex<Option<NegotiatedVideoFormat>>,
    latest_frame: LatestFrameSlot,
    recycle_buf: Mutex<Vec<u8>>,
    closed: AtomicBool,
}

/// Receives video frames from a PipeWire ScreenCast node over a portal remote FD.
pub struct PipeWireVideoReceiver {
    api: PipeWireApi,
    thread_loop: *mut c_void,
    context: *mut c_void,
    core: *mut c_void,
    stream: *mut c_void,
    _hook: Box<SpaHook>,
    _events: Box<PwStreamEvents>,
    state_ptr: *mut StreamState,
    latest_frame: LatestFrameSlot,
    _owned_fd: OwnedFd,
}

unsafe impl Send for PipeWireVideoReceiver {}

impl PipeWireVideoReceiver {
    pub fn start(fd: OwnedFd, node_id: u32) -> Result<Self, CaptureError> {
        // SAFETY: All pointers and callbacks live for the lifetime of `PipeWireVideoReceiver` and
        // are torn down under `pw_thread_loop_stop` in `Drop`.
        unsafe {
            let api = PipeWireApi::load()?;
            (api.pw_init)(null_mut(), null_mut());

            let loop_name = CString::new("link-anything-pw").expect("static cstr");
            let thread_loop = (api.pw_thread_loop_new)(loop_name.as_ptr(), null());
            if thread_loop.is_null() {
                return Err(CaptureError::Unavailable(
                    "pw_thread_loop_new failed".into(),
                ));
            }

            let pw_loop = (api.pw_thread_loop_get_loop)(thread_loop);
            let context = (api.pw_context_new)(pw_loop, null_mut(), 0);
            if context.is_null() {
                (api.pw_thread_loop_destroy)(thread_loop);
                return Err(CaptureError::Unavailable("pw_context_new failed".into()));
            }

            // Duplicate FD for PipeWire so `pw_context_connect_fd` can own the duped descriptor.
            let dup_fd = libc::dup(fd.as_raw_fd());
            if dup_fd < 0 {
                (api.pw_context_destroy)(context);
                (api.pw_thread_loop_destroy)(thread_loop);
                return Err(CaptureError::Io(std::io::Error::last_os_error()));
            }

            let core = (api.pw_context_connect_fd)(context, dup_fd, null_mut(), 0);
            if core.is_null() {
                libc::close(dup_fd);
                (api.pw_context_destroy)(context);
                (api.pw_thread_loop_destroy)(thread_loop);
                return Err(CaptureError::Unavailable(
                    "pw_context_connect_fd failed".into(),
                ));
            }

            let props = (api.pw_properties_new)(null());
            if !props.is_null() {
                let pairs = [
                    ("media.type", "Video"),
                    ("media.category", "Capture"),
                    ("media.role", "Screen"),
                ];
                for (k, v) in pairs {
                    let kc = CString::new(k).expect("cstr");
                    let vc = CString::new(v).expect("cstr");
                    (api.pw_properties_set)(props, kc.as_ptr(), vc.as_ptr());
                }
            }

            let stream_name = CString::new("link-anything-screencast").expect("cstr");
            let stream = (api.pw_stream_new)(core, stream_name.as_ptr(), props);
            if stream.is_null() {
                (api.pw_core_disconnect)(core);
                (api.pw_context_destroy)(context);
                (api.pw_thread_loop_destroy)(thread_loop);
                return Err(CaptureError::Unavailable("pw_stream_new failed".into()));
            }

            let latest_frame = Arc::new((Mutex::new((0u64, None)), Condvar::new()));
            let state = Box::new(StreamState {
                dequeue_fn: api.pw_stream_dequeue_buffer,
                queue_fn: api.pw_stream_queue_buffer,
                stream,
                format: Mutex::new(None),
                latest_frame: Arc::clone(&latest_frame),
                recycle_buf: Mutex::new(Vec::new()),
                closed: AtomicBool::new(false),
            });
            let state_ptr = Box::into_raw(state);

            let mut hook = Box::new(SpaHook::default());
            let events = Box::new(PwStreamEvents {
                version: PW_VERSION_STREAM_EVENTS,
                _pad: 0,
                destroy: None,
                state_changed: Some(on_state_changed),
                control_info: None,
                io_changed: None,
                param_changed: Some(on_param_changed),
                add_buffer: None,
                remove_buffer: None,
                process: Some(on_process),
                drained: None,
                command: None,
                trigger_done: None,
            });

            (api.pw_stream_add_listener)(stream, &mut *hook, &*events, state_ptr.cast());

            let pod = build_enum_format_pod();
            let mut param_ptr = pod.as_ptr().cast::<SpaPodHeader>();
            let rc = (api.pw_stream_connect)(
                stream,
                PW_DIRECTION_INPUT,
                node_id,
                PW_STREAM_FLAG_AUTOCONNECT | PW_STREAM_FLAG_MAP_BUFFERS,
                &mut param_ptr,
                1,
            );
            if rc < 0 {
                (api.pw_stream_destroy)(stream);
                (api.pw_core_disconnect)(core);
                (api.pw_context_destroy)(context);
                (api.pw_thread_loop_destroy)(thread_loop);
                drop(Box::from_raw(state_ptr));
                return Err(CaptureError::Unavailable(format!(
                    "pw_stream_connect failed: {rc}"
                )));
            }

            if (api.pw_thread_loop_start)(thread_loop) < 0 {
                (api.pw_stream_destroy)(stream);
                (api.pw_core_disconnect)(core);
                (api.pw_context_destroy)(context);
                (api.pw_thread_loop_destroy)(thread_loop);
                drop(Box::from_raw(state_ptr));
                return Err(CaptureError::Unavailable(
                    "pw_thread_loop_start failed".into(),
                ));
            }

            Ok(Self {
                api,
                thread_loop,
                context,
                core,
                stream,
                _hook: hook,
                _events: events,
                state_ptr,
                latest_frame,
                _owned_fd: fd,
            })
        }
    }

    /// Waits briefly for a fresh frame or returns the latest captured frame.
    pub fn next_frame(&self, timeout: Duration) -> Result<RawFrame, CaptureError> {
        let (lock, cvar) = &*self.latest_frame;
        let guard = lock
            .lock()
            .map_err(|_| CaptureError::Other("pipewire frame lock poisoned".into()))?;
        if let Some(frame) = guard.1.as_ref() {
            return Ok(frame.clone());
        }
        let (guard, _) = cvar
            .wait_timeout(guard, timeout)
            .map_err(|_| CaptureError::Other("pipewire frame condvar poisoned".into()))?;
        guard
            .1
            .as_ref()
            .cloned()
            .ok_or_else(|| CaptureError::Unavailable("timed out waiting for PipeWire frame".into()))
    }

    /// Copies the latest frame into `out` (reusing `out.data`) only if a newer `frame_seq` arrived.
    pub fn capture_into(
        &self,
        last_seen_seq: &mut u64,
        out: &mut RawFrame,
        initial_timeout: Duration,
    ) -> Result<CaptureStatus, CaptureError> {
        let (lock, cvar) = &*self.latest_frame;
        let mut guard = lock
            .lock()
            .map_err(|_| CaptureError::Other("pipewire frame lock poisoned".into()))?;

        if guard.1.is_none() {
            let (waited, _) = cvar
                .wait_timeout(guard, initial_timeout)
                .map_err(|_| CaptureError::Other("pipewire frame condvar poisoned".into()))?;
            guard = waited;
        }

        let Some(frame) = guard.1.as_ref() else {
            return Err(CaptureError::Unavailable(
                "timed out waiting for PipeWire frame".into(),
            ));
        };
        let seq = guard.0;

        let same_frame = *last_seen_seq != 0
            && seq == *last_seen_seq
            && !out.data.is_empty()
            && out.width == frame.width
            && out.height == frame.height
            && out.stride == frame.stride
            && out.format == frame.format;

        if same_frame {
            return Ok(CaptureStatus::Unchanged);
        }

        out.data.resize(frame.data.len(), 0);
        out.data.copy_from_slice(&frame.data);
        out.width = frame.width;
        out.height = frame.height;
        out.stride = frame.stride;
        out.format = frame.format;
        out.timestamp_ms = frame.timestamp_ms;
        *last_seen_seq = seq;

        Ok(CaptureStatus::Captured {
            dirty_rects: vec![DirtyRect {
                x: 0,
                y: 0,
                width: out.width,
                height: out.height,
            }],
            frame_seq: seq,
        })
    }
}

impl Drop for PipeWireVideoReceiver {
    fn drop(&mut self) {
        unsafe {
            if !self.state_ptr.is_null() {
                (*self.state_ptr).closed.store(true, Ordering::SeqCst);
            }
            (self.api.pw_thread_loop_stop)(self.thread_loop);
            (self.api.pw_thread_loop_lock)(self.thread_loop);
            if !self.stream.is_null() {
                (self.api.pw_stream_destroy)(self.stream);
            }
            (self.api.pw_thread_loop_unlock)(self.thread_loop);
            if !self.core.is_null() {
                (self.api.pw_core_disconnect)(self.core);
            }
            if !self.context.is_null() {
                (self.api.pw_context_destroy)(self.context);
            }
            (self.api.pw_thread_loop_destroy)(self.thread_loop);
            if !self.state_ptr.is_null() {
                drop(Box::from_raw(self.state_ptr));
            }
        }
    }
}

unsafe extern "C" fn on_state_changed(
    _data: *mut c_void,
    old_state: c_int,
    new_state: c_int,
    error: *const c_char,
) {
    let err_str = if error.is_null() {
        ""
    } else {
        CStr::from_ptr(error).to_str().unwrap_or("")
    };
    tracing::debug!(
        old_state,
        new_state,
        err_str,
        "pipewire stream state changed"
    );
}

unsafe extern "C" fn on_param_changed(data: *mut c_void, id: u32, param: *const SpaPodHeader) {
    if data.is_null() || param.is_null() || id != SPA_PARAM_FORMAT {
        return;
    }
    let state = &*(data as *const StreamState);
    let pod_size = (*param).size as usize;
    let total_bytes = 8usize.saturating_add(pod_size);
    let slice = std::slice::from_raw_parts(param.cast::<u8>(), total_bytes);
    if let Some(parsed) = parse_video_format_pod(slice) {
        if let Ok(mut guard) = state.format.lock() {
            *guard = Some(parsed);
        }
    }
}

unsafe extern "C" fn on_process(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let state = &*(data as *const StreamState);
    if state.closed.load(Ordering::Relaxed) {
        return;
    }
    let buf = (state.dequeue_fn)(state.stream);
    if buf.is_null() {
        return;
    }

    let fmt = state.format.lock().ok().and_then(|g| *g);
    if let Some(fmt) = fmt {
        let spa_buf = (*buf).buffer;
        if !spa_buf.is_null() && (*spa_buf).n_datas >= 1 && !(*spa_buf).datas.is_null() {
            let spa_data = &*(*spa_buf).datas;
            let mut scratch = state
                .recycle_buf
                .lock()
                .map(|mut g| std::mem::take(&mut *g))
                .unwrap_or_default();
            if let Some(frame) = extract_frame_from_spa_data(spa_data, fmt, &mut scratch) {
                let (lock, cvar) = &*state.latest_frame;
                let mut recycled = Vec::new();
                if let Ok(mut guard) = lock.lock() {
                    if let Some(old) = guard.1.take() {
                        recycled = old.data;
                    }
                    guard.0 = guard.0.wrapping_add(1).max(1);
                    guard.1 = Some(frame);
                    cvar.notify_all();
                }
                if !recycled.is_empty() {
                    if let Ok(mut g) = state.recycle_buf.lock() {
                        *g = recycled;
                    }
                }
            } else if !scratch.is_empty() {
                if let Ok(mut g) = state.recycle_buf.lock() {
                    *g = scratch;
                }
            }
        }
    }

    (state.queue_fn)(state.stream, buf);
}

unsafe fn extract_frame_from_spa_data(
    spa_data: &SpaData,
    fmt: NegotiatedVideoFormat,
    scratch: &mut Vec<u8>,
) -> Option<RawFrame> {
    let chunk = if spa_data.chunk.is_null() {
        None
    } else {
        Some(&*spa_data.chunk)
    };
    let offset = chunk.map(|c| c.offset as usize).unwrap_or(0);
    let stride = chunk
        .and_then(|c| (c.stride > 0).then_some(c.stride as u32))
        .unwrap_or(fmt.width * 4);
    let expected_len = (stride * fmt.height) as usize;

    let timestamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);

    if !spa_data.data.is_null() && spa_data.maxsize as usize >= offset + expected_len {
        let ptr = spa_data.data.cast::<u8>().add(offset);
        let slice = std::slice::from_raw_parts(ptr, expected_len);
        scratch.resize(expected_len, 0);
        scratch.copy_from_slice(slice);
        return Some(RawFrame {
            width: fmt.width,
            height: fmt.height,
            stride,
            format: fmt.format,
            data: std::mem::take(scratch),
            timestamp_ms,
        });
    }

    if (spa_data.kind == SPA_DATA_MEM_FD || spa_data.kind == SPA_DATA_DMA_BUF)
        && spa_data.fd >= 0
        && spa_data.maxsize > 0
    {
        let map_len = spa_data.maxsize as usize;
        let mapped = libc::mmap(
            null_mut(),
            map_len,
            libc::PROT_READ,
            libc::MAP_SHARED,
            spa_data.fd as c_int,
            spa_data.mapoffset as libc::off_t,
        );
        if mapped != libc::MAP_FAILED {
            let out = if map_len >= offset + expected_len {
                let slice =
                    std::slice::from_raw_parts(mapped.cast::<u8>().add(offset), expected_len);
                scratch.resize(expected_len, 0);
                scratch.copy_from_slice(slice);
                Some(RawFrame {
                    width: fmt.width,
                    height: fmt.height,
                    stride,
                    format: fmt.format,
                    data: std::mem::take(scratch),
                    timestamp_ms,
                })
            } else {
                None
            };
            libc::munmap(mapped, map_len);
            return out;
        }
    } else if spa_data.kind == SPA_DATA_MEM_PTR && !spa_data.data.is_null() {
        let len = (fmt.width * fmt.height * 4) as usize;
        let slice = std::slice::from_raw_parts(spa_data.data.cast::<u8>(), len);
        scratch.resize(len, 0);
        scratch.copy_from_slice(slice);
        return Some(RawFrame {
            width: fmt.width,
            height: fmt.height,
            stride: fmt.width * 4,
            format: fmt.format,
            data: std::mem::take(scratch),
            timestamp_ms,
        });
    }

    None
}

/// Builds a valid 8-byte-aligned `SPA_PARAM_EnumFormat` pod accepting BGRx/BGRA/RGBx/RGBA.
pub(crate) fn build_enum_format_pod() -> Vec<u8> {
    let mut pod = PodBuilder::new();
    pod.begin_object(SPA_TYPE_OBJECT_FORMAT, SPA_PARAM_ENUM_FORMAT, |obj| {
        obj.prop_id(SPA_FORMAT_MEDIA_TYPE, SPA_MEDIA_TYPE_VIDEO);
        obj.prop_id(SPA_FORMAT_MEDIA_SUBTYPE, SPA_MEDIA_SUBTYPE_RAW);
        obj.prop_choice_enum_ids(
            SPA_FORMAT_VIDEO_FORMAT,
            &[
                SPA_VIDEO_FORMAT_BGRX,
                SPA_VIDEO_FORMAT_BGRA,
                SPA_VIDEO_FORMAT_RGBX,
                SPA_VIDEO_FORMAT_RGBA,
            ],
        );
        obj.prop_choice_range_rect(SPA_FORMAT_VIDEO_SIZE, (1280, 720), (1, 1), (8192, 8192));
        obj.prop_choice_range_fraction(SPA_FORMAT_VIDEO_FRAMERATE, (30, 1), (0, 1), (120, 1));
    });
    pod.into_bytes()
}

/// Parses a `SPA_PARAM_Format` object pod emitted by PipeWire `param_changed`.
pub(crate) fn parse_video_format_pod(bytes: &[u8]) -> Option<NegotiatedVideoFormat> {
    if bytes.len() < 16 {
        return None;
    }
    let size = u32::from_ne_bytes(bytes[0..4].try_into().ok()?) as usize;
    let kind = u32::from_ne_bytes(bytes[4..8].try_into().ok()?);
    if kind != SPA_TYPE_OBJECT || bytes.len() < 8 + size {
        return None;
    }
    let obj_type = u32::from_ne_bytes(bytes[8..12].try_into().ok()?);
    if obj_type != SPA_TYPE_OBJECT_FORMAT {
        return None;
    }

    let mut width = 0u32;
    let mut height = 0u32;
    let mut format = None;
    let mut off = 16usize;
    let end = 8 + size;

    while off + 16 <= end {
        let key = u32::from_ne_bytes(bytes[off..off + 4].try_into().ok()?);
        let _flags = u32::from_ne_bytes(bytes[off + 4..off + 8].try_into().ok()?);
        let val_size = u32::from_ne_bytes(bytes[off + 8..off + 12].try_into().ok()?) as usize;
        let val_type = u32::from_ne_bytes(bytes[off + 12..off + 16].try_into().ok()?);
        let val_start = off + 16;
        if val_start + val_size > end {
            break;
        }

        if key == SPA_FORMAT_VIDEO_FORMAT && val_type == SPA_TYPE_ID && val_size >= 4 {
            let vid = u32::from_ne_bytes(bytes[val_start..val_start + 4].try_into().ok()?);
            format = match vid {
                SPA_VIDEO_FORMAT_BGRX | SPA_VIDEO_FORMAT_BGRA => Some(PixelFormat::Bgra),
                SPA_VIDEO_FORMAT_RGBX | SPA_VIDEO_FORMAT_RGBA => Some(PixelFormat::Rgba),
                _ => None,
            };
        } else if key == SPA_FORMAT_VIDEO_SIZE && val_type == SPA_TYPE_RECTANGLE && val_size >= 8 {
            width = u32::from_ne_bytes(bytes[val_start..val_start + 4].try_into().ok()?);
            height = u32::from_ne_bytes(bytes[val_start + 4..val_start + 8].try_into().ok()?);
        }

        let total_prop = 16 + val_size;
        off += (total_prop + 7) & !7;
    }

    if width > 0 && height > 0 {
        format.map(|format| NegotiatedVideoFormat {
            width,
            height,
            format,
        })
    } else {
        None
    }
}

struct PodBuilder {
    buf: Vec<u8>,
}

impl PodBuilder {
    fn new() -> Self {
        Self {
            buf: Vec::with_capacity(256),
        }
    }

    fn into_bytes(self) -> Vec<u8> {
        self.buf
    }

    fn push_u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_ne_bytes());
    }

    fn pad8(&mut self) {
        while (self.buf.len() & 7) != 0 {
            self.buf.push(0);
        }
    }

    fn begin_object<F: FnOnce(&mut Self)>(&mut self, obj_type: u32, obj_id: u32, f: F) {
        let header_pos = self.buf.len();
        self.push_u32(0); // size placeholder
        self.push_u32(SPA_TYPE_OBJECT);
        self.push_u32(obj_type);
        self.push_u32(obj_id);
        f(self);
        let body_size = (self.buf.len() - header_pos - 8) as u32;
        self.buf[header_pos..header_pos + 4].copy_from_slice(&body_size.to_ne_bytes());
        self.pad8();
    }

    fn prop_id(&mut self, key: u32, id_val: u32) {
        self.push_u32(key);
        self.push_u32(0); // flags
        self.push_u32(4); // size of id
        self.push_u32(SPA_TYPE_ID);
        self.push_u32(id_val);
        self.pad8();
    }

    fn prop_choice_enum_ids(&mut self, key: u32, ids: &[u32]) {
        self.push_u32(key);
        self.push_u32(0);
        let choice_pos = self.buf.len();
        self.push_u32(0); // choice pod size placeholder
        self.push_u32(SPA_TYPE_CHOICE);
        self.push_u32(SPA_CHOICE_ENUM);
        self.push_u32(0); // flags
        self.push_u32(4); // child size
        self.push_u32(SPA_TYPE_ID);
        if let Some(&first) = ids.first() {
            self.push_u32(first); // default
            for &id in ids {
                self.push_u32(id);
            }
        }
        let choice_size = (self.buf.len() - choice_pos - 8) as u32;
        self.buf[choice_pos..choice_pos + 4].copy_from_slice(&choice_size.to_ne_bytes());
        self.pad8();
    }

    fn prop_choice_range_rect(
        &mut self,
        key: u32,
        def: (u32, u32),
        min: (u32, u32),
        max: (u32, u32),
    ) {
        self.push_u32(key);
        self.push_u32(0);
        let choice_pos = self.buf.len();
        self.push_u32(0);
        self.push_u32(SPA_TYPE_CHOICE);
        self.push_u32(SPA_CHOICE_RANGE);
        self.push_u32(0);
        self.push_u32(8); // sizeof(spa_rectangle)
        self.push_u32(SPA_TYPE_RECTANGLE);
        for (w, h) in [def, min, max] {
            self.push_u32(w);
            self.push_u32(h);
        }
        let choice_size = (self.buf.len() - choice_pos - 8) as u32;
        self.buf[choice_pos..choice_pos + 4].copy_from_slice(&choice_size.to_ne_bytes());
        self.pad8();
    }

    fn prop_choice_range_fraction(
        &mut self,
        key: u32,
        def: (u32, u32),
        min: (u32, u32),
        max: (u32, u32),
    ) {
        self.push_u32(key);
        self.push_u32(0);
        let choice_pos = self.buf.len();
        self.push_u32(0);
        self.push_u32(SPA_TYPE_CHOICE);
        self.push_u32(SPA_CHOICE_RANGE);
        self.push_u32(0);
        self.push_u32(8); // sizeof(spa_fraction)
        self.push_u32(SPA_TYPE_FRACTION);
        for (n, d) in [def, min, max] {
            self.push_u32(n);
            self.push_u32(d);
        }
        let choice_size = (self.buf.len() - choice_pos - 8) as u32;
        self.buf[choice_pos..choice_pos + 4].copy_from_slice(&choice_size.to_ne_bytes());
        self.pad8();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{align_of, size_of};

    #[test]
    fn spa_hook_and_data_abi_layout() {
        assert_eq!(size_of::<SpaHook>(), 48);
        assert_eq!(align_of::<SpaHook>(), 8);
        assert_eq!(size_of::<SpaData>(), 40);
        assert_eq!(size_of::<SpaBuffer>(), 24);
    }

    #[test]
    fn enum_format_pod_is_aligned_and_valid() {
        let pod = build_enum_format_pod();
        assert_eq!(pod.len() % 8, 0);
        let size = u32::from_ne_bytes(pod[0..4].try_into().unwrap()) as usize;
        let kind = u32::from_ne_bytes(pod[4..8].try_into().unwrap());
        assert_eq!(kind, SPA_TYPE_OBJECT);
        assert_eq!(size + 8, pod.len());
    }

    #[test]
    fn parses_negotiated_format_pod() {
        let mut p = PodBuilder::new();
        p.begin_object(SPA_TYPE_OBJECT_FORMAT, SPA_PARAM_FORMAT, |obj| {
            obj.prop_id(SPA_FORMAT_MEDIA_TYPE, SPA_MEDIA_TYPE_VIDEO);
            obj.prop_id(SPA_FORMAT_MEDIA_SUBTYPE, SPA_MEDIA_SUBTYPE_RAW);
            obj.prop_id(SPA_FORMAT_VIDEO_FORMAT, SPA_VIDEO_FORMAT_BGRX);
            obj.push_u32(SPA_FORMAT_VIDEO_SIZE);
            obj.push_u32(0);
            obj.push_u32(8);
            obj.push_u32(SPA_TYPE_RECTANGLE);
            obj.push_u32(1920);
            obj.push_u32(1080);
            obj.pad8();
        });
        let parsed = parse_video_format_pod(&p.into_bytes()).expect("parse format pod");
        assert_eq!(
            parsed,
            NegotiatedVideoFormat {
                width: 1920,
                height: 1080,
                format: PixelFormat::Bgra
            }
        );
    }
}
