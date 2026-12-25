//! Keeps this computer awake while a device watches its screen or moves files.
//!
//! None of that counts as use for the computer itself, so it would lock its screen in the middle of a
//! film or go to sleep during a long upload.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::Response;
use futures_util::StreamExt;
use link_capture::keep_awake::KeepAwake;

use crate::rtc::RemoteHub;

const LOOK_EVERY: Duration = Duration::from_secs(2);

/// Counts file transfers that are under way.
#[derive(Clone, Default)]
pub struct Transfers(Arc<AtomicUsize>);

struct Running(Arc<AtomicUsize>);

impl Transfers {
    fn start(&self) -> Running {
        self.0.fetch_add(1, Ordering::Relaxed);
        Running(Arc::clone(&self.0))
    }

    fn any(&self) -> bool {
        self.0.load(Ordering::Relaxed) > 0
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Counts a request as a transfer until its whole answer has been sent.
pub async fn count_transfer(
    State(transfers): State<Transfers>,
    request: Request,
    next: Next,
) -> Response {
    let running = transfers.start();
    next.run(request).await.map(|body| {
        Body::from_stream(body.into_data_stream().map(move |chunk| {
            let _still = &running;
            chunk
        }))
    })
}

/// Looks after this computer for as long as `hub` exists.
pub fn watch(hub: &Arc<RemoteHub>, transfers: Transfers) {
    if hub.is_headless() {
        return;
    }
    let hub = Arc::downgrade(hub);
    let _ = std::thread::Builder::new()
        .name("link-stay-awake".into())
        .spawn(move || {
            // Asked for once per use, also when the system does not take the request.
            let mut request = None;
            while let Some(hub) = hub.upgrade() {
                if hub.has_viewers() || transfers.any() {
                    request.get_or_insert_with(|| {
                        KeepAwake::start("This computer is being used remotely")
                    });
                } else {
                    request = None;
                }
                drop(hub);
                std::thread::sleep(LOOK_EVERY);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::middleware::from_fn_with_state;
    use axum::routing::get;
    use axum::Router;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    #[tokio::test]
    async fn a_download_counts_until_its_last_byte() {
        let transfers = Transfers::default();
        let app = Router::new()
            .route("/film", get(|| async { "a film" }))
            .route_layer(from_fn_with_state(transfers.clone(), count_transfer));
        let ask = || Request::get("/film").body(Body::empty()).unwrap();

        let response = app.clone().oneshot(ask()).await.unwrap();
        assert!(transfers.any());
        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(body, "a film");
        assert!(!transfers.any());

        let given_up = app.oneshot(ask()).await.unwrap();
        assert!(transfers.any());
        drop(given_up);
        assert!(!transfers.any());
    }
}
