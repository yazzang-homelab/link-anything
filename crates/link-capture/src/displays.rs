use link_protocol::DisplayInfo;

/// Selects the target display by exact `id`, or falls back to the primary display (or first display).
pub fn select_display<'a>(
    displays: &'a [DisplayInfo],
    display_id: Option<&str>,
) -> Option<&'a DisplayInfo> {
    if let Some(id) = display_id {
        return displays.iter().find(|d| d.id == id);
    }
    displays
        .iter()
        .find(|d| d.primary)
        .or_else(|| displays.first())
}

/// Computes `(min_x, min_y, total_width, total_height)` spanning all monitors,
/// supporting negative virtual desktop coordinates.
pub fn virtual_bounds(displays: &[DisplayInfo]) -> (i32, i32, u32, u32) {
    if displays.is_empty() {
        return (0, 0, 0, 0);
    }
    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;

    for d in displays {
        let w = d.width.max(1) as i32;
        let h = d.height.max(1) as i32;
        min_x = min_x.min(d.x);
        min_y = min_y.min(d.y);
        max_x = max_x.max(d.x.saturating_add(w));
        max_y = max_y.max(d.y.saturating_add(h));
    }

    let total_w = max_x.saturating_sub(min_x).max(1) as u32;
    let total_h = max_y.saturating_sub(min_y).max(1) as u32;
    (min_x, min_y, total_w, total_h)
}

/// Maps normalized `(0.0..=1.0)` coordinates on `display_id` (falling back to primary display)
/// to absolute desktop pixel coordinates `(px, py)`.
pub fn map_normalized_to_desktop_px(
    displays: &[DisplayInfo],
    display_id: Option<&str>,
    nx: f64,
    ny: f64,
) -> (i32, i32) {
    let cx = if nx.is_finite() {
        nx.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let cy = if ny.is_finite() {
        ny.clamp(0.0, 1.0)
    } else {
        0.0
    };

    let disp = select_display(displays, display_id).or_else(|| select_display(displays, None));
    if let Some(d) = disp {
        let max_dx = d.width.saturating_sub(1) as f64;
        let max_dy = d.height.saturating_sub(1) as f64;
        let px = d.x + (cx * max_dx).round() as i32;
        let py = d.y + (cy * max_dy).round() as i32;
        (px, py)
    } else {
        ((cx * 1919.0).round() as i32, (cy * 1079.0).round() as i32)
    }
}

/// Maps normalized `(0.0..=1.0)` coordinates on `display_id` into `[0..=65535]`
/// over the full multi-monitor virtual desktop bounding box.
pub fn map_normalized_to_u16_virtual(
    displays: &[DisplayInfo],
    display_id: Option<&str>,
    nx: f64,
    ny: f64,
) -> (i32, i32) {
    let cx = if nx.is_finite() {
        nx.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let cy = if ny.is_finite() {
        ny.clamp(0.0, 1.0)
    } else {
        0.0
    };

    if displays.is_empty() {
        return (
            (cx * 65535.0).round().clamp(0.0, 65535.0) as i32,
            (cy * 65535.0).round().clamp(0.0, 65535.0) as i32,
        );
    }

    let (px, py) = map_normalized_to_desktop_px(displays, display_id, cx, cy);
    let (vx, vy, vw, vh) = virtual_bounds(displays);
    let ux = ((px - vx) as f64 * 65535.0 / (vw.saturating_sub(1).max(1) as f64))
        .round()
        .clamp(0.0, 65535.0) as i32;
    let uy = ((py - vy) as f64 * 65535.0 / (vh.saturating_sub(1).max(1) as f64))
        .round()
        .clamp(0.0, 65535.0) as i32;
    (ux, uy)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_displays() -> Vec<DisplayInfo> {
        vec![
            DisplayInfo {
                id: "left-1080p".into(),
                name: "Left Monitor".into(),
                width: 1920,
                height: 1080,
                x: -1920,
                y: 360,
                scale: 1.0,
                primary: false,
            },
            DisplayInfo {
                id: "main-4k".into(),
                name: "Primary 4K".into(),
                width: 3840,
                height: 2160,
                x: 0,
                y: 0,
                scale: 2.0,
                primary: true,
            },
            DisplayInfo {
                id: "top-1440p".into(),
                name: "Top Monitor".into(),
                width: 2560,
                height: 1440,
                x: 640,
                y: -1440,
                scale: 1.5,
                primary: false,
            },
        ]
    }

    #[test]
    fn select_display_prefers_exact_then_primary_then_first() {
        let ds = sample_displays();
        assert_eq!(
            select_display(&ds, Some("left-1080p")).map(|d| d.id.as_str()),
            Some("left-1080p")
        );
        assert!(select_display(&ds, Some("missing")).is_none());
        assert_eq!(
            select_display(&ds, None).map(|d| d.id.as_str()),
            Some("main-4k")
        );

        let no_primary = vec![
            DisplayInfo {
                primary: false,
                ..ds[0].clone()
            },
            DisplayInfo {
                primary: false,
                ..ds[1].clone()
            },
        ];
        assert_eq!(
            select_display(&no_primary, None).map(|d| d.id.as_str()),
            Some("left-1080p")
        );
        assert!(select_display(&[], None).is_none());
    }

    #[test]
    fn virtual_bounds_handles_negative_and_mixed_dpi_monitors() {
        let ds = sample_displays();
        // min_x = -1920, max_x = 3840 -> width = 5760
        // min_y = -1440, max_y = 2160 -> height = 3600
        assert_eq!(virtual_bounds(&ds), (-1920, -1440, 5760, 3600));
        assert_eq!(virtual_bounds(&[]), (0, 0, 0, 0));
    }

    #[test]
    fn map_normalized_to_desktop_px_handles_negative_offsets_and_clamping() {
        let ds = sample_displays();
        assert_eq!(
            map_normalized_to_desktop_px(&ds, Some("left-1080p"), 0.0, 0.0),
            (-1920, 360)
        );
        assert_eq!(
            map_normalized_to_desktop_px(&ds, Some("left-1080p"), 1.0, 1.0),
            (-1, 1439)
        );
        // None selects primary (main-4k at (0,0), 3840x2160)
        assert_eq!(
            map_normalized_to_desktop_px(&ds, None, 0.5, 0.5),
            (1920, 1080)
        );
        // Out-of-range coordinates clamp to [0, 1]
        assert_eq!(
            map_normalized_to_desktop_px(&ds, Some("main-4k"), -0.5, 1.8),
            (0, 2159)
        );
    }

    #[test]
    fn map_normalized_to_u16_virtual_maps_edges_and_multi_display_spans() {
        let ds = sample_displays();
        // Left-most edge of left monitor -> x = 0
        let (lx, _) = map_normalized_to_u16_virtual(&ds, Some("left-1080p"), 0.0, 0.0);
        assert_eq!(lx, 0);
        // Top-most edge of top monitor -> y = 0
        let (_, ty) = map_normalized_to_u16_virtual(&ds, Some("top-1440p"), 0.0, 0.0);
        assert_eq!(ty, 0);
        // Bottom-right corner of primary 4K (rightmost & bottommost) -> (65535, 65535)
        assert_eq!(
            map_normalized_to_u16_virtual(&ds, Some("main-4k"), 1.0, 1.0),
            (65535, 65535)
        );
        // Single monitor spans full 0..=65535
        let single = vec![ds[1].clone()];
        assert_eq!(
            map_normalized_to_u16_virtual(&single, None, 0.0, 0.0),
            (0, 0)
        );
        assert_eq!(
            map_normalized_to_u16_virtual(&single, None, 1.0, 1.0),
            (65535, 65535)
        );
    }
}
