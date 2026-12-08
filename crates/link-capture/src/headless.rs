use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use link_protocol::{DisplayInfo, InputEvent};

use crate::{
    CaptureError, CaptureStatus, ClipboardProvider, DirtyRect, InputInjector, PixelFormat,
    RawFrame, ScreenCapturer,
};

/// Synthetic animated desktop capturer for headless Linux hosts and automated tests.
pub struct HeadlessCapturer {
    displays: Vec<DisplayInfo>,
    tick: u64,
    frame_seq: u64,
    cached_bg: HashMap<String, Vec<u8>>,
    prev_bar_x: HashMap<String, u32>,
}

impl Default for HeadlessCapturer {
    fn default() -> Self {
        Self {
            displays: vec![
                DisplayInfo {
                    id: "headless-1".into(),
                    name: "Virtual Display 1 (1280x720)".into(),
                    width: 1280,
                    height: 720,
                    x: 0,
                    y: 0,
                    scale: 1.0,
                    primary: true,
                },
                DisplayInfo {
                    id: "headless-2".into(),
                    name: "Virtual Display 2 (1024x768)".into(),
                    width: 1024,
                    height: 768,
                    x: 1280,
                    y: 0,
                    scale: 1.0,
                    primary: false,
                },
            ],
            tick: 0,
            frame_seq: 0,
            cached_bg: HashMap::new(),
            prev_bar_x: HashMap::new(),
        }
    }
}

impl HeadlessCapturer {
    fn build_static_bg(disp: &DisplayInfo) -> Vec<u8> {
        let w = disp.width;
        let h = disp.height;
        let stride = w * 4;
        let mut bg = vec![0u8; (stride * h) as usize];
        let is_primary = disp.primary;

        for y in 0..h {
            let gy = ((y * 180) / h.max(1)) as u8;
            let row_off = (y * stride) as usize;
            let y_grid = y % 80 == 0;
            for x in 0..w {
                let gx = ((x * 200) / w.max(1)) as u8;
                let off = row_off + (x * 4) as usize;
                let is_grid = y_grid || (x % 80 == 0);
                let (b, g, r) = if is_grid {
                    if is_primary {
                        (60, 68, 84)
                    } else {
                        (58, 82, 74)
                    }
                } else if is_primary {
                    (
                        32u8.saturating_add(gx / 3),
                        28u8.saturating_add(gy / 4),
                        24u8.saturating_add(gx / 5),
                    )
                } else {
                    (
                        28u8.saturating_add(gy / 4),
                        34u8.saturating_add(gx / 3),
                        26u8.saturating_add(gx / 6),
                    )
                };
                bg[off] = b;
                bg[off + 1] = g;
                bg[off + 2] = r;
                bg[off + 3] = 255;
            }
        }
        bg
    }
}

impl ScreenCapturer for HeadlessCapturer {
    fn displays(&self) -> Vec<DisplayInfo> {
        self.displays.clone()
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
        let disp = match display_id {
            Some(id) => self
                .displays
                .iter()
                .find(|d| d.id == id)
                .cloned()
                .ok_or_else(|| CaptureError::InvalidDisplay(id.to_string()))?,
            None => crate::displays::select_display(&self.displays, None)
                .cloned()
                .ok_or_else(|| CaptureError::Unavailable("no headless displays".into()))?,
        };

        let w = disp.width;
        let h = disp.height;
        let stride = w * 4;
        let expected_len = (stride * h) as usize;

        if !self.cached_bg.contains_key(&disp.id) {
            self.cached_bg
                .insert(disp.id.clone(), Self::build_static_bg(&disp));
        }
        let bg = &self.cached_bg[&disp.id];

        self.tick = self.tick.wrapping_add(1);
        self.frame_seq = self.frame_seq.wrapping_add(1);

        let bar_x = ((self.tick * 12) % w.max(1) as u64) as u32;
        let bar_w = 24u32.min(w.saturating_sub(bar_x));
        let accent = if disp.primary {
            [245u8, 130u8, 70u8, 255u8]
        } else {
            [110u8, 210u8, 170u8, 255u8]
        };

        let can_patch_incremental = out.data.len() == expected_len
            && out.width == w
            && out.height == h
            && out.stride == stride
            && out.format == PixelFormat::Bgra
            && self.prev_bar_x.contains_key(&disp.id);

        let dirty_rects = if can_patch_incremental {
            let old_x = self.prev_bar_x[&disp.id];
            let old_w = 24u32.min(w.saturating_sub(old_x));
            // Restore old scanner bar columns from cached static background
            for y in 0..h as usize {
                let row_off = y * stride as usize;
                let s = row_off + (old_x as usize) * 4;
                let e = s + (old_w as usize) * 4;
                out.data[s..e].copy_from_slice(&bg[s..e]);
            }
            // Paint new scanner bar
            for y in 0..h as usize {
                let row_off = y * stride as usize;
                for dx in 0..bar_w as usize {
                    let off = row_off + (bar_x as usize + dx) * 4;
                    out.data[off..off + 4].copy_from_slice(&accent);
                }
            }
            vec![
                DirtyRect {
                    x: old_x,
                    y: 0,
                    width: old_w,
                    height: h,
                },
                DirtyRect {
                    x: bar_x,
                    y: 0,
                    width: bar_w,
                    height: h,
                },
            ]
        } else {
            out.data.resize(expected_len, 0);
            out.data.copy_from_slice(bg);
            for y in 0..h as usize {
                let row_off = y * stride as usize;
                for dx in 0..bar_w as usize {
                    let off = row_off + (bar_x as usize + dx) * 4;
                    out.data[off..off + 4].copy_from_slice(&accent);
                }
            }
            vec![DirtyRect {
                x: 0,
                y: 0,
                width: w,
                height: h,
            }]
        };

        self.prev_bar_x.insert(disp.id, bar_x);

        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        out.width = w;
        out.height = h;
        out.stride = stride;
        out.format = PixelFormat::Bgra;
        out.timestamp_ms = timestamp_ms;

        Ok(CaptureStatus::Captured {
            dirty_rects,
            frame_seq: self.frame_seq,
        })
    }

    fn backend_name(&self) -> &'static str {
        "headless"
    }
}

/// Records injected input events in memory for headless operation and integration testing.
#[derive(Clone, Default)]
pub struct MockInputInjector {
    pub events: Arc<Mutex<Vec<InputEvent>>>,
}

impl InputInjector for MockInputInjector {
    fn inject(&mut self, event: &InputEvent) -> Result<(), CaptureError> {
        if let Ok(mut guard) = self.events.lock() {
            guard.push(event.clone());
            if guard.len() > 2048 {
                guard.drain(0..1024);
            }
        }
        Ok(())
    }

    fn backend_name(&self) -> &'static str {
        "mock"
    }
}

/// Simple thread-safe in-memory clipboard fallback.
#[derive(Clone, Default)]
pub struct MemoryClipboard {
    text: Arc<Mutex<String>>,
}

impl ClipboardProvider for MemoryClipboard {
    fn get_text(&self) -> Result<String, CaptureError> {
        Ok(self.text.lock().map(|g| g.clone()).unwrap_or_default())
    }

    fn set_text(&self, text: &str) -> Result<(), CaptureError> {
        if let Ok(mut g) = self.text.lock() {
            *g = text.to_string();
        }
        Ok(())
    }

    fn backend_name(&self) -> &'static str {
        "memory"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headless_supports_multi_display_and_incremental_capture_into() {
        let mut cap = HeadlessCapturer::default();
        let displays = cap.displays();
        assert_eq!(displays.len(), 2);
        assert_eq!(displays[0].id, "headless-1");
        assert!(displays[0].primary);
        assert_eq!(displays[1].id, "headless-2");
        assert!(!displays[1].primary);

        let mut frame = RawFrame::default();
        let st1 = cap.capture_into(Some("headless-1"), &mut frame).unwrap();
        assert!(matches!(st1, CaptureStatus::Captured { frame_seq: 1, .. }));
        assert_eq!((frame.width, frame.height), (1280, 720));

        let st2 = cap.capture_into(Some("headless-1"), &mut frame).unwrap();
        match st2 {
            CaptureStatus::Captured {
                dirty_rects,
                frame_seq,
            } => {
                assert_eq!(frame_seq, 2);
                assert_eq!(dirty_rects.len(), 2);
            }
            CaptureStatus::Unchanged => panic!("expected animated bar update"),
        }

        let f2 = cap.capture_frame(Some("headless-2")).unwrap();
        assert_eq!((f2.width, f2.height), (1024, 768));
        assert_ne!(&frame.data[..16], &f2.data[..16]);

        assert!(matches!(
            cap.capture_frame(Some("nonexistent")),
            Err(CaptureError::InvalidDisplay(_))
        ));
    }
}
