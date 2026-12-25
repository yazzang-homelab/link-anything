//! DXGI Desktop Duplication (`IDXGIOutputDuplication`) capture backend using `windows` 0.58.

use std::mem::{size_of, size_of_val};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use link_protocol::DisplayInfo;
use windows::core::Interface;
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Resource, ID3D11Texture2D,
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE,
    D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_MODE_ROTATION_ROTATE180, DXGI_MODE_ROTATION_ROTATE270,
    DXGI_MODE_ROTATION_ROTATE90, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory1, IDXGIOutput1, IDXGIOutputDuplication,
    IDXGIResource, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED,
    DXGI_ERROR_DEVICE_RESET, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
    DXGI_OUTDUPL_MOVE_RECT,
};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};

use super::{
    canonical_win_display_id, disambiguate_display_ids, enable_per_monitor_dpi_awareness,
    query_monitor_scale,
};
use crate::rotation::Rotation;
use crate::{CaptureError, CaptureStatus, DirtyRect, PixelFormat, RawFrame};

/// How long to wait before asking again for an output that Windows refused to duplicate.
const FIRST_PAUSE: Duration = Duration::from_millis(100);
const LONGEST_PAUSE: Duration = Duration::from_secs(5);

/// A new picture of an output. It has to be given back before the next one can come.
struct Picture<'a> {
    duplication: &'a IDXGIOutputDuplication,
    info: DXGI_OUTDUPL_FRAME_INFO,
    resource: Option<IDXGIResource>,
}

impl Drop for Picture<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = self.duplication.ReleaseFrame();
        }
    }
}

/// Waits until something is drawn. `None` if that did not happen, or if only the pointer moved.
fn next_picture(
    duplication: &IDXGIOutputDuplication,
    timeout: Duration,
    first: bool,
) -> windows::core::Result<Option<Picture<'_>>> {
    let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
    let mut resource = None;
    let timeout_ms = timeout.as_millis() as u32;
    match unsafe { duplication.AcquireNextFrame(timeout_ms, &mut info, &mut resource) } {
        Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(None),
        result => result?,
    }
    let picture = Picture {
        duplication,
        info,
        resource,
    };
    // Until something was drawn, the texture of a new duplication is black.
    let drawn = info.LastPresentTime != 0 || (info.AccumulatedFrames != 0 && !first);
    Ok(drawn.then_some(picture))
}

struct DxgiOutput {
    display: DisplayInfo,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    output1: IDXGIOutput1,
    duplication: Option<IDXGIOutputDuplication>,
    rotation: Rotation,
    /// When to ask for a duplication again, and how long to wait after the next failure.
    retry: (Instant, Duration),
    staging: Option<ID3D11Texture2D>,
    staging_desc: (u32, u32, DXGI_FORMAT),
    move_rects: Vec<DXGI_OUTDUPL_MOVE_RECT>,
    dirty_rects: Vec<RECT>,
    frame_seq: u64,
    /// Whether the caller has the picture, so that changes to it are enough.
    has_captured_once: bool,
    /// Whether the caller was sent to GDI for the first picture.
    gdi_helped: bool,
}

unsafe impl Send for DxgiOutput {}

impl DxgiOutput {
    /// Starts to receive the pictures of this output. They end when the desktop or its mode changes.
    fn duplicate(&mut self) -> Result<(), CaptureError> {
        // A process can have only one duplication per output, so the old one has to go first.
        self.duplication = None;
        let (not_before, pause) = self.retry;
        if Instant::now() < not_before {
            return Err(CaptureError::Unavailable(
                "DXGI duplication was refused a moment ago".into(),
            ));
        }
        match unsafe { self.output1.DuplicateOutput(&self.device) } {
            Ok(duplication) => {
                self.rotation = match unsafe { duplication.GetDesc() }.Rotation {
                    DXGI_MODE_ROTATION_ROTATE90 => Rotation::By90,
                    DXGI_MODE_ROTATION_ROTATE180 => Rotation::By180,
                    DXGI_MODE_ROTATION_ROTATE270 => Rotation::By270,
                    _ => Rotation::None,
                };
                self.duplication = Some(duplication);
                self.has_captured_once = false;
                self.gdi_helped = false;
                self.retry.1 = FIRST_PAUSE;
                Ok(())
            }
            Err(e) => {
                self.retry = (Instant::now() + pause, (pause * 2).min(LONGEST_PAUSE));
                Err(dxgi_error("DuplicateOutput", &e))
            }
        }
    }
}

/// `Lost` if the graphics device is gone. Everything has to be set up again then.
fn dxgi_error(what: &str, e: &windows::core::Error) -> CaptureError {
    let message = format!("DXGI {what} failed: {e}");
    match e.code() {
        DXGI_ERROR_DEVICE_REMOVED | DXGI_ERROR_DEVICE_RESET | DXGI_ERROR_DEVICE_HUNG => {
            CaptureError::Lost(message)
        }
        _ => CaptureError::Unavailable(message),
    }
}

/// `Lost` from [`Self::capture_into`] means that monitors or graphics devices changed, and that a new
/// one of these is needed. After `Unavailable`, the next attempt may succeed.
pub struct DxgiCapturer {
    factory: IDXGIFactory1,
    outputs: Vec<DxgiOutput>,
}

impl DxgiCapturer {
    pub fn connect() -> Result<Self, CaptureError> {
        enable_per_monitor_dpi_awareness();
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }
            .map_err(|e| CaptureError::Unavailable(format!("CreateDXGIFactory1 failed: {e}")))?;
        let outputs = Self::enumerate_outputs(&factory);
        if outputs.iter().all(|output| output.duplication.is_none()) {
            return Err(CaptureError::Unavailable(
                "no DXGI desktop output can be duplicated".into(),
            ));
        }
        Ok(Self { factory, outputs })
    }

    /// Whether the outputs are still those that were found when connecting.
    pub fn matches(&self, monitors: &[DisplayInfo]) -> bool {
        let place = |d: &DisplayInfo| (d.id.clone(), d.x, d.y, d.width, d.height);
        unsafe { self.factory.IsCurrent() }.as_bool()
            && monitors.len() == self.outputs.len()
            && monitors
                .iter()
                .all(|m| self.outputs.iter().any(|o| place(&o.display) == place(m)))
    }

    fn enumerate_outputs(factory: &IDXGIFactory1) -> Vec<DxgiOutput> {
        let mut outputs = Vec::new();
        let feature_levels = [
            D3D_FEATURE_LEVEL_11_0,
            D3D_FEATURE_LEVEL_10_1,
            D3D_FEATURE_LEVEL_10_0,
        ];

        let mut adapter_idx = 0u32;
        loop {
            let adapter = match unsafe { factory.EnumAdapters1(adapter_idx) } {
                Ok(a) => a,
                Err(_) => break,
            };
            adapter_idx += 1;

            let mut adapter_device: Option<(ID3D11Device, ID3D11DeviceContext)> = None;
            let mut output_idx = 0u32;
            loop {
                let output = match unsafe { adapter.EnumOutputs(output_idx) } {
                    Ok(o) => o,
                    Err(_) => break,
                };
                output_idx += 1;

                let desc = match unsafe { output.GetDesc() } {
                    Ok(d) => d,
                    Err(_) => continue,
                };
                if !desc.AttachedToDesktop.as_bool() {
                    continue;
                }

                // Lazily create ID3D11Device on its owning IDXGIAdapter (supports iGPU + dGPU).
                if adapter_device.is_none() {
                    let adapter_base: IDXGIAdapter = match adapter.cast() {
                        Ok(a) => a,
                        Err(_) => continue,
                    };
                    let mut dev = None;
                    let mut ctx = None;
                    let res = unsafe {
                        D3D11CreateDevice(
                            &adapter_base,
                            D3D_DRIVER_TYPE_UNKNOWN,
                            HMODULE::default(),
                            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                            Some(&feature_levels),
                            D3D11_SDK_VERSION,
                            Some(&mut dev),
                            None,
                            Some(&mut ctx),
                        )
                    };
                    if res.is_err() {
                        continue;
                    }
                    if let (Some(d), Some(c)) = (dev, ctx) {
                        adapter_device = Some((d, c));
                    } else {
                        continue;
                    }
                }
                let (device, context) = adapter_device.as_ref().expect("just created").clone();

                let output1: IDXGIOutput1 = match output.cast() {
                    Ok(o) => o,
                    Err(_) => continue,
                };

                let rc = desc.DesktopCoordinates;
                let width = (rc.right - rc.left).max(1) as u32;
                let height = (rc.bottom - rc.top).max(1) as u32;
                let name_len = desc
                    .DeviceName
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(desc.DeviceName.len());
                let device_name = String::from_utf16_lossy(&desc.DeviceName[..name_len]);

                let mut primary = rc.left == 0 && rc.top == 0;
                let mut mi = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if unsafe { GetMonitorInfoW(desc.Monitor, &mut mi) }.as_bool() {
                    primary = (mi.dwFlags & 1) != 0;
                }

                let idx = outputs.len();
                let id = canonical_win_display_id(&device_name, idx);
                let scale = query_monitor_scale(desc.Monitor);

                let mut output = DxgiOutput {
                    display: DisplayInfo {
                        id,
                        name: if device_name.is_empty() {
                            format!("Display {}", idx + 1)
                        } else {
                            device_name
                        },
                        width,
                        height,
                        x: rc.left,
                        y: rc.top,
                        scale,
                        primary,
                    },
                    device,
                    context,
                    output1,
                    duplication: None,
                    rotation: Rotation::None,
                    retry: (Instant::now(), FIRST_PAUSE),
                    staging: None,
                    staging_desc: (0, 0, DXGI_FORMAT(0)),
                    move_rects: Vec::new(),
                    dirty_rects: Vec::new(),
                    frame_seq: 0,
                    has_captured_once: false,
                    gdi_helped: false,
                };
                // If this one fails for now, it stays in the list and is tried again later.
                if let Err(e) = output.duplicate() {
                    tracing::debug!(
                        adapter_idx = adapter_idx - 1,
                        output_idx = output_idx - 1,
                        "{e}"
                    );
                }
                outputs.push(output);
            }
        }

        let mut infos: Vec<DisplayInfo> = outputs.iter().map(|o| o.display.clone()).collect();
        disambiguate_display_ids(&mut infos);
        for (o, info) in outputs.iter_mut().zip(infos) {
            o.display = info;
        }

        outputs
    }

    pub fn displays(&self) -> Vec<DisplayInfo> {
        self.outputs.iter().map(|o| o.display.clone()).collect()
    }

    pub fn capture_into(
        &mut self,
        display_id: Option<&str>,
        out: &mut RawFrame,
    ) -> Result<CaptureStatus, CaptureError> {
        self.capture_output(display_id, out).map_err(|e| match e {
            // The outputs are from before a monitor or its mode changed.
            CaptureError::Unavailable(why) if !unsafe { self.factory.IsCurrent() }.as_bool() => {
                CaptureError::Lost(why)
            }
            e => e,
        })
    }

    fn capture_output(
        &mut self,
        display_id: Option<&str>,
        out: &mut RawFrame,
    ) -> Result<CaptureStatus, CaptureError> {
        let multi_display = self.outputs.len() > 1;
        let target_idx = match display_id {
            Some(id) => self
                .outputs
                .iter()
                .position(|o| o.display.id == id)
                .ok_or_else(|| CaptureError::InvalidDisplay(id.to_string()))?,
            None => self
                .outputs
                .iter()
                .position(|o| o.display.primary)
                .unwrap_or(0),
        };

        let slot = &mut self.outputs[target_idx];
        let has_size = !out.data.is_empty()
            && out.width == slot.display.width
            && out.height == slot.display.height;
        let mut needs_initial = !slot.has_captured_once || slot.duplication.is_none() || !has_size;

        // When >1 display is active, do not wait, so that one idle display never starves another.
        // The very first picture gets a little more time before GDI has to help out.
        let mut deadline = Instant::now()
            + Duration::from_millis(if multi_display && !needs_initial {
                0
            } else if out.data.is_empty() {
                66
            } else {
                16
            });
        let mut access_lost = false;
        let picture = loop {
            if slot.duplication.is_none() {
                slot.duplicate()?;
                needs_initial = true;
            }
            let duplication = slot.duplication.as_ref().expect("just created");
            let left = deadline.saturating_duration_since(Instant::now());
            let err = match next_picture(duplication, left, needs_initial) {
                Ok(None) if needs_initial && Instant::now() < deadline => continue,
                Ok(picture) => break picture,
                Err(err) => err,
            };
            slot.duplication = None;
            if err.code() != DXGI_ERROR_ACCESS_LOST || access_lost {
                return Err(dxgi_error("AcquireNextFrame", &err));
            }
            if !unsafe { self.factory.IsCurrent() }.as_bool() {
                return Err(CaptureError::Lost("a monitor or its mode changed".into()));
            }
            access_lost = true;
            deadline = Instant::now() + Duration::from_millis(16);
        };
        let Some(picture) = picture else {
            if !needs_initial {
                return Ok(CaptureStatus::Unchanged);
            }
            if slot.gdi_helped && has_size {
                // GDI delivered the picture that was missing here, and nothing was drawn since.
                slot.has_captured_once = true;
                return Ok(CaptureStatus::Unchanged);
            }
            slot.gdi_helped = true;
            return Err(CaptureError::Unavailable("DXGI has no picture yet".into()));
        };

        if !read_changes(&picture, &mut slot.move_rects, &mut slot.dirty_rects) {
            needs_initial = true;
        }

        let res = picture.resource.as_ref().ok_or_else(|| {
            CaptureError::Unavailable("DXGI AcquireNextFrame returned no texture".into())
        })?;
        let tex: ID3D11Texture2D = res.cast().map_err(|e| {
            CaptureError::Unavailable(format!("DXGI resource cast to Texture2D failed: {e}"))
        })?;
        let mut tex_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            tex.GetDesc(&mut tex_desc);
        }

        let need_new_staging = slot.staging.is_none()
            || slot.staging_desc != (tex_desc.Width, tex_desc.Height, tex_desc.Format);
        if need_new_staging {
            let staging_desc = D3D11_TEXTURE2D_DESC {
                Width: tex_desc.Width,
                Height: tex_desc.Height,
                MipLevels: 1,
                ArraySize: 1,
                Format: tex_desc.Format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut staging_tex = None;
            unsafe {
                slot.device
                    .CreateTexture2D(&staging_desc, None, Some(&mut staging_tex))
            }
            .map_err(|e| dxgi_error("CreateTexture2D", &e))?;
            slot.staging = staging_tex;
            slot.staging_desc = (tex_desc.Width, tex_desc.Height, tex_desc.Format);
        }

        let staging = slot.staging.as_ref().expect("staging texture initialized");
        let dst_res: ID3D11Resource = staging
            .cast()
            .map_err(|e| CaptureError::Unavailable(format!("staging cast: {e}")))?;
        let src_res: ID3D11Resource = tex
            .cast()
            .map_err(|e| CaptureError::Unavailable(format!("source cast: {e}")))?;

        unsafe {
            slot.context.CopyResource(&dst_res, &src_res);
        }

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            slot.context
                .Map(&dst_res, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
        }
        .map_err(|e| dxgi_error("Map", &e))?;

        // The picture comes as the panel is wired. `frame_w` x `frame_h` is its size after turning it.
        let (tex_w, tex_h) = (tex_desc.Width.max(1), tex_desc.Height.max(1));
        let (frame_w, frame_h) = slot.rotation.size(tex_w, tex_h);
        out.data.resize(frame_w as usize * frame_h as usize * 4, 0);
        let stride = mapped.RowPitch as usize;
        if !mapped.pData.is_null() {
            // SAFETY: the texture has `tex_h` rows and stays mapped until `Unmap`.
            let pixels = unsafe {
                std::slice::from_raw_parts(
                    mapped.pData.cast::<u8>(),
                    stride * (tex_h as usize - 1) + tex_w as usize * 4,
                )
            };
            slot.rotation.copy(
                pixels,
                stride,
                tex_w as usize,
                tex_h as usize,
                &mut out.data,
            );
        }
        unsafe {
            slot.context.Unmap(&dst_res, 0);
        }

        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        out.width = frame_w;
        out.height = frame_h;
        out.stride = frame_w * 4;
        out.format = PixelFormat::Bgra;
        out.timestamp_ms = timestamp_ms;

        slot.display.width = frame_w;
        slot.display.height = frame_h;

        slot.frame_seq = slot.frame_seq.wrapping_add(1).max(1);
        slot.has_captured_once = true;

        let changed: Vec<DirtyRect> = slot
            .move_rects
            .iter()
            .flat_map(moved_parts)
            .chain(slot.dirty_rects.iter().copied())
            .filter_map(|rect| clamped_rect(rect, tex_w, tex_h))
            .map(|rect| slot.rotation.rect(rect, tex_w, tex_h))
            .collect();
        let reported_dirty = if changed.is_empty() || needs_initial {
            vec![DirtyRect {
                x: 0,
                y: 0,
                width: frame_w,
                height: frame_h,
            }]
        } else {
            changed
        };

        Ok(CaptureStatus::Captured {
            dirty_rects: reported_dirty,
            frame_seq: slot.frame_seq,
        })
    }
}

/// Reads which parts of the picture moved or changed. `false` if that is not known.
fn read_changes(
    picture: &Picture,
    moves: &mut Vec<DXGI_OUTDUPL_MOVE_RECT>,
    dirty: &mut Vec<RECT>,
) -> bool {
    let dup = picture.duplication;
    // The size is the sum of both lists.
    let bytes = picture.info.TotalMetadataBufferSize as usize;
    moves.clear();
    dirty.clear();
    if bytes == 0 {
        return true;
    }
    moves.resize(
        bytes.div_ceil(size_of::<DXGI_OUTDUPL_MOVE_RECT>()),
        DXGI_OUTDUPL_MOVE_RECT::default(),
    );
    dirty.resize(bytes.div_ceil(size_of::<RECT>()), RECT::default());
    let (mut move_bytes, mut dirty_bytes) = (0u32, 0u32);
    let read = unsafe {
        dup.GetFrameMoveRects(
            size_of_val(&moves[..]) as u32,
            moves.as_mut_ptr(),
            &mut move_bytes,
        )
        .and_then(|()| {
            dup.GetFrameDirtyRects(
                size_of_val(&dirty[..]) as u32,
                dirty.as_mut_ptr(),
                &mut dirty_bytes,
            )
        })
    };
    if read.is_err() {
        (move_bytes, dirty_bytes) = (0, 0);
    }
    moves.truncate(move_bytes as usize / size_of::<DXGI_OUTDUPL_MOVE_RECT>());
    dirty.truncate(dirty_bytes as usize / size_of::<RECT>());
    read.is_ok()
}

/// Where the moved part was, and where it is now.
fn moved_parts(moved: &DXGI_OUTDUPL_MOVE_RECT) -> [RECT; 2] {
    let to = moved.DestinationRect;
    let from = moved.SourcePoint;
    [
        RECT {
            left: from.x,
            top: from.y,
            right: from.x.saturating_add(to.right.saturating_sub(to.left)),
            bottom: from.y.saturating_add(to.bottom.saturating_sub(to.top)),
        },
        to,
    ]
}

fn clamped_rect(rc: RECT, width: u32, height: u32) -> Option<DirtyRect> {
    let x0 = rc.left.clamp(0, width as i32) as u32;
    let y0 = rc.top.clamp(0, height as i32) as u32;
    let x1 = rc.right.clamp(0, width as i32) as u32;
    let y1 = rc.bottom.clamp(0, height as i32) as u32;
    (x1 > x0 && y1 > y0).then(|| DirtyRect {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moved_windows_are_dirty_in_both_places() {
        let moved = DXGI_OUTDUPL_MOVE_RECT {
            SourcePoint: windows::Win32::Foundation::POINT { x: 10, y: 20 },
            DestinationRect: RECT {
                left: 1900,
                top: 50,
                right: 2000,
                bottom: 90,
            },
        };
        let parts: Vec<_> = moved_parts(&moved)
            .into_iter()
            .filter_map(|rect| clamped_rect(rect, 1920, 1080))
            .map(|r| (r.x, r.y, r.width, r.height))
            .collect();
        assert_eq!(parts, [(10, 20, 100, 40), (1900, 50, 20, 40)]);
        assert!(clamped_rect(RECT::default(), 1920, 1080).is_none());
    }
}
