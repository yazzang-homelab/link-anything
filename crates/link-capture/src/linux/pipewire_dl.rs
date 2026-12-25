//! Dynamic `libpipewire-0.3.so.0` loader and SPA 0.2 format negotiation for
//! receiving Wayland ScreenCast video frames without requiring C `-dev` headers.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::os::fd::{AsRawFd, OwnedFd};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use libloading::{Library, Symbol};

use crate::{
    merge_dirty_rects, CaptureArcStatus, CaptureError, CaptureStatus, DirtyRect, PixelFormat,
    RawFrame,
};

// PipeWire / SPA ABI 0.2 / 0.3 constants (verified against libpipewire-0.3.so.0).
const PW_DIRECTION_INPUT: u32 = 0;
const PW_STREAM_FLAG_AUTOCONNECT: u32 = 1 << 0;
const PW_STREAM_FLAG_MAP_BUFFERS: u32 = 1 << 2;
const PW_STREAM_FLAG_DONT_RECONNECT: u32 = 1 << 7;
const PW_VERSION_STREAM_EVENTS: u32 = 2;
const PW_STREAM_STATE_ERROR: c_int = -1;
const PW_STREAM_STATE_UNCONNECTED: c_int = 0;
const PW_TYPE_INTERFACE_CORE: &CStr = c"PipeWire:Interface:Core";
const PW_VERSION_REGISTRY: u32 = 3;
const PW_VERSION_REGISTRY_EVENTS: u32 = 0;

const SPA_TYPE_ID: u32 = 3;
const SPA_TYPE_INT: u32 = 4;
const SPA_TYPE_RECTANGLE: u32 = 10;
const SPA_TYPE_FRACTION: u32 = 11;
const SPA_TYPE_OBJECT: u32 = 15;
const SPA_TYPE_CHOICE: u32 = 19;

#[cfg(test)]
const SPA_CHOICE_NONE: u32 = 0;
const SPA_CHOICE_RANGE: u32 = 1;
const SPA_CHOICE_ENUM: u32 = 3;
const SPA_CHOICE_FLAGS: u32 = 4;

const SPA_PARAM_ENUM_FORMAT: u32 = 3;
const SPA_PARAM_FORMAT: u32 = 4;
const SPA_PARAM_BUFFERS: u32 = 5;
const SPA_PARAM_META: u32 = 6;

const SPA_TYPE_OBJECT_FORMAT: u32 = 0x0004_0003;
const SPA_TYPE_OBJECT_PARAM_BUFFERS: u32 = 0x0004_0004;
const SPA_TYPE_OBJECT_PARAM_META: u32 = 0x0004_0005;

const SPA_PARAM_META_TYPE: u32 = 1;
const SPA_PARAM_META_SIZE: u32 = 2;

const SPA_PARAM_BUFFERS_BUFFERS: u32 = 1;
const SPA_PARAM_BUFFERS_BLOCKS: u32 = 2;
const SPA_PARAM_BUFFERS_SIZE: u32 = 3;
const SPA_PARAM_BUFFERS_STRIDE: u32 = 4;
const SPA_PARAM_BUFFERS_ALIGN: u32 = 5;
const SPA_PARAM_BUFFERS_DATA_TYPE: u32 = 6;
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
const SPA_CHUNK_FLAG_CORRUPTED: i32 = 1 << 0;

// `enum spa_meta_type` (spa/buffer/meta.h): Invalid=0, Header=1, VideoCrop=2, VideoDamage=3.
const SPA_META_VIDEO_DAMAGE: u32 = 3;
/// Maximum damage regions requested per buffer via `SPA_PARAM_Meta`.
const MAX_DAMAGE_REGIONS: usize = 16;
/// Every Nth published frame is promoted to full damage so a compositor that under-reports
/// damage can leave stale pixels on viewers for at most ~1s at 60fps.
const FULL_DAMAGE_REFRESH_INTERVAL: u64 = 60;
const MAX_RECYCLE_POOL: usize = 4;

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
#[derive(Copy, Clone, Debug)]
struct SpaChunk {
    offset: u32,
    size: u32,
    stride: i32,
    flags: i32,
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
#[derive(Copy, Clone, Debug)]
struct SpaPoint {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug)]
struct SpaRectangle {
    width: u32,
    height: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug)]
struct SpaMetaRegion {
    position: SpaPoint,
    size: SpaRectangle,
}

#[repr(C)]
struct SpaMeta {
    kind: u32,
    size: u32,
    data: *mut c_void,
}

#[repr(C)]
struct SpaBuffer {
    n_metas: u32,
    n_datas: u32,
    metas: *mut SpaMeta,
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

/// `struct spa_interface`, the first member of every PipeWire proxy.
#[repr(C)]
struct SpaInterface {
    kind: *const c_char,
    version: u32,
    _pad: u32,
    funcs: *const c_void,
    data: *mut c_void,
}

/// `struct pw_core_methods` up to the one method used here.
#[repr(C)]
struct PwCoreMethods {
    version: u32,
    _pad: u32,
    _add_listener: *const c_void,
    _hello: *const c_void,
    _sync: *const c_void,
    _pong: *const c_void,
    _error: *const c_void,
    get_registry: Option<unsafe extern "C" fn(*mut c_void, u32, usize) -> *mut c_void>,
}

#[repr(C)]
struct PwRegistryEvents {
    version: u32,
    _pad: u32,
    global: *const c_void,
    global_remove: Option<unsafe extern "C" fn(*mut c_void, u32)>,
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
type PwProxyAddObjectListenerFn =
    unsafe extern "C" fn(*mut c_void, *mut SpaHook, *const c_void, *mut c_void);
type PwProxyDestroyFn = unsafe extern "C" fn(*mut c_void);

type PwPropertiesNewFn = unsafe extern "C" fn(*const c_char, ...) -> *mut c_void;
type PwPropertiesSetFn = unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char) -> c_int;

type PwStreamNewFn = unsafe extern "C" fn(*mut c_void, *const c_char, *mut c_void) -> *mut c_void;
type PwStreamDestroyFn = unsafe extern "C" fn(*mut c_void);
type PwStreamAddListenerFn =
    unsafe extern "C" fn(*mut c_void, *mut SpaHook, *const PwStreamEvents, *mut c_void);
type PwStreamConnectFn =
    unsafe extern "C" fn(*mut c_void, u32, u32, u32, *mut *const SpaPodHeader, u32) -> c_int;
type PwStreamUpdateParamsFn =
    unsafe extern "C" fn(*mut c_void, *mut *const SpaPodHeader, u32) -> c_int;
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
    pw_proxy_add_object_listener: PwProxyAddObjectListenerFn,
    pw_proxy_destroy: PwProxyDestroyFn,
    pw_properties_new: PwPropertiesNewFn,
    pw_properties_set: PwPropertiesSetFn,
    pw_stream_new: PwStreamNewFn,
    pw_stream_destroy: PwStreamDestroyFn,
    pw_stream_add_listener: PwStreamAddListenerFn,
    pw_stream_connect: PwStreamConnectFn,
    pw_stream_update_params: PwStreamUpdateParamsFn,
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
            pw_proxy_add_object_listener: sym!(
                b"pw_proxy_add_object_listener\0",
                PwProxyAddObjectListenerFn
            ),
            pw_proxy_destroy: sym!(b"pw_proxy_destroy\0", PwProxyDestroyFn),
            pw_properties_new: sym!(b"pw_properties_new\0", PwPropertiesNewFn),
            pw_properties_set: sym!(b"pw_properties_set\0", PwPropertiesSetFn),
            pw_stream_new: sym!(b"pw_stream_new\0", PwStreamNewFn),
            pw_stream_destroy: sym!(b"pw_stream_destroy\0", PwStreamDestroyFn),
            pw_stream_add_listener: sym!(b"pw_stream_add_listener\0", PwStreamAddListenerFn),
            pw_stream_connect: sym!(b"pw_stream_connect\0", PwStreamConnectFn),
            pw_stream_update_params: sym!(b"pw_stream_update_params\0", PwStreamUpdateParamsFn),
            pw_stream_dequeue_buffer: sym!(b"pw_stream_dequeue_buffer\0", PwStreamDequeueBufferFn),
            pw_stream_queue_buffer: sym!(b"pw_stream_queue_buffer\0", PwStreamQueueBufferFn),
            _lib: lib,
        })
    }
}

/// Checks that the PipeWire client library can be loaded.
pub(crate) fn check_library() -> Result<(), CaptureError> {
    // SAFETY: loading `libpipewire` only runs its library constructors.
    unsafe { PipeWireApi::load() }.map(drop)
}

/// `pw_core_get_registry()`, which the C headers define inline.
unsafe fn core_registry(core: *mut c_void) -> *mut c_void {
    let interface = &*core.cast::<SpaInterface>();
    if interface.kind.is_null()
        || CStr::from_ptr(interface.kind) != PW_TYPE_INTERFACE_CORE
        || interface.funcs.is_null()
    {
        return null_mut();
    }
    match (*interface.funcs.cast::<PwCoreMethods>()).get_registry {
        Some(get_registry) => get_registry(interface.data, PW_VERSION_REGISTRY, 0),
        None => null_mut(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NegotiatedVideoFormat {
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
}

#[derive(Debug, Clone)]
enum DamageAccum {
    Full,
    Rects(Vec<DirtyRect>),
}

struct LatestFrameState {
    seq: u64,
    frame: Option<Arc<RawFrame>>,
    damage: DamageAccum,
    last_dims: Option<(u32, u32, PixelFormat)>,
    /// Set once when no more frames will come.
    ended: Option<String>,
}

impl LatestFrameState {
    fn new() -> Self {
        Self {
            seq: 0,
            frame: None,
            damage: DamageAccum::Full,
            last_dims: None,
            ended: None,
        }
    }

    fn drain_dirty_rects(&mut self, w: u32, h: u32) -> Vec<DirtyRect> {
        let taken = std::mem::replace(&mut self.damage, DamageAccum::Rects(Vec::new()));
        match taken {
            DamageAccum::Full => vec![DirtyRect {
                x: 0,
                y: 0,
                width: w,
                height: h,
            }],
            DamageAccum::Rects(rects) => rects,
        }
    }
}

type LatestFrameSlot = Arc<(Mutex<LatestFrameState>, Condvar)>;

struct StreamState {
    dequeue_fn: PwStreamDequeueBufferFn,
    queue_fn: PwStreamQueueBufferFn,
    update_params_fn: PwStreamUpdateParamsFn,
    stream: *mut c_void,
    node_id: u32,
    format: Mutex<Option<NegotiatedVideoFormat>>,
    latest_frame: LatestFrameSlot,
    recycle_pool: Mutex<Vec<Vec<u8>>>,
    wakeup: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    closed: AtomicBool,
    logged_first_frame: AtomicBool,
}

impl StreamState {
    fn notify(&self) {
        let wakeup = self.wakeup.lock().ok().and_then(|g| g.clone());
        if let Some(wakeup) = wakeup {
            wakeup();
        }
    }

    /// Records that no more frames will come and wakes whoever waits for one.
    fn end(&self, reason: &str) {
        // Also set by our own teardown, which is not worth reporting.
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        tracing::warn!(node_id = self.node_id, "pipewire stream ended: {reason}");
        let (lock, cvar) = &*self.latest_frame;
        if let Ok(mut slot) = lock.lock() {
            slot.ended = Some(reason.to_string());
            cvar.notify_all();
        }
        self.notify();
    }
}

/// Receives video frames from a PipeWire ScreenCast node over a portal remote FD.
pub struct PipeWireVideoReceiver {
    api: PipeWireApi,
    thread_loop: *mut c_void,
    context: *mut c_void,
    core: *mut c_void,
    stream: *mut c_void,
    /// Null if the server's registry could not be watched.
    registry: *mut c_void,
    _hook: Box<SpaHook>,
    _events: Box<PwStreamEvents>,
    _registry_hook: Box<SpaHook>,
    _registry_events: Box<PwRegistryEvents>,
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
                    // Never show another video source, such as a webcam, instead of the screen.
                    ("node.dont-fallback", "true"),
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

            let latest_frame = Arc::new((Mutex::new(LatestFrameState::new()), Condvar::new()));
            let state = Box::new(StreamState {
                dequeue_fn: api.pw_stream_dequeue_buffer,
                queue_fn: api.pw_stream_queue_buffer,
                update_params_fn: api.pw_stream_update_params,
                stream,
                node_id,
                format: Mutex::new(None),
                latest_frame: Arc::clone(&latest_frame),
                recycle_pool: Mutex::new(Vec::with_capacity(MAX_RECYCLE_POOL)),
                wakeup: Mutex::new(None),
                closed: AtomicBool::new(false),
                logged_first_frame: AtomicBool::new(false),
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

            // The session manager does not tell every stream that its source is gone.
            let mut registry_hook = Box::new(SpaHook::default());
            let registry_events = Box::new(PwRegistryEvents {
                version: PW_VERSION_REGISTRY_EVENTS,
                _pad: 0,
                global: null(),
                global_remove: Some(on_global_remove),
            });
            let registry = core_registry(core);
            if registry.is_null() {
                tracing::debug!("pipewire registry unavailable");
            } else {
                (api.pw_proxy_add_object_listener)(
                    registry,
                    &mut *registry_hook,
                    (&raw const *registry_events).cast(),
                    state_ptr.cast(),
                );
            }

            let pod = build_enum_format_pod();
            let mut param_ptr = pod.as_ptr().cast::<SpaPodHeader>();
            let rc = (api.pw_stream_connect)(
                stream,
                PW_DIRECTION_INPUT,
                node_id,
                PW_STREAM_FLAG_AUTOCONNECT
                    | PW_STREAM_FLAG_MAP_BUFFERS
                    | PW_STREAM_FLAG_DONT_RECONNECT,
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
                registry,
                _hook: hook,
                _events: events,
                _registry_hook: registry_hook,
                _registry_events: registry_events,
                state_ptr,
                latest_frame,
                _owned_fd: fd,
            })
        }
    }

    /// Registers a wakeup callback invoked whenever a fresh PipeWire frame is published.
    pub fn set_wakeup(&self, cb: Arc<dyn Fn() + Send + Sync>) {
        if !self.state_ptr.is_null() {
            // SAFETY: `state_ptr` stays valid until `Drop` after `pw_thread_loop_stop`.
            let state = unsafe { &*self.state_ptr };
            if let Ok(mut g) = state.wakeup.lock() {
                *g = Some(cb);
            }
        }
    }

    /// Waits briefly for a fresh frame or returns the latest captured frame.
    pub fn next_frame(&self, timeout: Duration) -> Result<RawFrame, CaptureError> {
        wait_for_frame(&self.latest_frame, timeout).map(|(_, frame)| (*frame).clone())
    }

    /// Returns a shared `Arc<RawFrame>` + drained accumulated damage only if a newer `frame_seq` arrived.
    pub fn capture_arc(
        &self,
        last_seen_seq: &mut u64,
        initial_timeout: Duration,
    ) -> Result<CaptureArcStatus, CaptureError> {
        capture_arc_from_slot(&self.latest_frame, last_seen_seq, initial_timeout)
    }

    /// Copies the latest frame into `out` (reusing `out.data`) only if a newer `frame_seq` arrived.
    pub fn capture_into(
        &self,
        last_seen_seq: &mut u64,
        out: &mut RawFrame,
        initial_timeout: Duration,
    ) -> Result<CaptureStatus, CaptureError> {
        let (mut guard, frame) = wait_for_frame(&self.latest_frame, initial_timeout)?;
        let seq = guard.seq;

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

        let dirty_rects = guard.drain_dirty_rects(frame.width, frame.height);
        drop(guard);

        out.data.resize(frame.data.len(), 0);
        out.data.copy_from_slice(&frame.data);
        out.width = frame.width;
        out.height = frame.height;
        out.stride = frame.stride;
        out.format = frame.format;
        out.timestamp_ms = frame.timestamp_ms;
        *last_seen_seq = seq;

        Ok(CaptureStatus::Captured {
            dirty_rects,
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
            if !self.registry.is_null() {
                (self.api.pw_proxy_destroy)(self.registry);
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
    data: *mut c_void,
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
    if data.is_null() {
        return;
    }
    let state = &*(data as *const StreamState);
    match new_state {
        PW_STREAM_STATE_ERROR => state.end(&format!("PipeWire error: {err_str}")),
        PW_STREAM_STATE_UNCONNECTED => state.end("PipeWire disconnected the shared screen"),
        _ => {}
    }
}

unsafe extern "C" fn on_global_remove(data: *mut c_void, id: u32) {
    if data.is_null() {
        return;
    }
    let state = &*(data as *const StreamState);
    if id == state.node_id {
        state.end("the shared screen is gone");
    }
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
        // Advertise CPU-mappable SPA_PARAM_Buffers (MemFd / MemPtr) so PipeWire allocates and
        // exchanges video buffers on the link (required by pw_stream before `on_process` fires),
        // plus SPA_PARAM_Meta VideoDamage so the producer reports per-frame damage regions.
        let buf_pod = build_buffers_param_pod(parsed);
        let meta_pod = build_video_damage_meta_pod();
        let mut pod_ptrs = [
            buf_pod.as_ptr().cast::<SpaPodHeader>(),
            meta_pod.as_ptr().cast::<SpaPodHeader>(),
        ];
        let rc =
            (state.update_params_fn)(state.stream, pod_ptrs.as_mut_ptr(), pod_ptrs.len() as u32);
        tracing::info!(
            width = parsed.width,
            height = parsed.height,
            format = ?parsed.format,
            update_params_rc = rc,
            "pipewire screencast format negotiated and buffers requested"
        );
    } else {
        tracing::warn!(
            pod_size,
            "failed to parse negotiated pipewire video format pod"
        );
    }
}

/// Returns the newest frame, waiting up to `timeout` for the first one.
fn wait_for_frame(
    slot: &LatestFrameSlot,
    timeout: Duration,
) -> Result<(MutexGuard<'_, LatestFrameState>, Arc<RawFrame>), CaptureError> {
    let (lock, cvar) = &**slot;
    let guard = lock
        .lock()
        .map_err(|_| CaptureError::Other("pipewire frame lock poisoned".into()))?;
    let (guard, _) = cvar
        .wait_timeout_while(guard, timeout, |s| s.frame.is_none() && s.ended.is_none())
        .map_err(|_| CaptureError::Other("pipewire frame condvar poisoned".into()))?;
    if let Some(reason) = &guard.ended {
        return Err(CaptureError::Lost(reason.clone()));
    }
    match guard.frame.as_ref().map(Arc::clone) {
        Some(frame) => Ok((guard, frame)),
        None => Err(CaptureError::Unavailable(
            "timed out waiting for PipeWire frame".into(),
        )),
    }
}

fn capture_arc_from_slot(
    slot: &LatestFrameSlot,
    last_seen_seq: &mut u64,
    initial_timeout: Duration,
) -> Result<CaptureArcStatus, CaptureError> {
    let (mut guard, frame) = wait_for_frame(slot, initial_timeout)?;
    let seq = guard.seq;

    if *last_seen_seq != 0 && seq == *last_seen_seq {
        return Ok(CaptureArcStatus::Unchanged);
    }

    let dirty_rects = guard.drain_dirty_rects(frame.width, frame.height);
    *last_seen_seq = seq;

    Ok(CaptureArcStatus::Captured {
        frame,
        dirty_rects,
        frame_seq: seq,
    })
}

fn publish_frame_to_slot(
    slot: &LatestFrameSlot,
    recycle_pool: &Mutex<Vec<Vec<u8>>>,
    frame: RawFrame,
    incoming_damage: Option<Vec<DirtyRect>>,
) {
    let w = frame.width;
    let h = frame.height;
    let fmt = frame.format;
    let arc_frame = Arc::new(frame);

    let mut old_arc: Option<Arc<RawFrame>> = None;
    let (lock, cvar) = &**slot;
    if let Ok(mut guard) = lock.lock() {
        let dims_changed = guard.last_dims != Some((w, h, fmt));
        if dims_changed {
            guard.damage = DamageAccum::Full;
            guard.last_dims = Some((w, h, fmt));
        } else {
            match (&mut guard.damage, incoming_damage) {
                (DamageAccum::Full, _) => {}
                (state @ DamageAccum::Rects(_), None) => {
                    *state = DamageAccum::Full;
                }
                (DamageAccum::Rects(base), Some(rects)) => {
                    merge_dirty_rects(base, &rects, w, h);
                }
            }
        }
        old_arc = guard.frame.replace(arc_frame);
        guard.seq = guard.seq.wrapping_add(1).max(1);
        if guard.seq % FULL_DAMAGE_REFRESH_INTERVAL == 0 {
            guard.damage = DamageAccum::Full;
        }
        cvar.notify_all();
    }

    if let Some(old) = old_arc {
        if let Ok(old_frame) = Arc::try_unwrap(old) {
            if !old_frame.data.is_empty() {
                if let Ok(mut pool) = recycle_pool.lock() {
                    if pool.len() < MAX_RECYCLE_POOL {
                        pool.push(old_frame.data);
                    }
                }
            }
        }
    }
}

unsafe fn parse_spa_video_damage(
    n_metas: u32,
    metas: *mut SpaMeta,
    frame_w: u32,
    frame_h: u32,
) -> Option<Vec<DirtyRect>> {
    if n_metas == 0 || metas.is_null() {
        return None;
    }
    let region_size = std::mem::size_of::<SpaMetaRegion>();
    for i in 0..(n_metas as usize) {
        let meta = &*metas.add(i);
        if meta.kind != SPA_META_VIDEO_DAMAGE {
            continue;
        }
        if meta.data.is_null() || (meta.size as usize) < region_size {
            return None;
        }
        let count = (meta.size as usize) / region_size;
        let regions = meta.data.cast::<SpaMetaRegion>();
        let mut rects = Vec::new();
        for r_idx in 0..count {
            let reg = &*regions.add(r_idx);
            // spa/buffer/meta.h: an invalid (zero-sized) entry marks the end of the array.
            if reg.size.width == 0 || reg.size.height == 0 {
                break;
            }
            let x0_i64 = (reg.position.x as i64).max(0);
            let y0_i64 = (reg.position.y as i64).max(0);
            let x1_i64 = (reg.position.x as i64).saturating_add(reg.size.width as i64);
            let y1_i64 = (reg.position.y as i64).saturating_add(reg.size.height as i64);
            if x1_i64 <= 0 || y1_i64 <= 0 {
                continue;
            }
            let x0 = (x0_i64 as u64).min(frame_w as u64) as u32;
            let y0 = (y0_i64 as u64).min(frame_h as u64) as u32;
            let x1 = (x1_i64 as u64).min(frame_w as u64) as u32;
            let y1 = (y1_i64 as u64).min(frame_h as u64) as u32;
            if x1 > x0 && y1 > y0 {
                rects.push(DirtyRect {
                    x: x0,
                    y: y0,
                    width: x1 - x0,
                    height: y1 - y0,
                });
            }
        }
        // A new buffer with no valid region carries no usable damage: treat it as full damage.
        return (!rects.is_empty()).then_some(rects);
    }
    None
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

    let mut published = false;
    let fmt = state.format.lock().ok().and_then(|g| *g);
    if let Some(fmt) = fmt {
        let spa_buf = (*buf).buffer;
        if !spa_buf.is_null() && (*spa_buf).n_datas >= 1 && !(*spa_buf).datas.is_null() {
            let spa_data = &*(*spa_buf).datas;
            let mut scratch = state
                .recycle_pool
                .lock()
                .ok()
                .and_then(|mut pool| pool.pop())
                .unwrap_or_default();
            let extracted = extract_frame_from_spa_data(spa_data, fmt, &mut scratch);
            if !state.logged_first_frame.swap(true, Ordering::Relaxed) {
                let (chunk_size, chunk_stride) = if spa_data.chunk.is_null() {
                    (0, 0)
                } else {
                    ((*spa_data.chunk).size, (*spa_data.chunk).stride)
                };
                let nonzero_bytes = extracted
                    .as_ref()
                    .map(|f| f.data.iter().step_by(64).any(|&b| b != 0))
                    .unwrap_or(false);
                tracing::info!(
                    kind = spa_data.kind,
                    maxsize = spa_data.maxsize,
                    data_mapped = !spa_data.data.is_null(),
                    fd = spa_data.fd,
                    chunk_size,
                    chunk_stride,
                    extracted = extracted.is_some(),
                    nonzero_bytes,
                    "pipewire first video buffer received"
                );
            }
            if let Some(frame) = extracted {
                let incoming_damage = parse_spa_video_damage(
                    (*spa_buf).n_metas,
                    (*spa_buf).metas,
                    fmt.width,
                    fmt.height,
                );
                publish_frame_to_slot(
                    &state.latest_frame,
                    &state.recycle_pool,
                    frame,
                    incoming_damage,
                );
                published = true;
            } else if !scratch.is_empty() {
                if let Ok(mut pool) = state.recycle_pool.lock() {
                    if pool.len() < MAX_RECYCLE_POOL {
                        pool.push(scratch);
                    }
                }
            }
        }
    }

    (state.queue_fn)(state.stream, buf);

    if published {
        state.notify();
    }
}

/// Where the picture lies inside a mapped buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PictureLayout {
    offset: usize,
    /// Distance between rows, at least one row of pixels.
    stride: usize,
    /// Bytes that can be read; the last row may come without its padding.
    readable: usize,
}

/// Locates a `fmt`-sized picture in a buffer of `maxsize` bytes. Returns `None` if it does not fit
/// or the producer marked it as unusable.
fn picture_layout(
    chunk: Option<&SpaChunk>,
    maxsize: usize,
    fmt: NegotiatedVideoFormat,
) -> Option<PictureLayout> {
    let row = (fmt.width as usize).checked_mul(4)?;
    let rows = fmt.height as usize;
    if row == 0 || rows == 0 || maxsize == 0 {
        return None;
    }
    let (offset, stride) = match chunk {
        Some(c) if c.flags & SPA_CHUNK_FLAG_CORRUPTED != 0 => return None,
        Some(c) if c.size == 0 && c.stride <= 0 => return None,
        Some(c) => (c.offset as usize % maxsize, c.stride),
        None => (0, 0),
    };
    let stride = match usize::try_from(stride) {
        Ok(s) if s >= row => s,
        // Not given: rows without padding.
        Ok(0) | Err(_) => row,
        // Rows of another, narrower picture.
        Ok(_) => return None,
    };
    let available = maxsize - offset;
    let needed = stride.checked_mul(rows - 1)?.checked_add(row)?;
    if available < needed {
        return None;
    }
    Some(PictureLayout {
        offset,
        stride,
        readable: stride.checked_mul(rows)?.min(available),
    })
}

/// Copies the picture out of the mapped buffer `base`, reusing `scratch`.
///
/// # Safety
/// `base` must be readable for the `maxsize` bytes that `layout` was made for.
unsafe fn copy_picture(
    base: *const u8,
    layout: PictureLayout,
    fmt: NegotiatedVideoFormat,
    scratch: &mut Vec<u8>,
) -> RawFrame {
    let len = layout.stride * fmt.height as usize;
    let mut data = std::mem::take(scratch);
    data.resize(len, 0);
    std::ptr::copy_nonoverlapping(base.add(layout.offset), data.as_mut_ptr(), layout.readable);
    data[layout.readable..].fill(0);
    RawFrame {
        width: fmt.width,
        height: fmt.height,
        stride: layout.stride as u32,
        format: fmt.format,
        data,
        timestamp_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0),
    }
}

unsafe fn extract_frame_from_spa_data(
    spa_data: &SpaData,
    fmt: NegotiatedVideoFormat,
    scratch: &mut Vec<u8>,
) -> Option<RawFrame> {
    let maxsize = spa_data.maxsize as usize;
    let layout = picture_layout(spa_data.chunk.as_ref(), maxsize, fmt)?;

    if !spa_data.data.is_null() {
        return Some(copy_picture(spa_data.data.cast(), layout, fmt, scratch));
    }
    if !matches!(spa_data.kind, SPA_DATA_MEM_FD | SPA_DATA_DMA_BUF) || spa_data.fd < 0 {
        return None;
    }

    // Not mapped by PipeWire. `mapoffset` is documented to be page aligned.
    let mapped = libc::mmap(
        null_mut(),
        maxsize,
        libc::PROT_READ,
        libc::MAP_SHARED,
        spa_data.fd as c_int,
        spa_data.mapoffset as libc::off_t,
    );
    if mapped == libc::MAP_FAILED {
        return None;
    }
    let frame = copy_picture(mapped.cast(), layout, fmt, scratch);
    libc::munmap(mapped, maxsize);
    Some(frame)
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
        obj.prop_choice_range_fraction(SPA_FORMAT_VIDEO_FRAMERATE, (60, 1), (0, 1), (120, 1));
    });
    pod.into_bytes()
}

/// Builds a valid 8-byte-aligned `SPA_PARAM_Buffers` pod requesting CPU-mappable `MemFd`/`MemPtr`
/// video buffers matching the negotiated dimensions and stride.
pub(crate) fn build_buffers_param_pod(fmt: NegotiatedVideoFormat) -> Vec<u8> {
    let min_stride_u64 = (fmt.width as u64).saturating_mul(4).max(4);
    let max_stride_u64 = min_stride_u64
        .saturating_mul(2)
        .min(i32::MAX as u64)
        .max(min_stride_u64);
    let min_size_u64 = min_stride_u64
        .saturating_mul(fmt.height as u64)
        .min(i32::MAX as u64)
        .max(4);
    let max_size_u64 = min_size_u64
        .saturating_mul(2)
        .min(i32::MAX as u64)
        .max(min_size_u64);
    let data_types = ((1u32 << SPA_DATA_MEM_FD) | (1u32 << SPA_DATA_MEM_PTR)) as i32;

    let mut pod = PodBuilder::new();
    pod.begin_object(SPA_TYPE_OBJECT_PARAM_BUFFERS, SPA_PARAM_BUFFERS, |obj| {
        obj.prop_choice_range_int(SPA_PARAM_BUFFERS_BUFFERS, 4, 2, 16);
        obj.prop_int(SPA_PARAM_BUFFERS_BLOCKS, 1);
        obj.prop_choice_range_int(
            SPA_PARAM_BUFFERS_SIZE,
            min_size_u64 as i32,
            min_size_u64 as i32,
            max_size_u64 as i32,
        );
        obj.prop_choice_range_int(
            SPA_PARAM_BUFFERS_STRIDE,
            min_stride_u64 as i32,
            min_stride_u64 as i32,
            max_stride_u64 as i32,
        );
        obj.prop_int(SPA_PARAM_BUFFERS_ALIGN, 16);
        obj.prop_choice_flags_int(SPA_PARAM_BUFFERS_DATA_TYPE, data_types);
    });
    pod.into_bytes()
}

/// Builds a `SPA_PARAM_Meta` pod requesting `SPA_META_VideoDamage` with room for
/// 1..=`MAX_DAMAGE_REGIONS` `spa_meta_region` entries per buffer.
pub(crate) fn build_video_damage_meta_pod() -> Vec<u8> {
    let region_size = std::mem::size_of::<SpaMetaRegion>() as i32;
    let max_size = region_size * MAX_DAMAGE_REGIONS as i32;
    let mut pod = PodBuilder::new();
    pod.begin_object(SPA_TYPE_OBJECT_PARAM_META, SPA_PARAM_META, |obj| {
        obj.prop_id(SPA_PARAM_META_TYPE, SPA_META_VIDEO_DAMAGE);
        obj.prop_choice_range_int(SPA_PARAM_META_SIZE, max_size, region_size, max_size);
    });
    pod.into_bytes()
}

/// Unwraps a direct SPA pod value or extracts the selected/default child value from `SPA_TYPE_CHOICE`.
fn unwrap_pod_value(val_type: u32, payload: &[u8]) -> Option<(u32, &[u8])> {
    if val_type == SPA_TYPE_CHOICE {
        if payload.len() < 16 {
            return None;
        }
        let child_size = u32::from_ne_bytes(payload[8..12].try_into().ok()?) as usize;
        let child_type = u32::from_ne_bytes(payload[12..16].try_into().ok()?);
        if child_size == 0 || payload.len() < 16 + child_size {
            return None;
        }
        Some((child_type, &payload[16..16 + child_size]))
    } else {
        Some((val_type, payload))
    }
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

        if let Some((eff_type, eff_val)) =
            unwrap_pod_value(val_type, &bytes[val_start..val_start + val_size])
        {
            if key == SPA_FORMAT_VIDEO_FORMAT && eff_type == SPA_TYPE_ID && eff_val.len() >= 4 {
                let vid = u32::from_ne_bytes(eff_val[0..4].try_into().ok()?);
                format = match vid {
                    SPA_VIDEO_FORMAT_BGRX | SPA_VIDEO_FORMAT_BGRA => Some(PixelFormat::Bgra),
                    SPA_VIDEO_FORMAT_RGBX | SPA_VIDEO_FORMAT_RGBA => Some(PixelFormat::Rgba),
                    _ => None,
                };
            } else if key == SPA_FORMAT_VIDEO_SIZE
                && eff_type == SPA_TYPE_RECTANGLE
                && eff_val.len() >= 8
            {
                width = u32::from_ne_bytes(eff_val[0..4].try_into().ok()?);
                height = u32::from_ne_bytes(eff_val[4..8].try_into().ok()?);
            }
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

    fn prop_int(&mut self, key: u32, val: i32) {
        self.push_u32(key);
        self.push_u32(0); // flags
        self.push_u32(4); // size of int
        self.push_u32(SPA_TYPE_INT);
        self.buf.extend_from_slice(&val.to_ne_bytes());
        self.pad8();
    }

    fn prop_choice_range_int(&mut self, key: u32, def: i32, min: i32, max: i32) {
        self.push_u32(key);
        self.push_u32(0);
        let choice_pos = self.buf.len();
        self.push_u32(0);
        self.push_u32(SPA_TYPE_CHOICE);
        self.push_u32(SPA_CHOICE_RANGE);
        self.push_u32(0);
        self.push_u32(4); // sizeof(i32)
        self.push_u32(SPA_TYPE_INT);
        for v in [def, min, max] {
            self.buf.extend_from_slice(&v.to_ne_bytes());
        }
        let choice_size = (self.buf.len() - choice_pos - 8) as u32;
        self.buf[choice_pos..choice_pos + 4].copy_from_slice(&choice_size.to_ne_bytes());
        self.pad8();
    }

    fn prop_choice_flags_int(&mut self, key: u32, flags: i32) {
        self.push_u32(key);
        self.push_u32(0);
        let choice_pos = self.buf.len();
        self.push_u32(0);
        self.push_u32(SPA_TYPE_CHOICE);
        self.push_u32(SPA_CHOICE_FLAGS);
        self.push_u32(0);
        self.push_u32(4); // sizeof(i32)
        self.push_u32(SPA_TYPE_INT);
        self.buf.extend_from_slice(&flags.to_ne_bytes());
        let choice_size = (self.buf.len() - choice_pos - 8) as u32;
        self.buf[choice_pos..choice_pos + 4].copy_from_slice(&choice_size.to_ne_bytes());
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
        assert_eq!(size_of::<SpaInterface>(), 32);
        assert_eq!(std::mem::offset_of!(PwCoreMethods, get_registry), 48);
    }

    const TINY: NegotiatedVideoFormat = NegotiatedVideoFormat {
        width: 4,
        height: 3,
        format: PixelFormat::Bgra,
    };

    fn chunk(offset: u32, size: u32, stride: i32) -> SpaChunk {
        SpaChunk {
            offset,
            size,
            stride,
            flags: 0,
        }
    }

    #[test]
    fn picture_layout_accepts_only_what_fits_in_the_buffer() {
        let layout = |c: SpaChunk, max: usize| picture_layout(Some(&c), max, TINY);
        let found = |offset, stride, readable| {
            Some(PictureLayout {
                offset,
                stride,
                readable,
            })
        };

        // Packed rows, padded rows, and a last row without padding.
        assert_eq!(layout(chunk(0, 48, 16), 48), found(0, 16, 48));
        assert_eq!(layout(chunk(0, 60, 20), 60), found(0, 20, 60));
        assert_eq!(layout(chunk(0, 56, 20), 56), found(0, 20, 56));
        assert_eq!(layout(chunk(8, 48, 16), 56), found(8, 16, 48));
        // The offset counts modulo the buffer size.
        assert_eq!(layout(chunk(48, 48, 16), 48), found(0, 16, 48));
        // No usable stride: rows without padding.
        assert_eq!(layout(chunk(0, 48, 0), 48), found(0, 16, 48));
        assert_eq!(layout(chunk(0, 48, -16), 48), found(0, 16, 48));
        assert_eq!(picture_layout(None, 48, TINY), found(0, 16, 48));

        // Too short, also because of the offset or a huge stride.
        assert_eq!(layout(chunk(0, 48, 16), 47), None);
        assert_eq!(layout(chunk(1, 48, 16), 48), None);
        assert_eq!(layout(chunk(0, 48, i32::MAX), 48), None);
        assert_eq!(picture_layout(None, 0, TINY), None);
        // Rows of another picture, no data, or marked as corrupted.
        assert_eq!(layout(chunk(0, 48, 12), 48), None);
        assert_eq!(layout(chunk(0, 0, 0), 48), None);
        let corrupted = SpaChunk {
            flags: SPA_CHUNK_FLAG_CORRUPTED,
            ..chunk(0, 48, 16)
        };
        assert_eq!(layout(corrupted, 48), None);
        let empty = NegotiatedVideoFormat { height: 0, ..TINY };
        assert_eq!(picture_layout(None, 48, empty), None);
    }

    #[test]
    fn extracts_pictures_from_pointer_and_fd_buffers_without_reading_past_them() {
        let extract = |kind, fd, bytes: Option<&mut Vec<u8>>, maxsize, mut c: SpaChunk| {
            let data = SpaData {
                kind,
                flags: 0,
                fd,
                mapoffset: 0,
                maxsize,
                data: bytes.map_or(null_mut(), |b| b.as_mut_ptr().cast()),
                chunk: &mut c,
            };
            // A recycled buffer holds old pixels that must not show up again.
            let mut scratch = vec![0xEE; 100];
            unsafe { extract_frame_from_spa_data(&data, TINY, &mut scratch) }
        };
        let mut pixels: Vec<u8> = (0..56).collect();

        let frame = extract(
            SPA_DATA_MEM_PTR,
            -1,
            Some(&mut pixels),
            56,
            chunk(0, 56, 20),
        )
        .expect("last row without padding");
        assert_eq!((frame.width, frame.height, frame.stride), (4, 3, 20));
        assert_eq!(frame.data.len(), 60);
        assert_eq!(frame.data[..56], pixels[..]);
        assert_eq!(frame.data[56..], [0; 4]);

        let short = extract(
            SPA_DATA_MEM_PTR,
            -1,
            Some(&mut pixels),
            40,
            chunk(0, 40, 16),
        );
        assert!(short.is_none());

        let fd = unsafe { libc::memfd_create(c"link-test".as_ptr(), 0) };
        assert!(fd >= 0);
        let written = unsafe { libc::write(fd, pixels.as_ptr().cast(), pixels.len()) };
        assert_eq!(written, 56);
        let frame = extract(SPA_DATA_MEM_FD, i64::from(fd), None, 56, chunk(8, 48, 16))
            .expect("unmapped memfd buffer");
        assert_eq!(frame.data[..], pixels[8..56]);
        unsafe { libc::close(fd) };

        assert!(extract(SPA_DATA_MEM_PTR, -1, None, 56, chunk(0, 56, 16)).is_none());
    }

    #[test]
    fn ended_stream_reports_lost_and_wakes_waiters() {
        let slot: LatestFrameSlot = Arc::new((Mutex::new(LatestFrameState::new()), Condvar::new()));
        let mut seq = 0;
        let err = capture_arc_from_slot(&slot, &mut seq, Duration::ZERO).unwrap_err();
        assert!(matches!(err, CaptureError::Unavailable(_)), "{err}");

        let waiter = {
            let slot = Arc::clone(&slot);
            std::thread::spawn(move || {
                capture_arc_from_slot(&slot, &mut 0, Duration::from_secs(20)).unwrap_err()
            })
        };
        let (lock, cvar) = &*slot;
        lock.lock().unwrap().ended = Some("gone".into());
        cvar.notify_all();
        assert!(matches!(waiter.join().unwrap(), CaptureError::Lost(r) if r == "gone"));

        // A frame that arrived earlier is not shown as if the screen were still live.
        lock.lock().unwrap().frame = Some(Arc::new(RawFrame::default()));
        let err = capture_arc_from_slot(&slot, &mut seq, Duration::ZERO).unwrap_err();
        assert!(matches!(err, CaptureError::Lost(_)), "{err}");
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

    #[test]
    fn buffers_param_pod_is_aligned_and_valid() {
        let pod = build_buffers_param_pod(NegotiatedVideoFormat {
            width: 1920,
            height: 1080,
            format: PixelFormat::Bgra,
        });
        assert_eq!(pod.len() % 8, 0);
        let size = u32::from_ne_bytes(pod[0..4].try_into().unwrap()) as usize;
        let kind = u32::from_ne_bytes(pod[4..8].try_into().unwrap());
        let obj_type = u32::from_ne_bytes(pod[8..12].try_into().unwrap());
        let obj_id = u32::from_ne_bytes(pod[12..16].try_into().unwrap());
        assert_eq!(kind, SPA_TYPE_OBJECT);
        assert_eq!(obj_type, SPA_TYPE_OBJECT_PARAM_BUFFERS);
        assert_eq!(obj_id, SPA_PARAM_BUFFERS);
        assert_eq!(size + 8, pod.len());
    }

    #[test]
    fn parses_choice_wrapped_format_pod() {
        let mut p = PodBuilder::new();
        p.begin_object(SPA_TYPE_OBJECT_FORMAT, SPA_PARAM_FORMAT, |obj| {
            obj.prop_id(SPA_FORMAT_MEDIA_TYPE, SPA_MEDIA_TYPE_VIDEO);
            obj.prop_id(SPA_FORMAT_MEDIA_SUBTYPE, SPA_MEDIA_SUBTYPE_RAW);

            // Choice(None, Id BGRA, BGRA, BGRx) — matches live xdg-desktop-portal-cutefish wire pod
            obj.push_u32(SPA_FORMAT_VIDEO_FORMAT);
            obj.push_u32(0);
            let fmt_pos = obj.buf.len();
            obj.push_u32(0);
            obj.push_u32(SPA_TYPE_CHOICE);
            obj.push_u32(SPA_CHOICE_NONE);
            obj.push_u32(0);
            obj.push_u32(4);
            obj.push_u32(SPA_TYPE_ID);
            obj.push_u32(SPA_VIDEO_FORMAT_BGRA);
            obj.push_u32(SPA_VIDEO_FORMAT_BGRA);
            obj.push_u32(SPA_VIDEO_FORMAT_BGRX);
            let fmt_sz = (obj.buf.len() - fmt_pos - 8) as u32;
            obj.buf[fmt_pos..fmt_pos + 4].copy_from_slice(&fmt_sz.to_ne_bytes());
            obj.pad8();

            // Choice(None, Rectangle 1920x1080)
            obj.push_u32(SPA_FORMAT_VIDEO_SIZE);
            obj.push_u32(0);
            let sz_pos = obj.buf.len();
            obj.push_u32(0);
            obj.push_u32(SPA_TYPE_CHOICE);
            obj.push_u32(SPA_CHOICE_NONE);
            obj.push_u32(0);
            obj.push_u32(8);
            obj.push_u32(SPA_TYPE_RECTANGLE);
            obj.push_u32(1920);
            obj.push_u32(1080);
            obj.push_u32(1920);
            obj.push_u32(1080);
            let rect_sz = (obj.buf.len() - sz_pos - 8) as u32;
            obj.buf[sz_pos..sz_pos + 4].copy_from_slice(&rect_sz.to_ne_bytes());
            obj.pad8();
        });

        let parsed = parse_video_format_pod(&p.into_bytes()).expect("parse choice-wrapped format");
        assert_eq!(
            parsed,
            NegotiatedVideoFormat {
                width: 1920,
                height: 1080,
                format: PixelFormat::Bgra
            }
        );
    }

    #[test]
    fn spa_meta_video_damage_clips_and_accumulates_across_skipped_frames() {
        // ABI: spa/buffer/meta.h `enum spa_meta_type` -> SPA_META_VideoDamage == 3 (4 is Bitmap).
        assert_eq!(SPA_META_VIDEO_DAMAGE, 3);
        let mut regions = [
            SpaMetaRegion {
                position: SpaPoint { x: -10, y: 20 },
                size: SpaRectangle {
                    width: 50,
                    height: 30,
                },
            },
            SpaMetaRegion {
                position: SpaPoint { x: 1900, y: 1060 },
                size: SpaRectangle {
                    width: 100,
                    height: 100,
                },
            },
        ];
        let mut meta = SpaMeta {
            kind: SPA_META_VIDEO_DAMAGE,
            size: (std::mem::size_of::<SpaMetaRegion>() * regions.len()) as u32,
            data: regions.as_mut_ptr().cast(),
        };
        let parsed = unsafe { parse_spa_video_damage(1, &mut meta, 1920, 1080) }
            .expect("should parse valid damage");
        assert_eq!(
            parsed,
            vec![
                DirtyRect {
                    x: 0,
                    y: 20,
                    width: 40,
                    height: 30
                },
                DirtyRect {
                    x: 1900,
                    y: 1060,
                    width: 20,
                    height: 20
                },
            ]
        );

        let slot = Arc::new((Mutex::new(LatestFrameState::new()), Condvar::new()));
        let pool = Mutex::new(Vec::new());
        let make_frame = |val: u8| RawFrame {
            width: 1920,
            height: 1080,
            stride: 1920 * 4,
            format: PixelFormat::Bgra,
            data: vec![val; 1920 * 1080 * 4],
            timestamp_ms: 1,
        };

        // First frame drains as Full regardless of incoming rects.
        publish_frame_to_slot(&slot, &pool, make_frame(1), Some(parsed.clone()));
        let mut seq = 0;
        let first = capture_arc_from_slot(&slot, &mut seq, Duration::from_millis(10)).unwrap();
        match first {
            CaptureArcStatus::Captured { dirty_rects, .. } => {
                assert_eq!(
                    dirty_rects,
                    vec![DirtyRect {
                        x: 0,
                        y: 0,
                        width: 1920,
                        height: 1080
                    }]
                );
            }
            CaptureArcStatus::Unchanged => panic!("expected first frame"),
        }

        // Two frames arrive before consumer reads -> rects must accumulate across the skipped frame.
        publish_frame_to_slot(
            &slot,
            &pool,
            make_frame(2),
            Some(vec![DirtyRect {
                x: 10,
                y: 10,
                width: 20,
                height: 20,
            }]),
        );
        publish_frame_to_slot(
            &slot,
            &pool,
            make_frame(3),
            Some(vec![DirtyRect {
                x: 200,
                y: 300,
                width: 40,
                height: 50,
            }]),
        );
        let second = capture_arc_from_slot(&slot, &mut seq, Duration::from_millis(10)).unwrap();
        match second {
            CaptureArcStatus::Captured {
                frame, dirty_rects, ..
            } => {
                assert_eq!(frame.data[0], 3);
                assert_eq!(
                    dirty_rects,
                    vec![
                        DirtyRect {
                            x: 10,
                            y: 10,
                            width: 20,
                            height: 20
                        },
                        DirtyRect {
                            x: 200,
                            y: 300,
                            width: 40,
                            height: 50
                        },
                    ]
                );
            }
            CaptureArcStatus::Unchanged => panic!("expected second frame"),
        }
    }

    #[test]
    fn spa_meta_video_damage_stops_at_invalid_entry_and_ignores_other_meta_types() {
        let mut regions = [
            SpaMetaRegion {
                position: SpaPoint { x: 5, y: 6 },
                size: SpaRectangle {
                    width: 7,
                    height: 8,
                },
            },
            // Invalid entry terminates the array; the trailing region must be ignored.
            SpaMetaRegion {
                position: SpaPoint { x: 0, y: 0 },
                size: SpaRectangle {
                    width: 0,
                    height: 0,
                },
            },
            SpaMetaRegion {
                position: SpaPoint { x: 100, y: 100 },
                size: SpaRectangle {
                    width: 10,
                    height: 10,
                },
            },
        ];
        let region_bytes = (std::mem::size_of::<SpaMetaRegion>() * regions.len()) as u32;
        let mut metas = [
            SpaMeta {
                kind: 4, // SPA_META_Bitmap must not be parsed as damage.
                size: region_bytes,
                data: regions.as_mut_ptr().cast(),
            },
            SpaMeta {
                kind: SPA_META_VIDEO_DAMAGE,
                size: region_bytes,
                data: regions.as_mut_ptr().cast(),
            },
        ];
        let parsed = unsafe { parse_spa_video_damage(2, metas.as_mut_ptr(), 1920, 1080) };
        assert_eq!(
            parsed,
            Some(vec![DirtyRect {
                x: 5,
                y: 6,
                width: 7,
                height: 8
            }])
        );

        // Damage meta whose first entry is already the terminator => no usable damage (full).
        let mut empty = [SpaMetaRegion {
            position: SpaPoint { x: 0, y: 0 },
            size: SpaRectangle {
                width: 0,
                height: 0,
            },
        }];
        let mut meta = SpaMeta {
            kind: SPA_META_VIDEO_DAMAGE,
            size: std::mem::size_of::<SpaMetaRegion>() as u32,
            data: empty.as_mut_ptr().cast(),
        };
        assert_eq!(
            unsafe { parse_spa_video_damage(1, &mut meta, 1920, 1080) },
            None
        );
        // Only a Bitmap meta present => damage unavailable.
        assert_eq!(
            unsafe { parse_spa_video_damage(1, metas.as_mut_ptr(), 1920, 1080) },
            None
        );
    }

    #[test]
    fn video_damage_meta_pod_requests_region_array() {
        let pod = build_video_damage_meta_pod();
        assert_eq!(pod.len() % 8, 0);
        let size = u32::from_ne_bytes(pod[0..4].try_into().unwrap()) as usize;
        assert_eq!(size + 8, pod.len());
        assert_eq!(
            u32::from_ne_bytes(pod[4..8].try_into().unwrap()),
            SPA_TYPE_OBJECT
        );
        assert_eq!(
            u32::from_ne_bytes(pod[8..12].try_into().unwrap()),
            SPA_TYPE_OBJECT_PARAM_META
        );
        assert_eq!(
            u32::from_ne_bytes(pod[12..16].try_into().unwrap()),
            SPA_PARAM_META
        );
        // First property: key=type, Id pod carrying SPA_META_VideoDamage.
        assert_eq!(
            u32::from_ne_bytes(pod[16..20].try_into().unwrap()),
            SPA_PARAM_META_TYPE
        );
        assert_eq!(
            u32::from_ne_bytes(pod[28..32].try_into().unwrap()),
            SPA_TYPE_ID
        );
        assert_eq!(
            u32::from_ne_bytes(pod[32..36].try_into().unwrap()),
            SPA_META_VIDEO_DAMAGE
        );
        // Second property: key=size, Range choice of Int (default, min, max).
        assert_eq!(
            u32::from_ne_bytes(pod[40..44].try_into().unwrap()),
            SPA_PARAM_META_SIZE
        );
        assert_eq!(
            u32::from_ne_bytes(pod[52..56].try_into().unwrap()),
            SPA_TYPE_CHOICE
        );
        let ints: Vec<i32> = pod[72..84]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| i32::from_ne_bytes(*c))
            .collect();
        let region = std::mem::size_of::<SpaMetaRegion>() as i32;
        assert_eq!(region, 16);
        assert_eq!(
            ints,
            vec![
                region * MAX_DAMAGE_REGIONS as i32,
                region,
                region * MAX_DAMAGE_REGIONS as i32
            ]
        );
    }

    #[test]
    fn periodic_full_damage_refresh_bounds_under_reported_damage() {
        let slot = Arc::new((Mutex::new(LatestFrameState::new()), Condvar::new()));
        let pool = Mutex::new(Vec::new());
        let small = vec![DirtyRect {
            x: 1,
            y: 1,
            width: 2,
            height: 2,
        }];
        let full = vec![DirtyRect {
            x: 0,
            y: 0,
            width: 64,
            height: 64,
        }];
        let mut seq = 0;
        let mut full_at = Vec::new();
        for i in 1..=(FULL_DAMAGE_REFRESH_INTERVAL * 2) {
            let frame = RawFrame {
                width: 64,
                height: 64,
                stride: 64 * 4,
                format: PixelFormat::Bgra,
                data: vec![0; 64 * 64 * 4],
                timestamp_ms: i,
            };
            publish_frame_to_slot(&slot, &pool, frame, Some(small.clone()));
            match capture_arc_from_slot(&slot, &mut seq, Duration::from_millis(10)).unwrap() {
                CaptureArcStatus::Captured { dirty_rects, .. } => {
                    if dirty_rects == full {
                        full_at.push(i);
                    } else {
                        assert_eq!(dirty_rects, small);
                    }
                }
                CaptureArcStatus::Unchanged => panic!("expected frame {i}"),
            }
        }
        // Frame 1 (initial) plus every FULL_DAMAGE_REFRESH_INTERVAL-th frame.
        assert_eq!(
            full_at,
            vec![
                1,
                FULL_DAMAGE_REFRESH_INTERVAL,
                FULL_DAMAGE_REFRESH_INTERVAL * 2
            ]
        );
    }

    #[test]
    fn capture_arc_returns_shared_arc_without_mutating_previous() {
        let slot = Arc::new((Mutex::new(LatestFrameState::new()), Condvar::new()));
        let pool = Mutex::new(Vec::new());
        let make_frame = |val: u8| RawFrame {
            width: 64,
            height: 64,
            stride: 64 * 4,
            format: PixelFormat::Bgra,
            data: vec![val; 64 * 64 * 4],
            timestamp_ms: val as u64,
        };

        publish_frame_to_slot(&slot, &pool, make_frame(11), None);
        let mut seq = 0;
        let held_arc =
            match capture_arc_from_slot(&slot, &mut seq, Duration::from_millis(10)).unwrap() {
                CaptureArcStatus::Captured { frame, .. } => frame,
                CaptureArcStatus::Unchanged => panic!("expected first frame"),
            };
        assert_eq!(held_arc.data[0], 11);

        // Overwrite with a new frame while `held_arc` is still alive; `held_arc` must remain 11
        // and its buffer must NOT be recycled into `pool`.
        publish_frame_to_slot(&slot, &pool, make_frame(22), None);
        assert_eq!(pool.lock().unwrap().len(), 0);
        assert!(held_arc.data.iter().all(|&b| b == 11));

        let next_arc =
            match capture_arc_from_slot(&slot, &mut seq, Duration::from_millis(10)).unwrap() {
                CaptureArcStatus::Captured { frame, .. } => frame,
                CaptureArcStatus::Unchanged => panic!("expected next frame"),
            };
        assert_eq!(next_arc.data[0], 22);
        assert!(held_arc.data.iter().all(|&b| b == 11));

        // Dropping `held_arc` and overwriting `next_arc` (after consumer drops `next_arc`) recycles.
        drop(held_arc);
        drop(next_arc);
        publish_frame_to_slot(&slot, &pool, make_frame(33), None);
        assert_eq!(pool.lock().unwrap().len(), 1);
    }
}
