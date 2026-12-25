//! Host-side 한/영 (Hangul/English) IME toggle.
//!
//! A synthetic `KEY_HANGEUL`/`XK_Hangul` tap only toggles fcitx5 when the virtual keyboard's key
//! reaches a focused input context, and some compositors route uinput keys to fcitx5 only after the
//! virtual device was seen by the input method. fcitx5's D-Bus controller toggles the active input
//! context directly, so it is tried first; the injectors fall back to their key tap only when no
//! fcitx5 controller answers, which keeps one toggle per request.

use std::time::Duration;

use zbus::Connection;

const FCITX5_DEST: &str = "org.fcitx.Fcitx5";
const FCITX5_PATH: &str = "/controller";
const FCITX5_IFACE: &str = "org.fcitx.Fcitx.Controller1";
/// Bounds connecting plus the method call so a wedged bus never stalls the input executor.
const FCITX5_CALL_TIMEOUT: Duration = Duration::from_millis(400);

/// Toggles the host input method through fcitx5's D-Bus controller.
///
/// Returns `true` only when fcitx5 acknowledged `Toggle()`; callers must then skip their key-tap
/// fallback, otherwise the input method would flip twice and end up unchanged.
pub(crate) fn toggle_via_fcitx5() -> bool {
    toggle_via_fcitx5_on(None)
}

/// `bus_address` overrides the session bus (tests); `None` uses `DBUS_SESSION_BUS_ADDRESS`.
fn toggle_via_fcitx5_on(bus_address: Option<&str>) -> bool {
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return false;
    };
    let result = rt.block_on(async {
        tokio::time::timeout(FCITX5_CALL_TIMEOUT, async {
            let conn = match bus_address {
                Some(addr) => zbus::connection::Builder::address(addr)?.build().await?,
                None => Connection::session().await?,
            };
            conn.call_method(
                Some(FCITX5_DEST),
                FCITX5_PATH,
                Some(FCITX5_IFACE),
                "Toggle",
                &(),
            )
            .await?;
            Ok::<(), zbus::Error>(())
        })
        .await
    });
    match result {
        Ok(Ok(())) => true,
        Ok(Err(e)) => {
            tracing::debug!("fcitx5 D-Bus Toggle unavailable, falling back to key tap: {e}");
            false
        }
        Err(_) => {
            tracing::warn!(
                "fcitx5 D-Bus Toggle timed out after {FCITX5_CALL_TIMEOUT:?}; falling back to key tap"
            );
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fcitx5_state() -> Option<i32> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()?;
        rt.block_on(async {
            let conn = Connection::session().await.ok()?;
            let reply = conn
                .call_method(
                    Some(FCITX5_DEST),
                    FCITX5_PATH,
                    Some(FCITX5_IFACE),
                    "State",
                    &(),
                )
                .await
                .ok()?;
            reply.body().deserialize::<i32>().ok()
        })
    }

    /// Live check against the desktop session's fcitx5; flips the IME twice to restore it.
    #[test]
    #[ignore = "needs a running fcitx5 session; toggles the user's input method"]
    fn fcitx5_toggle_flips_state_and_restores() {
        let before = fcitx5_state().expect("fcitx5 controller State()");
        assert!(toggle_via_fcitx5());
        let flipped = fcitx5_state().expect("State after toggle");
        assert!(toggle_via_fcitx5());
        let restored = fcitx5_state().expect("State after second toggle");
        assert_ne!(
            before, flipped,
            "Toggle() must change the input method state"
        );
        assert_eq!(before, restored);
    }

    #[test]
    fn missing_session_bus_reports_failure_without_hanging() {
        let start = std::time::Instant::now();
        assert!(!toggle_via_fcitx5_on(Some(
            "unix:path=/nonexistent/link-anything-bus"
        )));
        assert!(start.elapsed() < FCITX5_CALL_TIMEOUT * 3);
    }
}
