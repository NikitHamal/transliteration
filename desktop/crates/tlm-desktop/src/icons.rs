//! Programmatically rendered 32x32 RGBA tray icons for ON, Preeti, Paused, OFF, and Error states.
//!
//! Avoids external image decoder dependencies to keep the single-binary footprint minimal.

use tray_icon::Icon;

pub const ICON_SIZE: u32 = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayState {
    On,
    OnPreeti,
    Paused,
    Off,
    Error,
}

/// Generates raw 32x32 RGBA pixels for the requested tray state.
pub fn render_rgba(state: TrayState) -> Vec<u8> {
    let size = ICON_SIZE as usize;
    let mut buf = vec![0u8; size * size * 4];

    let (bg, border, fg) = match state {
        // Active Nepali Unicode mode: Nepal crimson badge with crisp white Devanagari "न"
        TrayState::On => ([220, 20, 60, 255], [165, 14, 44, 255], [255, 255, 255, 255]),
        // Active Nepali Preeti mode: deep indigo badge with white "न" and amber-gold corner dot
        TrayState::OnPreeti => ([79, 70, 229, 255], [55, 48, 163, 255], [255, 255, 255, 255]),
        // Auto-paused (excluded app or password field): warm amber badge with white pause bars
        TrayState::Paused => ([217, 119, 6, 255], [161, 86, 4, 255], [255, 255, 255, 255]),
        // Inactive / manually OFF mode: slate gray badge with dimmed Devanagari "न"
        TrayState::Off => ([100, 110, 125, 215], [72, 80, 92, 235], [220, 224, 230, 220]),
        // Error state: amber-red warning badge with crisp white "!"
        TrayState::Error => ([217, 70, 20, 255], [160, 42, 8, 255], [255, 255, 255, 255]),
    };

    // Draw a rounded square badge with 2px margin and 7px corner radius.
    draw_rounded_rect(&mut buf, size, 1.0, 1.0, 30.0, 30.0, 7.0, bg, border);

    match state {
        TrayState::On | TrayState::OnPreeti | TrayState::Off => {
            // Draw Devanagari "न" (na):
            // 1. Top shirorekha (headline bar)
            fill_capsule(&mut buf, size, 7.0, 9.0, 25.0, 9.0, 1.4, fg);
            // 2. Right vertical stem (khadi pai)
            fill_capsule(&mut buf, size, 20.5, 9.0, 20.5, 24.0, 1.5, fg);
            // 3. Horizontal connecting bar from left loop to stem
            fill_capsule(&mut buf, size, 10.5, 15.5, 20.5, 15.5, 1.35, fg);
            // 4. Rounded left drop / loop of "न"
            fill_circle(&mut buf, size, 11.0, 17.8, 3.0, fg);
            fill_circle(&mut buf, size, 11.0, 17.8, 1.15, bg);

            if state == TrayState::OnPreeti {
                // Distinct gold indicator dot in the bottom-right corner for Preeti mode
                fill_circle(&mut buf, size, 25.0, 25.0, 4.6, border);
                fill_circle(&mut buf, size, 25.0, 25.0, 3.6, [251, 191, 36, 255]);
            }
        }
        TrayState::Paused => {
            // Two crisp vertical pause bars "||"
            fill_capsule(&mut buf, size, 12.0, 9.5, 12.0, 22.5, 2.2, fg);
            fill_capsule(&mut buf, size, 20.0, 9.5, 20.0, 22.5, 2.2, fg);
        }
        TrayState::Error => {
            // Bold exclamation mark "!"
            fill_capsule(&mut buf, size, 16.0, 8.0, 16.0, 18.0, 2.0, fg);
            fill_circle(&mut buf, size, 16.0, 23.5, 2.1, fg);
        }
    }

    buf
}

/// Builds a `tray_icon::Icon` for the given state.
pub fn build(state: TrayState) -> Result<Icon, tray_icon::BadIcon> {
    Icon::from_rgba(render_rgba(state), ICON_SIZE, ICON_SIZE)
}

fn blend_pixel(buf: &mut [u8], size: usize, x: usize, y: usize, color: [u8; 4], coverage: f32) {
    let a = (color[3] as f32 / 255.0) * coverage.clamp(0.0, 1.0);
    if a <= 0.0 {
        return;
    }
    let idx = (y * size + x) * 4;
    let dst_a = buf[idx + 3] as f32 / 255.0;
    let out_a = a + dst_a * (1.0 - a);
    if out_a <= 0.0 {
        return;
    }
    for c in 0..3 {
        let src_c = color[c] as f32;
        let dst_c = buf[idx + c] as f32;
        let out_c = (src_c * a + dst_c * dst_a * (1.0 - a)) / out_a;
        buf[idx + c] = out_c.round().clamp(0.0, 255.0) as u8;
    }
    buf[idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}

fn rounded_rect_sdf(px: f32, py: f32, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> f32 {
    let cx = (x0 + x1) * 0.5;
    let cy = (y0 + y1) * 0.5;
    let hx = (x1 - x0) * 0.5 - r;
    let hy = (y1 - y0) * 0.5 - r;
    let dx = (px - cx).abs() - hx;
    let dy = (py - cy).abs() - hy;
    let outside = (dx.max(0.0).powi(2) + dy.max(0.0).powi(2)).sqrt();
    let inside = dx.max(dy).min(0.0);
    outside + inside - r
}

#[allow(clippy::too_many_arguments)]
fn draw_rounded_rect(
    buf: &mut [u8],
    size: usize,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    r: f32,
    fill: [u8; 4],
    border: [u8; 4],
) {
    for y in 0..size {
        for x in 0..size {
            let d = rounded_rect_sdf(x as f32 + 0.5, y as f32 + 0.5, x0, y0, x1, y1, r);
            if d < 0.75 {
                let cov = (0.75 - d).clamp(0.0, 1.0);
                let color = if d > -1.2 { border } else { fill };
                blend_pixel(buf, size, x, y, color, cov);
            }
        }
    }
}

fn fill_capsule(
    buf: &mut [u8],
    size: usize,
    ax: f32,
    ay: f32,
    bx: f32,
    by: f32,
    radius: f32,
    color: [u8; 4],
) {
    let vx = bx - ax;
    let vy = by - ay;
    let len_sq = vx * vx + vy * vy;
    for y in 0..size {
        for x in 0..size {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let t = if len_sq > 0.0 {
                (((px - ax) * vx + (py - ay) * vy) / len_sq).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let cx = ax + t * vx;
            let cy = ay + t * vy;
            let dist = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt() - radius;
            if dist < 0.75 {
                let cov = (0.75 - dist).clamp(0.0, 1.0);
                blend_pixel(buf, size, x, y, color, cov);
            }
        }
    }
}

fn fill_circle(buf: &mut [u8], size: usize, cx: f32, cy: f32, radius: f32, color: [u8; 4]) {
    for y in 0..size {
        for x in 0..size {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let dist = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt() - radius;
            if dist < 0.75 {
                let cov = (0.75 - dist).clamp(0.0, 1.0);
                blend_pixel(buf, size, x, y, color, cov);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_distinct_valid_icons() {
        let states = [
            TrayState::On,
            TrayState::OnPreeti,
            TrayState::Paused,
            TrayState::Off,
            TrayState::Error,
        ];
        let expected_len = (ICON_SIZE * ICON_SIZE * 4) as usize;
        let rendered: Vec<(TrayState, Vec<u8>)> = states
            .iter()
            .map(|&s| {
                let px = render_rgba(s);
                assert_eq!(px.len(), expected_len, "unexpected buffer len for {s:?}");
                assert!(build(s).is_ok(), "build failed for {s:?}");
                (s, px)
            })
            .collect();

        for i in 0..rendered.len() {
            for j in (i + 1)..rendered.len() {
                assert_ne!(
                    rendered[i].1, rendered[j].1,
                    "icons for {:?} and {:?} must be visually distinct",
                    rendered[i].0, rendered[j].0
                );
            }
        }
    }
}
