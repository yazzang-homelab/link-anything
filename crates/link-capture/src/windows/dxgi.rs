//! DXGI Desktop Duplication (`IDXGIOutputDuplication`) capture backend using `windows` 0.58.

use std::mem::size_of;
use std::ptr::copy_nonoverlapping;
use std::time::{SystemTime, UNIX_EPOCH};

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
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory1, IDXGIOutput1, IDXGIOutputDuplication,
    DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
    DXGI_OUTDUPL_MOVE_RECT,
};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITORINFO};

use super::{
    canonical_win_display_id, disambiguate_display_ids, enable_per_monitor_dpi_awareness,
    query_monitor_scale,
};
use crate::{CaptureError, CaptureStatus, DirtyRect, PixelFormat, RawFrame};

struct FrameReleaseGuard<'a>(&'a IDXGIOutputDuplication);

impl Drop for FrameReleaseGuard<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.ReleaseFrame();
        }
    }
}

struct DxgiOutput {
    display: DisplayInfo,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    output1: IDXGIOutput1,
    duplication: Option<IDXGIOutputDuplication>,
    staging: Option<ID3D11Texture2D>,
    staging_desc: (u32, u32, DXGI_FORMAT),
    meta_buf: Vec<u8>,
    frame_seq: u64,
    has_captured_once: bool,
}

unsafe impl Send for DxgiOutput {}

pub struct DxgiCapturer {
    outputs: Vec<DxgiOutput>,
}

impl DxgiCapturer {
    pub fn connect() -> Result<Self, CaptureError> {
        enable_per_monitor_dpi_awareness();
        let outputs = Self::enumerate_outputs()?;
        if outputs.is_empty() {
            return Err(CaptureError::Unavailable(
                "no attached DXGI desktop outputs found".into(),
            ));
        }
        Ok(Self { outputs })
    }

    fn enumerate_outputs() -> Result<Vec<DxgiOutput>, CaptureError> {
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1() }
            .map_err(|e| CaptureError::Unavailable(format!("CreateDXGIFactory1 failed: {e}")))?;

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

                let duplication = match unsafe { output1.DuplicateOutput(&device) } {
                    Ok(dup) => dup,
                    Err(e) => {
                        tracing::debug!(
                            adapter_idx = adapter_idx - 1,
                            output_idx = output_idx - 1,
                            "DXGI DuplicateOutput failed: {e}"
                        );
                        continue;
                    }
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

                outputs.push(DxgiOutput {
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
                    duplication: Some(duplication),
                    staging: None,
                    staging_desc: (0, 0, DXGI_FORMAT(0)),
                    meta_buf: Vec::new(),
                    frame_seq: 0,
                    has_captured_once: false,
                });
            }
        }

        let mut infos: Vec<DisplayInfo> = outputs.iter().map(|o| o.display.clone()).collect();
        disambiguate_display_ids(&mut infos);
        for (o, info) in outputs.iter_mut().zip(infos) {
            o.display = info;
        }

        Ok(outputs)
    }

    pub fn displays(&self) -> Vec<DisplayInfo> {
        self.outputs.iter().map(|o| o.display.clone()).collect()
    }

    pub fn refresh_displays(&mut self) -> Vec<DisplayInfo> {
        if let Ok(new_outputs) = Self::enumerate_outputs() {
            if !new_outputs.is_empty() {
                self.outputs = new_outputs;
            }
        }
        self.displays()
    }

    pub fn capture_into(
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
        let needs_initial = !slot.has_captured_once
            || out.data.is_empty()
            || out.width != slot.display.width
            || out.height != slot.display.height;

        // When >1 display is active, use non-blocking AcquireNextFrame(0) so one idle display
        // never starves another active display.
        let timeout_ms = if multi_display && !needs_initial {
            0
        } else {
            16
        };

        if slot.duplication.is_none() {
            let dup = unsafe { slot.output1.DuplicateOutput(&slot.device) }.map_err(|e| {
                CaptureError::Unavailable(format!("DXGI DuplicateOutput recreate failed: {e}"))
            })?;
            slot.duplication = Some(dup);
        }

        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource = None;

        let acquire_res = {
            let dup = slot.duplication.as_ref().expect("duplication present");
            unsafe { dup.AcquireNextFrame(timeout_ms, &mut frame_info, &mut resource) }
        };

        if let Err(err) = acquire_res {
            if err.code() == DXGI_ERROR_WAIT_TIMEOUT {
                if !needs_initial {
                    return Ok(CaptureStatus::Unchanged);
                }
                // Static screen with a valid cached frame of matching dimensions: stay on DXGI
                // instead of falling back to slow GDI.
                if !out.data.is_empty()
                    && out.width == slot.display.width
                    && out.height == slot.display.height
                {
                    slot.has_captured_once = true;
                    return Ok(CaptureStatus::Unchanged);
                }
                // Truly empty initial buffer: give DXGI one slightly longer 50ms chance before
                // letting GDI seed the very first frame.
                let dup_ref = slot.duplication.as_ref().expect("duplication present");
                if unsafe { dup_ref.AcquireNextFrame(50, &mut frame_info, &mut resource) }.is_err()
                {
                    return Err(CaptureError::Unavailable(
                        "DXGI initial frame wait timeout".into(),
                    ));
                }
            } else if err.code() == DXGI_ERROR_ACCESS_LOST {
                slot.duplication = None;
                let dup = unsafe { slot.output1.DuplicateOutput(&slot.device) }.map_err(|e| {
                    CaptureError::Unavailable(format!("DXGI access lost recreate failed: {e}"))
                })?;
                slot.duplication = Some(dup);
                let dup_ref = slot.duplication.as_ref().expect("duplication present");
                unsafe { dup_ref.AcquireNextFrame(16, &mut frame_info, &mut resource) }.map_err(
                    |e| {
                        CaptureError::Unavailable(format!(
                            "DXGI AcquireNextFrame retry failed: {e}"
                        ))
                    },
                )?;
            } else {
                return Err(CaptureError::Unavailable(format!(
                    "DXGI AcquireNextFrame failed: {err}"
                )));
            }
        }

        let dup_ref = slot.duplication.as_ref().expect("duplication present");
        let _release_guard = FrameReleaseGuard(dup_ref);

        let w = slot.display.width;
        let h = slot.display.height;
        let dirty_rects = Self::collect_dirty_rects(dup_ref, &frame_info, &mut slot.meta_buf, w, h);

        if frame_info.LastPresentTime == 0 && dirty_rects.is_empty() && !needs_initial {
            return Ok(CaptureStatus::Unchanged);
        }

        let Some(res) = resource else {
            if !needs_initial {
                return Ok(CaptureStatus::Unchanged);
            }
            return Err(CaptureError::Unavailable(
                "DXGI AcquireNextFrame returned null resource".into(),
            ));
        };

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
            .map_err(|e| CaptureError::Unavailable(format!("CreateTexture2D staging: {e}")))?;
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
        .map_err(|e| CaptureError::Unavailable(format!("D3D11 Map staging failed: {e}")))?;

        let frame_w = tex_desc.Width.max(1);
        let frame_h = tex_desc.Height.max(1);
        let row_bytes = (frame_w * 4) as usize;
        let total_bytes = row_bytes * (frame_h as usize);
        out.data.resize(total_bytes, 0);

        let src_pitch = mapped.RowPitch as usize;
        let src_base = mapped.pData.cast::<u8>();
        if !src_base.is_null() && src_pitch >= row_bytes {
            unsafe {
                if src_pitch == row_bytes {
                    copy_nonoverlapping(src_base, out.data.as_mut_ptr(), total_bytes);
                } else {
                    for y in 0..frame_h as usize {
                        copy_nonoverlapping(
                            src_base.add(y * src_pitch),
                            out.data.as_mut_ptr().add(y * row_bytes),
                            row_bytes,
                        );
                    }
                }
            }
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

        if slot.display.width != frame_w || slot.display.height != frame_h {
            slot.display.width = frame_w;
            slot.display.height = frame_h;
        }
        if let Ok(desc) = unsafe { slot.output1.GetDesc() } {
            let rc = desc.DesktopCoordinates;
            slot.display.x = rc.left;
            slot.display.y = rc.top;
            let dw = (rc.right - rc.left).max(1) as u32;
            let dh = (rc.bottom - rc.top).max(1) as u32;
            if dw == frame_w && dh == frame_h {
                slot.display.width = dw;
                slot.display.height = dh;
            }
        }

        slot.frame_seq = slot.frame_seq.wrapping_add(1).max(1);
        slot.has_captured_once = true;

        let reported_dirty = if dirty_rects.is_empty() || needs_initial {
            vec![DirtyRect {
                x: 0,
                y: 0,
                width: frame_w,
                height: frame_h,
            }]
        } else {
            dirty_rects
        };

        Ok(CaptureStatus::Captured {
            dirty_rects: reported_dirty,
            frame_seq: slot.frame_seq,
        })
    }

    fn collect_dirty_rects(
        dup: &IDXGIOutputDuplication,
        frame_info: &DXGI_OUTDUPL_FRAME_INFO,
        meta_buf: &mut Vec<u8>,
        fb_w: u32,
        fb_h: u32,
    ) -> Vec<DirtyRect> {
        let mut rects = Vec::new();
        let meta_size = frame_info.TotalMetadataBufferSize as usize;
        if meta_size == 0 {
            return rects;
        }
        if meta_buf.len() < meta_size {
            meta_buf.resize(meta_size, 0);
        }

        let mut move_bytes = 0u32;
        let move_cap = meta_size as u32;
        if unsafe {
            dup.GetFrameMoveRects(
                move_cap,
                meta_buf.as_mut_ptr().cast::<DXGI_OUTDUPL_MOVE_RECT>(),
                &mut move_bytes,
            )
        }
        .is_ok()
        {
            let count = (move_bytes as usize) / size_of::<DXGI_OUTDUPL_MOVE_RECT>();
            let moves = unsafe {
                std::slice::from_raw_parts(
                    meta_buf.as_ptr().cast::<DXGI_OUTDUPL_MOVE_RECT>(),
                    count,
                )
            };
            for mv in moves {
                let dst = mv.DestinationRect;
                let mw = (dst.right - dst.left).max(0) as u32;
                let mh = (dst.bottom - dst.top).max(0) as u32;
                if mw > 0 && mh > 0 {
                    // Mark both source and destination regions dirty so moving windows stay intact.
                    let src_rect = RECT {
                        left: mv.SourcePoint.x,
                        top: mv.SourcePoint.y,
                        right: mv.SourcePoint.x.saturating_add(mw as i32),
                        bottom: mv.SourcePoint.y.saturating_add(mh as i32),
                    };
                    push_clamped_rect(&mut rects, src_rect, fb_w, fb_h);
                    push_clamped_rect(&mut rects, dst, fb_w, fb_h);
                }
            }
        }

        let offset = (move_bytes as usize).min(meta_size);
        let rem_bytes = meta_size - offset;
        if rem_bytes >= size_of::<RECT>() {
            let mut dirty_bytes = 0u32;
            let dirty_ptr = unsafe { meta_buf.as_mut_ptr().add(offset).cast::<RECT>() };
            if unsafe { dup.GetFrameDirtyRects(rem_bytes as u32, dirty_ptr, &mut dirty_bytes) }
                .is_ok()
            {
                let count = (dirty_bytes as usize) / size_of::<RECT>();
                let raw_rects = unsafe { std::slice::from_raw_parts(dirty_ptr, count) };
                for &rc in raw_rects {
                    push_clamped_rect(&mut rects, rc, fb_w, fb_h);
                }
            }
        }

        rects
    }
}

fn push_clamped_rect(out: &mut Vec<DirtyRect>, rc: RECT, fb_w: u32, fb_h: u32) {
    let x0 = rc.left.clamp(0, fb_w as i32) as u32;
    let y0 = rc.top.clamp(0, fb_h as i32) as u32;
    let x1 = rc.right.clamp(0, fb_w as i32) as u32;
    let y1 = rc.bottom.clamp(0, fb_h as i32) as u32;
    if x1 > x0 && y1 > y0 {
        out.push(DirtyRect {
            x: x0,
            y: y0,
            width: x1 - x0,
            height: y1 - y0,
        });
    }
}
