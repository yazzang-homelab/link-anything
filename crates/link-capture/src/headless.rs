use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use link_protocol::{DisplayInfo, InputEvent};

use crate::{
    CaptureError, ClipboardProvider, InputInjector, PixelFormat, RawFrame, ScreenCapturer,
};

/// Synthetic animated desktop capturer for headless Linux hosts and automated tests.
pub struct HeadlessCapturer {
    displays: Vec<DisplayInfo>,
    tick: u64,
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
        }
    }
}

impl ScreenCapturer for HeadlessCapturer {
    fn displays(&self) -> Vec<DisplayInfo> {
        self.displays.clone()
    }

    fn capture_frame(&mut self, display_id: Option<&str>) -> Result<RawFrame, CaptureError> {
        let disp = match display_id {
            Some(id) => self
                .displays
                .iter()
                .find(|d| d.id == id)
                .ok_or_else(|| CaptureError::InvalidDisplay(id.to_string()))?,
            None => &self.displays[0],
        };

        let w = disp.width;
        let h = disp.height;
        let stride = w * 4;
        let mut data = vec![0u8; (stride * h) as usize];
        self.tick = self.tick.wrapping_add(1);

        let bar_x = ((self.tick * 12) % w as u64) as u32;
        let accent = if disp.primary {
            (245u8, 130u8, 70u8)
        } else {
            (110u8, 210u8, 170u8)
        };

        for y in 0..h {
            let gy = ((y * 180) / h) as u8;
            let row_off = (y * stride) as usize;
            for x in 0..w {
                let gx = ((x * 200) / w) as u8;
                let off = row_off + (x * 4) as usize;

                // Animated horizontal scanner + subtle grid pattern
                let is_bar = x >= bar_x && x < bar_x + 24;
                let is_grid = (x % 80 == 0) || (y % 80 == 0);
                let (b, g, r) = if is_bar {
                    accent
                } else if is_grid {
                    (60, 68, 84)
                } else {
                    (
                        32u8.saturating_add(gx / 3),
                        28u8.saturating_add(gy / 4),
                        24u8.saturating_add(gx / 5),
                    )
                };

                data[off] = b;
                data[off + 1] = g;
                data[off + 2] = r;
                data[off + 3] = 255;
            }
        }

        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);

        Ok(RawFrame {
            width: w,
            height: h,
            stride,
            format: PixelFormat::Bgra,
            data,
            timestamp_ms,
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
