//! Renders the app icon: the menu bar sunset in cream on a warm gradient, in the macOS icon grid.
//!
//! `cargo run --example app_icon -- <size> <out.png>`; `scripts/make_icon.sh` builds the `.icns`.

#[path = "../src/glyph.rs"]
mod glyph;

/// Signed distance to a rounded rectangle centred at (c, c) with half-size h and corner radius r.
fn rounded_rect(x: f32, y: f32, c: f32, h: f32, r: f32) -> f32 {
    let (qx, qy) = ((x - c).abs() - h + r, (y - c).abs() - h + r);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

fn lerp(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// Straight (not premultiplied) RGBA for one sample at (u, v) in 0..1.
fn sample(u: f32, v: f32) -> [f32; 4] {
    // Apple's grid: an 824/1024 body with a ~185/1024 corner radius.
    let body = rounded_rect(u, v, 0.5, 412.0 / 1024.0, 185.0 / 1024.0);
    if body > 0.0 {
        return [0.0; 4];
    }
    let top = [1.0, 0.62, 0.25]; // amber
    let mid = [0.93, 0.33, 0.36]; // coral
    let bottom = [0.36, 0.20, 0.45]; // dusk violet
    let bg = if v < 0.5 { lerp(top, mid, v / 0.5) } else { lerp(mid, bottom, (v - 0.5) / 0.5) };
    // The glyph lives on a 36-unit canvas (ink at y≈6.4–33.9 after the menu bar's 2.1 shift);
    // scale it to ~62% of the icon and centre it.
    let scale = 36.0 / 0.62;
    let gx = (u - 0.5) * scale + 18.0;
    let gy = (v - 0.5) * scale + 18.0 + 2.1;
    if glyph::sunset(gx, gy) <= 0.0 {
        let cream = [1.0, 0.96, 0.88];
        return [cream[0], cream[1], cream[2], 1.0];
    }
    [bg[0], bg[1], bg[2], 1.0]
}

fn render(n: u32) -> Vec<u8> {
    const SS: u32 = 4;
    let mut out = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let mut acc = [0.0f32; 4];
            for sy in 0..SS {
                for sx in 0..SS {
                    let u = (x as f32 + (sx as f32 + 0.5) / SS as f32) / n as f32;
                    let v = (y as f32 + (sy as f32 + 0.5) / SS as f32) / n as f32;
                    let s = sample(u, v);
                    for i in 0..3 {
                        acc[i] += s[i] * s[3];
                    }
                    acc[3] += s[3];
                }
            }
            let a = acc[3] / (SS * SS) as f32;
            let px = |c: f32| if acc[3] > 0.0 { (c / acc[3] * 255.0).round() as u8 } else { 0 };
            out.extend_from_slice(&[px(acc[0]), px(acc[1]), px(acc[2]), (a * 255.0).round() as u8]);
        }
    }
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

fn chunk(png: &mut Vec<u8>, kind: &[u8], data: &[u8]) {
    png.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = png.len();
    png.extend_from_slice(kind);
    png.extend_from_slice(data);
    let crc = crc32(&png[start..]);
    png.extend_from_slice(&crc.to_be_bytes());
}

/// A minimal RGBA PNG with uncompressed (stored) deflate blocks; `sips` recompresses it later.
fn png(n: u32, rgba: &[u8]) -> Vec<u8> {
    let mut raw = Vec::with_capacity(rgba.len() + n as usize);
    for row in rgba.chunks(n as usize * 4) {
        raw.push(0); // filter: none
        raw.extend_from_slice(row);
    }
    let mut z = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65535).collect();
    for (i, block) in blocks.iter().enumerate() {
        z.push((i + 1 == blocks.len()) as u8);
        let len = block.len() as u16;
        z.extend_from_slice(&len.to_le_bytes());
        z.extend_from_slice(&(!len).to_le_bytes());
        z.extend_from_slice(block);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in &raw {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    z.extend_from_slice(&((b << 16) | a).to_be_bytes());

    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&n.to_be_bytes());
    ihdr.extend_from_slice(&n.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (Some(size), Some(path)) = (args.get(1).and_then(|s| s.parse().ok()), args.get(2)) else {
        eprintln!("usage: app_icon <size> <out.png>");
        std::process::exit(2);
    };
    std::fs::write(path, png(size, &render(size))).expect("write png");
}
