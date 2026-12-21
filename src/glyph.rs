//! The sunset glyph as a signed distance field, shared by the menu bar icon and the app icon.

/// Distance from (px, py) to a round-capped segment a–b of radius r (negative = inside).
fn capsule(px: f32, py: f32, (ax, ay): (f32, f32), (bx, by): (f32, f32), r: f32) -> f32 {
    let (dx, dy) = (bx - ax, by - ay);
    let t = (((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy).max(1e-6)).clamp(0.0, 1.0);
    (px - ax - t * dx).hypot(py - ay - t * dy) - r
}

/// Signed distance to the glyph: a setting sun with rays over two waves (36×36 canvas).
pub fn sunset(x: f32, y: f32) -> f32 {
    let (cx, cy) = (18.0, 21.0);
    // Half disc above the horizon.
    let mut d = ((x - cx).hypot(y - cy) - 7.5).max(y - (cy - 1.0));
    for deg in [180.0f32, 140.0, 90.0, 40.0, 0.0] {
        let (s, c) = deg.to_radians().sin_cos();
        let ray = capsule(x, y, (cx + c * 10.0, cy - s * 10.0), (cx + c * 13.2, cy - s * 13.2), 1.45);
        d = d.min(ray);
    }
    for (y0, phase) in [(25.5, 0.0), (31.0, std::f32::consts::PI)] {
        let pt = |i: u32| {
            let wx = 4.0 + i as f32 * 28.0 / 40.0;
            (wx, y0 + 1.4 * (0.55 * wx + phase).sin())
        };
        for i in 0..40 {
            d = d.min(capsule(x, y, pt(i), pt(i + 1), 1.45));
        }
    }
    d
}
