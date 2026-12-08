//! Pure-Rust `zbus` D-Bus client for `org.freedesktop.portal.ScreenCast`
//! (and `org.freedesktop.portal.RemoteDesktop`).

use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures_util::StreamExt;
use link_protocol::DisplayInfo;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, Proxy};

use super::pipewire_dl::PipeWireVideoReceiver;
use crate::{CaptureError, RawFrame, ScreenCapturer};

const PORTAL_DEST: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const SCREENCAST_IFACE: &str = "org.freedesktop.portal.ScreenCast";
const REQUEST_IFACE: &str = "org.freedesktop.portal.Request";

/// Wayland `xdg-desktop-portal` ScreenCast + PipeWire video capturer.
pub struct WaylandPortalCapturer {
    displays: Vec<DisplayInfo>,
    receiver: PipeWireVideoReceiver,
}

impl WaylandPortalCapturer {
    pub fn connect() -> Result<Self, CaptureError> {
        let handle = std::thread::Builder::new()
            .name("link-portal-init".into())
            .spawn(
                move || -> Result<(OwnedFd, u32, Vec<DisplayInfo>), CaptureError> {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .map_err(|e| CaptureError::Other(e.to_string()))?;
                    rt.block_on(open_screencast_session())
                },
            )
            .map_err(|e| CaptureError::Other(e.to_string()))?;

        let (pw_fd, node_id, displays) = handle
            .join()
            .map_err(|_| CaptureError::Other("portal setup thread panicked".into()))??;

        let receiver = PipeWireVideoReceiver::start(pw_fd, node_id)?;
        Ok(Self { displays, receiver })
    }
}

impl ScreenCapturer for WaylandPortalCapturer {
    fn displays(&self) -> Vec<DisplayInfo> {
        self.displays.clone()
    }

    fn capture_frame(&mut self, _display_id: Option<&str>) -> Result<RawFrame, CaptureError> {
        self.receiver.next_frame(Duration::from_millis(500))
    }

    fn backend_name(&self) -> &'static str {
        "wayland-portal-pipewire"
    }
}

/// Checks whether `org.freedesktop.portal.ScreenCast` is exposed on the session D-Bus.
pub fn is_screencast_portal_available() -> bool {
    let Ok(handle) = std::thread::Builder::new()
        .name("link-portal-probe".into())
        .spawn(|| {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return false;
            };
            rt.block_on(async {
                let Ok(conn) = Connection::session().await else {
                    return false;
                };
                let Ok(proxy) = Proxy::new(&conn, PORTAL_DEST, PORTAL_PATH, SCREENCAST_IFACE).await
                else {
                    return false;
                };
                proxy.get_property::<u32>("version").await.is_ok()
            })
        })
    else {
        return false;
    };
    handle.join().unwrap_or(false)
}

async fn open_screencast_session() -> Result<(OwnedFd, u32, Vec<DisplayInfo>), CaptureError> {
    let conn = Connection::session()
        .await
        .map_err(|e| CaptureError::Unavailable(format!("session D-Bus unavailable: {e}")))?;
    let unique = conn
        .unique_name()
        .ok_or_else(|| CaptureError::Unavailable("missing D-Bus unique name".into()))?
        .as_str()
        .trim_start_matches(':')
        .replace('.', "_");

    let sc = Proxy::new(&conn, PORTAL_DEST, PORTAL_PATH, SCREENCAST_IFACE)
        .await
        .map_err(|e| CaptureError::Unavailable(format!("ScreenCast portal proxy failed: {e}")))?;

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(1);

    // 1. CreateSession
    let req_token_1 = format!("link_sc_create_{nonce}");
    let session_token = format!("link_session_{nonce}");
    let req_path_1 = format!("/org/freedesktop/portal/desktop/request/{unique}/{req_token_1}");
    let mut create_opts: HashMap<&str, Value<'_>> = HashMap::new();
    create_opts.insert("handle_token", Value::from(req_token_1.as_str()));
    create_opts.insert("session_handle_token", Value::from(session_token.as_str()));

    let (_, create_res) =
        portal_call(&conn, &sc, "CreateSession", (create_opts,), &req_path_1).await?;
    let session_handle = extract_string(&create_res, "session_handle").ok_or_else(|| {
        CaptureError::Unavailable("portal CreateSession omitted session_handle".into())
    })?;
    let session_obj = ObjectPath::try_from(session_handle.as_str())
        .map_err(|e| CaptureError::Other(e.to_string()))?;

    // 2. SelectSources (Monitor = 1, Embedded cursor = 2)
    let req_token_2 = format!("link_sc_select_{nonce}");
    let req_path_2 = format!("/org/freedesktop/portal/desktop/request/{unique}/{req_token_2}");
    let mut select_opts: HashMap<&str, Value<'_>> = HashMap::new();
    select_opts.insert("handle_token", Value::from(req_token_2.as_str()));
    select_opts.insert("types", Value::from(1u32));
    select_opts.insert("multiple", Value::from(false));
    select_opts.insert("cursor_mode", Value::from(2u32));

    let _ = portal_call(
        &conn,
        &sc,
        "SelectSources",
        (session_obj.clone(), select_opts),
        &req_path_2,
    )
    .await?;

    // 3. Start
    let req_token_3 = format!("link_sc_start_{nonce}");
    let req_path_3 = format!("/org/freedesktop/portal/desktop/request/{unique}/{req_token_3}");
    let mut start_opts: HashMap<&str, Value<'_>> = HashMap::new();
    start_opts.insert("handle_token", Value::from(req_token_3.as_str()));

    let (_, start_res) = portal_call(
        &conn,
        &sc,
        "Start",
        (session_obj.clone(), "", start_opts),
        &req_path_3,
    )
    .await?;

    let (node_id, width, height) = parse_portal_streams(&start_res)?;

    // 4. OpenPipeWireRemote
    let empty_opts: HashMap<&str, Value<'_>> = HashMap::new();
    let pw_fd: zbus::zvariant::OwnedFd = sc
        .call("OpenPipeWireRemote", &(session_obj, empty_opts))
        .await
        .map_err(|e| CaptureError::Unavailable(format!("OpenPipeWireRemote failed: {e}")))?;

    let displays = vec![DisplayInfo {
        id: format!("pw-{node_id}"),
        name: "Wayland ScreenCast".into(),
        width,
        height,
        x: 0,
        y: 0,
        scale: 1.0,
        primary: true,
    }];

    Ok((pw_fd.into(), node_id, displays))
}

async fn portal_call<B>(
    conn: &Connection,
    proxy: &Proxy<'_>,
    method: &str,
    body: B,
    predicted_req_path: &str,
) -> Result<(u32, HashMap<String, OwnedValue>), CaptureError>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    let req_proxy = Proxy::new(conn, PORTAL_DEST, predicted_req_path, REQUEST_IFACE)
        .await
        .map_err(|e| CaptureError::Unavailable(format!("portal request proxy failed: {e}")))?;
    let mut stream = req_proxy
        .receive_signal("Response")
        .await
        .map_err(|e| CaptureError::Unavailable(format!("portal Response subscribe failed: {e}")))?;

    let actual_path: OwnedObjectPath = proxy
        .call(method, &body)
        .await
        .map_err(|e| CaptureError::Unavailable(format!("portal {method} failed: {e}")))?;

    if actual_path.as_str() != predicted_req_path {
        let alt_proxy = Proxy::new(conn, PORTAL_DEST, actual_path.as_str(), REQUEST_IFACE)
            .await
            .map_err(|e| CaptureError::Other(e.to_string()))?;
        stream = alt_proxy
            .receive_signal("Response")
            .await
            .map_err(|e| CaptureError::Other(e.to_string()))?;
    }

    let msg = tokio::time::timeout(Duration::from_secs(30), stream.next())
        .await
        .map_err(|_| CaptureError::PermissionDenied(format!("portal {method} timed out")))?
        .ok_or_else(|| {
            CaptureError::Unavailable(format!("portal {method} signal stream closed"))
        })?;

    let (code, results): (u32, HashMap<String, OwnedValue>) = msg
        .body()
        .deserialize()
        .map_err(|e| CaptureError::Other(format!("portal response decode failed: {e}")))?;

    if code != 0 {
        return Err(CaptureError::PermissionDenied(format!(
            "portal {method} denied or cancelled (code {code})"
        )));
    }
    Ok((code, results))
}

fn extract_string(map: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    match map.get(key).map(|v| &**v) {
        Some(Value::Str(s)) => Some(s.as_str().to_string()),
        _ => None,
    }
}

fn parse_portal_streams(
    results: &HashMap<String, OwnedValue>,
) -> Result<(u32, u32, u32), CaptureError> {
    let streams_val = results
        .get("streams")
        .ok_or_else(|| CaptureError::Unavailable("portal Start returned no streams".into()))?;

    let Value::Array(arr) = &**streams_val else {
        return Err(CaptureError::Unavailable(
            "portal Start streams is not an array".into(),
        ));
    };

    let Some(first) = arr.first() else {
        return Err(CaptureError::Unavailable(
            "portal returned empty stream list".into(),
        ));
    };

    let Value::Structure(st) = first else {
        return Err(CaptureError::Unavailable(
            "portal stream element is not a struct".into(),
        ));
    };

    let fields = st.fields();
    let node_id = match fields.first() {
        Some(Value::U32(id)) => *id,
        _ => {
            return Err(CaptureError::Unavailable(
                "portal stream missing u32 node_id".into(),
            ))
        }
    };

    let mut width = 1280u32;
    let mut height = 720u32;
    if let Some(Value::Dict(dict)) = fields.get(1) {
        if let Ok(Some(Value::Structure(sz))) = dict.get::<_, Value<'_>>(&Value::from("size")) {
            let sz_fields = sz.fields();
            if let (Some(Value::I32(w)), Some(Value::I32(h))) =
                (sz_fields.first(), sz_fields.get(1))
            {
                width = (*w).max(1) as u32;
                height = (*h).max(1) as u32;
            }
        }
    }

    Ok((node_id, width, height))
}
