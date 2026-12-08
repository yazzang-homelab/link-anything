/// Generates the embedded 64x64 RGBA application icon matching `deploy/linux/link-anything.svg`
/// and `web/public/icon.svg` (`#0f172a` rounded backdrop + dual linked screens in
/// `#38bdf8 -> #6366f1 -> #a855f7` gradient).
pub fn app_icon_data() -> egui::IconData {
    const SIZE: usize = 64;
    const SUBSAMPLES: usize = 4;
    let mut rgba = Vec::with_capacity(SIZE * SIZE * 4);

    for py in 0..SIZE {
        for px in 0..SIZE {
            let mut acc_r = 0.0_f32;
            let mut acc_g = 0.0_f32;
            let mut acc_b = 0.0_f32;
            let mut acc_a = 0.0_f32;

            for sy in 0..SUBSAMPLES {
                for sx in 0..SUBSAMPLES {
                    let x = (px as f32 + (sx as f32 + 0.5) / SUBSAMPLES as f32) * 2.0;
                    let y = (py as f32 + (sy as f32 + 0.5) / SUBSAMPLES as f32) * 2.0;
                    let [r, g, b, a] = sample_svg_128(x, y);
                    acc_r += r * a;
                    acc_g += g * a;
                    acc_b += b * a;
                    acc_a += a;
                }
            }

            let inv = 1.0 / (SUBSAMPLES * SUBSAMPLES) as f32;
            let alpha = (acc_a * inv).clamp(0.0, 1.0);
            if alpha <= 0.001 {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                let r = ((acc_r * inv) / alpha).round().clamp(0.0, 255.0) as u8;
                let g = ((acc_g * inv) / alpha).round().clamp(0.0, 255.0) as u8;
                let b = ((acc_b * inv) / alpha).round().clamp(0.0, 255.0) as u8;
                let a = (alpha * 255.0).round().clamp(0.0, 255.0) as u8;
                rgba.extend_from_slice(&[r, g, b, a]);
            }
        }
    }

    egui::IconData {
        rgba,
        width: SIZE as u32,
        height: SIZE as u32,
    }
}

#[inline]
fn sd_round_rect(x: f32, y: f32, cx: f32, cy: f32, half_w: f32, half_h: f32, r: f32) -> f32 {
    let qx = (x - cx).abs() - (half_w - r);
    let qy = (y - cy).abs() - (half_h - r);
    let out_len = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    let inside = qx.max(qy).min(0.0);
    out_len + inside - r
}

#[inline]
fn gradient_color(x: f32, y: f32) -> [f32; 3] {
    // Linear gradient from (12, 12) to (116, 116)
    let dx = 104.0_f32;
    let dy = 104.0_f32;
    let t = (((x - 12.0) * dx + (y - 12.0) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    let c0 = [56.0_f32, 189.0, 248.0]; // #38bdf8
    let c1 = [99.0_f32, 102.0, 241.0]; // #6366f1
    let c2 = [168.0_f32, 85.0, 247.0]; // #a855f7
    if t < 0.5 {
        let k = t * 2.0;
        [
            c0[0] + (c1[0] - c0[0]) * k,
            c0[1] + (c1[1] - c0[1]) * k,
            c0[2] + (c1[2] - c0[2]) * k,
        ]
    } else {
        let k = (t - 0.5) * 2.0;
        [
            c1[0] + (c2[0] - c1[0]) * k,
            c1[1] + (c2[1] - c1[1]) * k,
            c1[2] + (c2[2] - c1[2]) * k,
        ]
    }
}

#[inline]
fn sample_svg_128(x: f32, y: f32) -> [f32; 4] {
    if sd_round_rect(x, y, 64.0, 64.0, 64.0, 64.0, 28.0) > 0.0 {
        return [0.0, 0.0, 0.0, 0.0];
    }

    // Backdrop: #0f172a
    let mut rgb = [15.0_f32, 23.0, 42.0];

    // First screen outline: x=20..78, y=28..72, rx=10, stroke-width=8
    let sd1 = sd_round_rect(x, y, 49.0, 50.0, 29.0, 22.0, 10.0).abs();
    if sd1 <= 4.0 {
        rgb = gradient_color(x, y);
    }

    // Second screen outline: x=50..108, y=56..100, rx=10, stroke-width=8
    let sd2 = sd_round_rect(x, y, 79.0, 78.0, 29.0, 22.0, 10.0).abs();
    if sd2 <= 4.0 {
        rgb = gradient_color(x, y);
    }

    // Center dots: (49, 50, r=5) in #38bdf8, (79, 78, r=5) in #a855f7
    let d1 = (x - 49.0).powi(2) + (y - 50.0).powi(2);
    if d1 <= 25.0 {
        rgb = [56.0, 189.0, 248.0];
    }
    let d2 = (x - 79.0).powi(2) + (y - 78.0).powi(2);
    if d2 <= 25.0 {
        rgb = [168.0, 85.0, 247.0];
    }

    [rgb[0], rgb[1], rgb[2], 1.0]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_data_is_64x64_rgba_with_rounded_corners_and_gradient_screens() {
        let icon = app_icon_data();
        assert_eq!(icon.width, 64);
        assert_eq!(icon.height, 64);
        assert_eq!(icon.rgba.len(), 64 * 64 * 4);

        // Outer corner (0, 0) should be transparent because of rx=28 rounded rect
        assert_eq!(icon.rgba[3], 0);

        // Center-top background pixel inside rounded rect (x=32, y=6 -> 128-space (64, 12)) should be #0f172a
        let bg_idx = (6 * 64 + 32) * 4;
        assert_eq!(&icon.rgba[bg_idx..bg_idx + 4], &[15, 23, 42, 255]);

        // First center dot around (49, 50) -> 64-space (24, 25) should be #38bdf8
        let dot1_idx = (25 * 64 + 24) * 4;
        assert_eq!(icon.rgba[dot1_idx + 3], 255);
        assert!(icon.rgba[dot1_idx + 2] > 200);

        // Second center dot around (79, 78) -> 64-space (39, 39) should be #a855f7
        let dot2_idx = (39 * 64 + 39) * 4;
        assert_eq!(icon.rgba[dot2_idx + 3], 255);
        assert!(icon.rgba[dot2_idx] > 140 && icon.rgba[dot2_idx + 2] > 200);
    }
}
