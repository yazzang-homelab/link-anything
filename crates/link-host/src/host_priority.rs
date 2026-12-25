//! "Host priority": while someone uses the computer itself, viewers have to wait.

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use link_capture::activity::ActivityClock;
use link_protocol::ArbitrationPolicy;

use crate::rtc::RemoteHub;

const LOOK_EVERY: Duration = Duration::from_millis(100);
/// Input injected for a viewer counts as use of the computer too, up to this much later.
const ECHO: Duration = Duration::from_millis(80);

/// Whether this computer tells when it is used. Without that, the policy could not do anything.
pub fn is_supported() -> bool {
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    *SUPPORTED.get_or_init(|| ActivityClock::open().is_some())
}

/// Watches for local use as long as `hub` exists.
pub fn watch(hub: &Arc<RemoteHub>) {
    if hub.is_headless() {
        return;
    }
    let hub = Arc::downgrade(hub);
    let _ = std::thread::Builder::new()
        .name("link-local-use".into())
        .spawn(move || {
            let mut clock = None;
            let mut noticed = Instant::now();
            loop {
                let wanted = match hub.upgrade() {
                    Some(hub) => {
                        hub.policy() == ArbitrationPolicy::HostPriority && hub.has_viewers()
                    }
                    None => return,
                };
                if !wanted {
                    clock = None;
                    std::thread::sleep(Duration::from_secs(1));
                    continue;
                }
                let last_use = clock
                    .get_or_insert_with(ActivityClock::open)
                    .as_mut()
                    .and_then(|c| c.last_use(LOOK_EVERY));
                let Some(last_use) = last_use else {
                    clock = None;
                    std::thread::sleep(Duration::from_secs(5));
                    continue;
                };
                let Some(hub) = hub.upgrade() else { return };
                if last_use > noticed && is_local(last_use, hub.last_injection()) {
                    noticed = last_use;
                    hub.notify_host_activity();
                }
            }
        });
}

/// Whether `last_use` came from the person at the computer rather than from a viewer.
fn is_local(last_use: Instant, last_injection: Option<Instant>) -> bool {
    last_injection.is_none_or(|t| last_use > t + ECHO)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn injected_input_does_not_count_as_local_use() {
        let injected = Instant::now();
        let later = |ms| injected + Duration::from_millis(ms);
        assert!(!is_local(later(0), Some(injected)));
        assert!(!is_local(later(20), Some(injected)));
        assert!(is_local(later(200), Some(injected)));
        assert!(!is_local(injected, Some(later(1000))));
        assert!(is_local(injected, None));
    }
}
