//! Asks the desktop whether its screen is locked.

use std::time::Duration;

use tokio::time::timeout;
use zbus::proxy::{CacheProperties, MethodFlags};
use zbus::zvariant::OwnedValue;
use zbus::{Connection, Proxy};

const QUERY_TIMEOUT: Duration = Duration::from_secs(1);

/// Screen lockers with a `GetActive` method: the common name (KDE, Cutefish, ...) and GNOME's.
/// The interface is called like the bus name.
const LOCKERS: [(&str, &str); 2] = [
    (
        "org.freedesktop.ScreenSaver",
        "/org/freedesktop/ScreenSaver",
    ),
    ("org.gnome.ScreenSaver", "/org/gnome/ScreenSaver"),
];

pub(super) struct LockProbe {
    session_bus: Connection,
    system_bus: Option<Connection>,
}

impl LockProbe {
    /// `ask_logind` allows a look at the system bus when no screen locker answers.
    pub(super) async fn new(session_bus: Connection, ask_logind: bool) -> Self {
        let system_bus = if ask_logind {
            timeout(QUERY_TIMEOUT, Connection::system())
                .await
                .ok()
                .and_then(Result::ok)
        } else {
            None
        };
        Self {
            session_bus,
            system_bus,
        }
    }

    /// Whether the screen is locked. A desktop that does not tell counts as unlocked.
    pub(super) async fn is_locked(&self) -> bool {
        for (name, path) in LOCKERS {
            if let Some(locked) = self.locker_active(name, path).await {
                return locked;
            }
        }
        self.logind_locked().await.unwrap_or(false)
    }

    async fn locker_active(&self, name: &str, path: &str) -> Option<bool> {
        let query = async {
            let proxy: Proxy<'_> = zbus::proxy::Builder::new(&self.session_bus)
                .destination(name)?
                .path(path)?
                .interface(name)?
                .cache_properties(CacheProperties::No)
                .build()
                .await?;
            // Asking must not start a screen locker that is not running.
            proxy
                .call_with_flags("GetActive", MethodFlags::NoAutoStart.into(), &())
                .await
        };
        let answer: zbus::Result<Option<bool>> = timeout(QUERY_TIMEOUT, query).await.ok()?;
        answer.ok().flatten()
    }

    async fn logind_locked(&self) -> Option<bool> {
        let query = self.system_bus.as_ref()?.call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1/session/auto",
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.freedesktop.login1.Session", "LockedHint"),
        );
        let reply = timeout(QUERY_TIMEOUT, query).await.ok()?.ok()?;
        let value: OwnedValue = reply.body().deserialize().ok()?;
        bool::try_from(value).ok()
    }
}
