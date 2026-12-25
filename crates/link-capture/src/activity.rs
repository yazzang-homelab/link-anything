//! Tells when this computer was last used, so that the person at it can take precedence over viewers.

use std::time::{Duration, Instant};

/// Knows the time of the last key press or pointer move, wherever it came from. Input injected by this
/// program counts as well, so callers have to compare with the time of their own last event.
pub struct ActivityClock(platform::Clock);

impl ActivityClock {
    /// `None` if this system does not tell.
    pub fn open() -> Option<Self> {
        platform::Clock::open().map(Self)
    }

    /// Waits up to `timeout`, then returns when the computer was last used. `None` means that the
    /// answer is not available any more, for example because the desktop session ended.
    pub fn last_use(&mut self, timeout: Duration) -> Option<Instant> {
        self.0.last_use(timeout)
    }
}

/// Sleeps, then turns "idle for so long" into a point in time.
#[cfg_attr(target_os = "linux", allow(dead_code))]
fn wait_and_subtract(
    timeout: Duration,
    idle: impl FnOnce() -> Option<Duration>,
) -> Option<Instant> {
    std::thread::sleep(timeout);
    let idle = idle()?;
    let now = Instant::now();
    Some(now.checked_sub(idle).unwrap_or(now - timeout))
}

#[cfg(target_os = "windows")]
mod platform {
    use super::*;
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

    pub struct Clock;

    impl Clock {
        pub fn open() -> Option<Self> {
            Some(Self)
        }

        pub fn last_use(&mut self, timeout: Duration) -> Option<Instant> {
            wait_and_subtract(timeout, || {
                let mut info = LASTINPUTINFO {
                    cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
                    dwTime: 0,
                };
                // SAFETY: `info` is writable and states its size.
                let (ok, now) = unsafe { (GetLastInputInfo(&mut info), GetTickCount()) };
                (ok != 0).then(|| Duration::from_millis(now.wrapping_sub(info.dwTime).into()))
            })
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;

    const HID_SYSTEM_STATE: i32 = 1;
    const ANY_INPUT_EVENT: u32 = !0;

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
    }

    pub struct Clock;

    impl Clock {
        pub fn open() -> Option<Self> {
            Some(Self)
        }

        pub fn last_use(&mut self, timeout: Duration) -> Option<Instant> {
            wait_and_subtract(timeout, || {
                // SAFETY: takes and returns plain numbers.
                let seconds = unsafe {
                    CGEventSourceSecondsSinceLastEventType(HID_SYSTEM_STATE, ANY_INPUT_EVENT)
                };
                Duration::try_from_secs_f64(seconds).ok()
            })
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use x11rb::connection::{Connection as _, RequestConnection as _};
    use x11rb::protocol::screensaver::{self, ConnectionExt as _};
    use x11rb::rust_connection::RustConnection;

    pub enum Clock {
        Wayland(Box<wayland::IdleNotifier>),
        Gnome(Box<gnome::IdleMonitor>),
        X11(Box<RustConnection>, u32),
    }

    impl Clock {
        pub fn open() -> Option<Self> {
            // An X server that belongs to a Wayland desktop sees only part of the input.
            if std::env::var_os("WAYLAND_DISPLAY").is_some() {
                return wayland::IdleNotifier::connect()
                    .map(|n| Self::Wayland(Box::new(n)))
                    .or_else(|| gnome::IdleMonitor::connect().map(|m| Self::Gnome(Box::new(m))));
            }
            let (conn, screen) = x11rb::connect(None).ok()?;
            conn.extension_information(screensaver::X11_EXTENSION_NAME)
                .ok()??;
            let root = conn.setup().roots.get(screen)?.root;
            Some(Self::X11(Box::new(conn), root))
        }

        pub fn last_use(&mut self, timeout: Duration) -> Option<Instant> {
            match self {
                Self::Wayland(notifier) => notifier.last_use(timeout),
                Self::Gnome(monitor) => wait_and_subtract(timeout, || monitor.idle()),
                Self::X11(conn, root) => wait_and_subtract(timeout, || {
                    let info = conn.screensaver_query_info(*root).ok()?.reply().ok()?;
                    Some(Duration::from_millis(info.ms_since_user_input.into()))
                }),
            }
        }
    }

    /// KDE, sway, Hyprland, COSMIC and others.
    mod wayland {
        use super::*;
        use std::os::fd::AsRawFd;
        use wayland_client::globals::{registry_queue_init, GlobalListContents};
        use wayland_client::protocol::{wl_registry::WlRegistry, wl_seat::WlSeat};
        use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
        use wayland_protocols::ext::idle_notify::v1::client::{
            ext_idle_notification_v1::{Event, ExtIdleNotificationV1},
            ext_idle_notifier_v1::ExtIdleNotifierV1,
        };

        /// The compositor reports a pause after this long, and the first input after it.
        const PAUSE: Duration = Duration::from_millis(100);

        pub struct IdleNotifier {
            queue: EventQueue<LastUse>,
            last_use: LastUse,
        }

        struct LastUse {
            at: Instant,
            in_use: bool,
        }

        impl IdleNotifier {
            pub fn connect() -> Option<Self> {
                let conn = Connection::connect_to_env().ok()?;
                let (globals, mut queue) = registry_queue_init::<LastUse>(&conn).ok()?;
                let handle = queue.handle();
                let seat: WlSeat = globals.bind(&handle, 1..=1, ()).ok()?;
                let notifier: ExtIdleNotifierV1 = globals.bind(&handle, 1..=2, ()).ok()?;
                let pause = PAUSE.as_millis() as u32;
                if notifier.version() >= 2 {
                    // A playing video keeps the other kind of notification from reporting pauses.
                    notifier.get_input_idle_notification(pause, &seat, &handle, ());
                } else {
                    notifier.get_idle_notification(pause, &seat, &handle, ());
                }
                let long_ago = Instant::now().checked_sub(Duration::from_secs(60));
                let mut last_use = LastUse {
                    at: long_ago.unwrap_or_else(Instant::now),
                    in_use: false,
                };
                queue.roundtrip(&mut last_use).ok()?;
                Some(Self { queue, last_use })
            }

            pub fn last_use(&mut self, timeout: Duration) -> Option<Instant> {
                self.queue.flush().ok()?;
                if let Some(read) = self.queue.prepare_read() {
                    let mut fd = libc::pollfd {
                        fd: read.connection_fd().as_raw_fd(),
                        events: libc::POLLIN,
                        revents: 0,
                    };
                    // SAFETY: one valid entry, and `read` keeps the descriptor open.
                    if unsafe { libc::poll(&mut fd, 1, timeout.as_millis() as i32) } > 0 {
                        read.read().ok()?;
                    }
                }
                self.queue.dispatch_pending(&mut self.last_use).ok()?;
                Some(self.last_use.at)
            }
        }

        impl Dispatch<ExtIdleNotificationV1, ()> for LastUse {
            fn event(
                state: &mut Self,
                _: &ExtIdleNotificationV1,
                event: Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                let now = Instant::now();
                match event {
                    Event::Resumed => (state.at, state.in_use) = (now, true),
                    // The first pause after connecting does not mean that there was input before.
                    Event::Idled if state.in_use => {
                        state.at = state.at.max(now.checked_sub(PAUSE).unwrap_or(now));
                        state.in_use = false;
                    }
                    _ => {}
                }
            }
        }

        impl Dispatch<WlRegistry, GlobalListContents> for LastUse {
            fn event(
                _: &mut Self,
                _: &WlRegistry,
                _: <WlRegistry as Proxy>::Event,
                _: &GlobalListContents,
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }

        wayland_client::delegate_noop!(LastUse: ignore WlSeat);
        wayland_client::delegate_noop!(LastUse: ignore ExtIdleNotifierV1);
    }

    mod gnome {
        use super::*;
        use zbus::{Connection, Proxy};

        pub struct IdleMonitor {
            runtime: tokio::runtime::Runtime,
            monitor: Proxy<'static>,
        }

        impl IdleMonitor {
            pub fn connect() -> Option<Self> {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .ok()?;
                let monitor = runtime.block_on(async {
                    let bus = Connection::session().await?;
                    Proxy::new(
                        &bus,
                        "org.gnome.Mutter.IdleMonitor",
                        "/org/gnome/Mutter/IdleMonitor/Core",
                        "org.gnome.Mutter.IdleMonitor",
                    )
                    .await
                });
                let monitor = Self {
                    runtime,
                    monitor: monitor.ok()?,
                };
                monitor.idle().is_some().then_some(monitor)
            }

            pub fn idle(&self) -> Option<Duration> {
                let ask = self.monitor.call::<_, _, u64>("GetIdletime", &());
                let limited = async { tokio::time::timeout(Duration::from_secs(1), ask).await };
                let ms = self.runtime.block_on(limited).ok()?.ok()?;
                Some(Duration::from_millis(ms))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Prints when the computer is used, for trying it out on a real desktop:
    /// `cargo test -p link-capture activity -- --ignored --nocapture`
    #[test]
    #[ignore = "needs a desktop session"]
    fn watch_for_five_seconds() {
        let mut clock = ActivityClock::open().expect("this desktop does not tell");
        let start = Instant::now();
        let mut last = None;
        while start.elapsed() < Duration::from_secs(5) {
            let at = clock.last_use(Duration::from_millis(100)).unwrap();
            if last.is_none_or(|l| at > l + Duration::from_millis(20)) {
                println!(
                    "{:5} ms: used {} ms ago",
                    start.elapsed().as_millis(),
                    at.elapsed().as_millis()
                );
            }
            last = Some(at);
        }
    }
}
