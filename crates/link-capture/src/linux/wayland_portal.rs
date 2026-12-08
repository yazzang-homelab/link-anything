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
use crate::{CaptureError, CaptureStatus, RawFrame, ScreenCapturer};

const PORTAL_DEST: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const SCREENCAST_IFACE: &str = "org.freedesktop.portal.ScreenCast";
const REQUEST_IFACE: &str = "org.freedesktop.portal.Request";

struct PortalStream {
    display: DisplayInfo,
    receiver: PipeWireVideoReceiver,
    last_seq: u64,
}

/// Wayland `xdg-desktop-portal` ScreenCast + PipeWire multi-stream video capturer.
pub struct WaylandPortalCapturer {
    streams: Vec<PortalStream>,
}

impl WaylandPortalCapturer {
    pub fn connect() -> Result<Self, CaptureError> {
        let handle = std::thread::Builder::new()
            .name("link-portal-init".into())
            .spawn(
                move || -> Result<(OwnedFd, Vec<(u32, DisplayInfo)>), CaptureError> {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .map_err(|e| CaptureError::Other(e.to_string()))?;
                    rt.block_on(open_screencast_session())
                },
            )
            .map_err(|e| CaptureError::Other(e.to_string()))?;

        let (pw_fd, stream_infos) = handle
            .join()
            .map_err(|_| CaptureError::Other("portal setup thread panicked".into()))??;

        let mut streams = Vec::with_capacity(stream_infos.len());
        let mut last_err = None;
        for (node_id, display) in stream_infos {
            let cloned_fd = pw_fd.try_clone().map_err(CaptureError::Io)?;
            match PipeWireVideoReceiver::start(cloned_fd, node_id) {
                Ok(receiver) => streams.push(PortalStream {
                    display,
                    receiver,
                    last_seq: 0,
                }),
                Err(e) => {
                    tracing::warn!(node_id, "PipeWire stream start failed: {e}");
                    last_err = Some(e);
                }
            }
        }

        if streams.is_empty() {
            return Err(last_err.unwrap_or_else(|| {
                CaptureError::Unavailable("failed to start any PipeWire ScreenCast stream".into())
            }));
        }

        if !streams.iter().any(|s| s.display.primary) {
            streams[0].display.primary = true;
        }

        Ok(Self { streams })
    }
}

impl ScreenCapturer for WaylandPortalCapturer {
    fn displays(&self) -> Vec<DisplayInfo> {
        self.streams.iter().map(|s| s.display.clone()).collect()
    }

    fn capture_frame(&mut self, display_id: Option<&str>) -> Result<RawFrame, CaptureError> {
        let mut frame = RawFrame::default();
        self.capture_into(display_id, &mut frame)?;
        Ok(frame)
    }

    fn capture_into(
        &mut self,
        display_id: Option<&str>,
        out: &mut RawFrame,
    ) -> Result<CaptureStatus, CaptureError> {
        let idx = match display_id {
            Some(id) => self
                .streams
                .iter()
                .position(|s| s.display.id == id)
                .ok_or_else(|| CaptureError::InvalidDisplay(id.to_string()))?,
            None => self
                .streams
                .iter()
                .position(|s| s.display.primary)
                .unwrap_or(0),
        };

        let stream = &mut self.streams[idx];
        let status =
            stream
                .receiver
                .capture_into(&mut stream.last_seq, out, Duration::from_millis(500))?;
        if matches!(status, CaptureStatus::Captured { .. }) && out.width > 0 && out.height > 0 {
            stream.display.width = out.width;
            stream.display.height = out.height;
        }
        Ok(status)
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

async fn open_screencast_session() -> Result<(OwnedFd, Vec<(u32, DisplayInfo)>), CaptureError> {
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

    // 2. SelectSources (Monitor = 1, multiple = true, Embedded cursor = 2)
    let req_token_2 = format!("link_sc_select_{nonce}");
    let req_path_2 = format!("/org/freedesktop/portal/desktop/request/{unique}/{req_token_2}");
    let mut select_opts: HashMap<&str, Value<'_>> = HashMap::new();
    select_opts.insert("handle_token", Value::from(req_token_2.as_str()));
    select_opts.insert("types", Value::from(1u32));
    select_opts.insert("multiple", Value::from(true));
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

    let stream_infos = parse_portal_streams(&start_res)?;

    // 4. OpenPipeWireRemote
    let empty_opts: HashMap<&str, Value<'_>> = HashMap::new();
    let pw_fd: zbus::zvariant::OwnedFd = sc
        .call("OpenPipeWireRemote", &(session_obj, empty_opts))
        .await
        .map_err(|e| CaptureError::Unavailable(format!("OpenPipeWireRemote failed: {e}")))?;

    Ok((pw_fd.into(), stream_infos))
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

pub fn parse_portal_streams(
    results: &HashMap<String, OwnedValue>,
) -> Result<Vec<(u32, DisplayInfo)>, CaptureError> {
    let streams_val = results
        .get("streams")
        .ok_or_else(|| CaptureError::Unavailable("portal Start returned no streams".into()))?;

    let Value::Array(arr) = &**streams_val else {
        return Err(CaptureError::Unavailable(
            "portal Start streams is not an array".into(),
        ));
    };

    if arr.is_empty() {
        return Err(CaptureError::Unavailable(
            "portal returned empty stream list".into(),
        ));
    }

    let mut parsed = Vec::with_capacity(arr.len());
    let mut fallback_x = 0i32;

    for (idx, item) in arr.iter().enumerate() {
        let Value::Structure(st) = item else {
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
        let mut pos_opt: Option<(i32, i32)> = None;
        let mut label_opt: Option<String> = None;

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
            if let Ok(Some(Value::Structure(pos))) =
                dict.get::<_, Value<'_>>(&Value::from("position"))
            {
                let pos_fields = pos.fields();
                if let (Some(Value::I32(px)), Some(Value::I32(py))) =
                    (pos_fields.first(), pos_fields.get(1))
                {
                    pos_opt = Some((*px, *py));
                }
            }
            if let Ok(Some(Value::Str(s))) = dict.get::<_, Value<'_>>(&Value::from("id")) {
                let trimmed = s.as_str().trim();
                if !trimmed.is_empty() {
                    label_opt = Some(trimmed.to_string());
                }
            }
        }

        let (x, y) = match pos_opt {
            Some((px, py)) => {
                fallback_x = fallback_x.max(px.saturating_add(width as i32));
                (px, py)
            }
            None => {
                let x = fallback_x;
                fallback_x = fallback_x.saturating_add(width as i32);
                (x, 0)
            }
        };

        let name =
            label_opt.unwrap_or_else(|| format!("Wayland Display {} ({width}x{height})", idx + 1));

        parsed.push((
            node_id,
            DisplayInfo {
                id: format!("pw-{node_id}"),
                name,
                width,
                height,
                x,
                y,
                scale: 1.0,
                primary: idx == 0,
            },
        ));
    }

    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::zvariant::{Array, StructureBuilder};

    fn make_stream_entry<'a>(
        node_id: u32,
        id_label: Option<&'a str>,
        pos: Option<(i32, i32)>,
        size: Option<(i32, i32)>,
    ) -> Value<'a> {
        let mut dict: HashMap<&'a str, Value<'a>> = HashMap::new();
        if let Some(lbl) = id_label {
            dict.insert("id", Value::from(lbl));
        }
        if let Some((px, py)) = pos {
            let p_struct = StructureBuilder::new().add_field(px).add_field(py).build();
            dict.insert("position", Value::Structure(p_struct));
        }
        if let Some((w, h)) = size {
            let s_struct = StructureBuilder::new().add_field(w).add_field(h).build();
            dict.insert("size", Value::Structure(s_struct));
        }
        let st = StructureBuilder::new()
            .add_field(node_id)
            .add_field(dict)
            .build();
        Value::Structure(st)
    }

    #[test]
    fn parse_portal_streams_parses_multiple_with_explicit_and_fallback_positions() {
        let s0 = make_stream_entry(42, Some("DP-1"), Some((0, 0)), Some((1920, 1080)));
        let s1 = make_stream_entry(43, Some("HDMI-A-1"), Some((-1920, 0)), Some((1920, 1080)));
        let s2 = make_stream_entry(44, None, None, Some((1280, 720)));

        let sig = s0.value_signature().to_owned();
        let mut arr = Array::new(sig);
        arr.append(s0).unwrap();
        arr.append(s1).unwrap();
        arr.append(s2).unwrap();

        let mut results = HashMap::new();
        results.insert(
            "streams".to_string(),
            OwnedValue::try_from(Value::Array(arr)).unwrap(),
        );

        let parsed = parse_portal_streams(&results).expect("parse multi streams");
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].0, 42);
        assert_eq!(parsed[0].1.id, "pw-42");
        assert_eq!(parsed[0].1.name, "DP-1");
        assert_eq!((parsed[0].1.x, parsed[0].1.y), (0, 0));
        assert!(parsed[0].1.primary);

        assert_eq!(parsed[1].0, 43);
        assert_eq!(parsed[1].1.id, "pw-43");
        assert_eq!((parsed[1].1.x, parsed[1].1.y), (-1920, 0));
        assert!(!parsed[1].1.primary);

        assert_eq!(parsed[2].0, 44);
        assert_eq!(parsed[2].1.id, "pw-44");
        assert_eq!((parsed[2].1.x, parsed[2].1.y), (1920, 0));
        assert_eq!((parsed[2].1.width, parsed[2].1.height), (1280, 720));
    }

    #[test]
    fn parse_portal_streams_sequential_x_fallback_when_all_positions_omitted() {
        let s0 = make_stream_entry(10, None, None, Some((2560, 1440)));
        let s1 = make_stream_entry(11, None, None, Some((1920, 1080)));

        let sig = s0.value_signature().to_owned();
        let mut arr = Array::new(sig);
        arr.append(s0).unwrap();
        arr.append(s1).unwrap();

        let mut results = HashMap::new();
        results.insert(
            "streams".to_string(),
            OwnedValue::try_from(Value::Array(arr)).unwrap(),
        );

        let parsed = parse_portal_streams(&results).expect("parse streams");
        assert_eq!((parsed[0].1.x, parsed[0].1.y), (0, 0));
        assert_eq!((parsed[1].1.x, parsed[1].1.y), (2560, 0));
    }
}
