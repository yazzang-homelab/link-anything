//! Keeps this computer from falling asleep while it is used from somewhere else.

/// Until this is dropped, the computer does not go to sleep, turn off its screen or lock itself just
/// because nobody touches it. People can still do any of that by hand.
///
/// Windows ties the request to a thread, so it has to be dropped where it was made.
pub struct KeepAwake {
    _request: platform::Request,
    _same_thread: std::marker::PhantomData<*const ()>,
}

impl KeepAwake {
    /// `reason` may be shown to the user. `None` if this system does not take such requests.
    pub fn start(reason: &str) -> Option<Self> {
        Some(Self {
            _request: platform::Request::start(reason)?,
            _same_thread: std::marker::PhantomData,
        })
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use windows_sys::Win32::System::Power::{
        SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
    };

    pub struct Request;

    impl Request {
        pub fn start(_reason: &str) -> Option<Self> {
            let wanted = ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED;
            // SAFETY: takes and returns plain numbers.
            (unsafe { SetThreadExecutionState(wanted) } != 0).then_some(Self)
        }
    }

    impl Drop for Request {
        fn drop(&mut self) {
            // SAFETY: as above.
            unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use core_foundation::base::TCFType;
    use core_foundation::string::{CFString, CFStringRef};

    const LEVEL_ON: u32 = 255;

    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        fn IOPMAssertionCreateWithName(
            kind: CFStringRef,
            level: u32,
            name: CFStringRef,
            id: *mut u32,
        ) -> i32;
        fn IOPMAssertionRelease(id: u32) -> i32;
    }

    pub struct Request(u32);

    impl Request {
        pub fn start(reason: &str) -> Option<Self> {
            let kind = CFString::from_static_string("PreventUserIdleDisplaySleep");
            let name = CFString::new(reason);
            let mut id = 0;
            // SAFETY: both strings and `id` outlive the call.
            let result = unsafe {
                IOPMAssertionCreateWithName(
                    kind.as_concrete_TypeRef(),
                    LEVEL_ON,
                    name.as_concrete_TypeRef(),
                    &mut id,
                )
            };
            (result == 0).then_some(Self(id))
        }
    }

    impl Drop for Request {
        fn drop(&mut self) {
            // SAFETY: `start` got this id from the system, and it is released only here.
            unsafe { IOPMAssertionRelease(self.0) };
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use std::time::Duration;

    use x11rb::connection::Connection as _;
    use x11rb::protocol::screensaver::ConnectionExt as _;
    use x11rb::rust_connection::RustConnection;
    use zbus::zvariant::OwnedFd;
    use zbus::Connection;

    const APP: &str = "Link Anything";

    /// Every part ends its request when its connection closes.
    pub struct Request {
        _idle_suspend: Option<OwnedFd>,
        _desktop: Option<Connection>,
        _x11: Option<RustConnection>,
        /// Dropped last: the bus connection needs it.
        _runtime: tokio::runtime::Runtime,
    }

    impl Request {
        pub fn start(reason: &str) -> Option<Self> {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .thread_name("link-keep-awake")
                .enable_all()
                .build()
                .ok()?;
            let (idle_suspend, desktop) = runtime.block_on(async {
                let limit = Duration::from_secs(3);
                tokio::join!(
                    async { tokio::time::timeout(limit, logind(reason)).await.ok()?.ok() },
                    async {
                        tokio::time::timeout(limit, desktop(reason))
                            .await
                            .ok()?
                            .ok()
                    },
                )
            });
            let x11 = std::env::var_os("WAYLAND_DISPLAY")
                .is_none()
                .then(x11)
                .flatten();
            if idle_suspend.is_none() && desktop.is_none() && x11.is_none() {
                return None;
            }
            Some(Self {
                _idle_suspend: idle_suspend,
                _desktop: desktop,
                _x11: x11,
                _runtime: runtime,
            })
        }
    }

    /// Stops automatic suspend. Suspending from the menu still works.
    async fn logind(reason: &str) -> zbus::Result<OwnedFd> {
        Connection::system()
            .await?
            .call_method(
                Some("org.freedesktop.login1"),
                "/org/freedesktop/login1",
                Some("org.freedesktop.login1.Manager"),
                "Inhibit",
                &("idle", APP, reason, "block"),
            )
            .await?
            .body()
            .deserialize()
    }

    /// Stops the screen saver, and with it the lock screen, of GNOME, KDE, Xfce and others.
    async fn desktop(reason: &str) -> zbus::Result<Connection> {
        let bus = Connection::session().await?;
        bus.call_method(
            Some("org.freedesktop.ScreenSaver"),
            "/org/freedesktop/ScreenSaver",
            Some("org.freedesktop.ScreenSaver"),
            "Inhibit",
            &(APP, reason),
        )
        .await?;
        Ok(bus)
    }

    /// The timers of the X server itself, for desktops without a screen saver of their own.
    fn x11() -> Option<RustConnection> {
        let (conn, _) = x11rb::connect(None).ok()?;
        conn.screensaver_query_version(1, 1).ok()?.reply().ok()?;
        conn.screensaver_suspend(1).ok()?.check().ok()?;
        conn.flush().ok()?;
        Some(conn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shows what the system knows about the request. By hand, on a desktop:
    /// `cargo test -p link-capture keep_awake -- --ignored --nocapture`
    #[test]
    #[ignore = "asks the real desktop to stay awake for a moment"]
    fn hold_for_five_seconds() {
        let request = KeepAwake::start("Someone is using this computer remotely");
        println!("request taken: {}", request.is_some());
        std::thread::sleep(std::time::Duration::from_secs(5));
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn the_system_takes_the_request() {
        assert!(KeepAwake::start("test").is_some());
    }
}
