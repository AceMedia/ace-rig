//! Tray artwork drawn in code: the glyph (with glitch frames) and the small usage charts.

pub const SIZE: usize = 32;

pub const CHARCOAL: [u8; 3] = [0x1a, 0x1b, 0x1e];
pub const INK: [u8; 3] = [0xee, 0xee, 0xf0];
pub const MUTED: [u8; 3] = [0xa9, 0xaa, 0xb2];

fn put(buf: &mut [u8], x: i32, y: i32, c: [u8; 3], a: u8) {
    if x < 0 || y < 0 || x >= SIZE as i32 || y >= SIZE as i32 {
        return;
    }
    let i = (y as usize * SIZE + x as usize) * 4;
    buf[i] = c[0];
    buf[i + 1] = c[1];
    buf[i + 2] = c[2];
    buf[i + 3] = a;
}

/// Stand-in glyph used until the real artwork is supplied as glyph.png: a pixel "A" on a
/// charcoal tile with an accent underline.
pub fn standin(accent: [u8; 3]) -> Vec<u8> {
    let mut b = vec![0u8; SIZE * SIZE * 4];
    for y in 1..31 {
        for x in 1..31 {
            let corner = (x < 3 || x > 28) && (y < 3 || y > 28);
            if !corner {
                put(&mut b, x, y, CHARCOAL, 255);
            }
        }
    }
    const A: [&str; 7] = ["..###..", ".#...#.", "#.....#", "#.....#", "#######", "#.....#", "#.....#"];
    for (r, row) in A.iter().enumerate() {
        for (c, ch) in row.chars().enumerate() {
            if ch == '#' {
                for dy in 0..3 {
                    for dx in 0..3 {
                        put(&mut b, 5 + c as i32 * 3 + dx, 4 + r as i32 * 3 + dy, INK, 255);
                    }
                }
            }
        }
    }
    for x in 5..26 {
        put(&mut b, x, 27, accent, 255);
        put(&mut b, x, 28, accent, 255);
    }
    b
}

/// Box-downsample any RGBA image to the 32 px tray size.
pub fn fit(rgba: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; SIZE * SIZE * 4];
    if w == 0 || h == 0 || rgba.len() < w * h * 4 {
        return out;
    }
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (x0, x1) = (x * w / SIZE, ((x + 1) * w / SIZE).max(x * w / SIZE + 1).min(w));
            let (y0, y1) = (y * h / SIZE, ((y + 1) * h / SIZE).max(y * h / SIZE + 1).min(h));
            let mut acc = [0u32; 4];
            let mut n = 0u32;
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let i = (sy * w + sx) * 4;
                    let a = rgba[i + 3] as u32;
                    acc[0] += rgba[i] as u32 * a;
                    acc[1] += rgba[i + 1] as u32 * a;
                    acc[2] += rgba[i + 2] as u32 * a;
                    acc[3] += a;
                    n += 1;
                }
            }
            let o = (y * SIZE + x) * 4;
            if acc[3] > 0 {
                out[o] = (acc[0] / acc[3]) as u8;
                out[o + 1] = (acc[1] / acc[3]) as u8;
                out[o + 2] = (acc[2] / acc[3]) as u8;
                out[o + 3] = (acc[3] / n.max(1)) as u8;
            }
        }
    }
    out
}

fn hash(a: u32, b: u32) -> u32 {
    let mut x = a.wrapping_mul(0x9E37_79B1) ^ b.wrapping_mul(0x85EB_CA77);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    x
}

/// Lay `src` (shifted by dx) over `dst`, keeping only the chosen colour channels.
fn over(dst: &mut [u8], src: &[u8], dx: i32, keep: [bool; 3], alpha: f32, rows: std::ops::Range<i32>) {
    for y in rows {
        for x in 0..SIZE as i32 {
            let sx = x - dx;
            if sx < 0 || sx >= SIZE as i32 || y < 0 || y >= SIZE as i32 {
                continue;
            }
            let s = (y as usize * SIZE + sx as usize) * 4;
            let d = (y as usize * SIZE + x as usize) * 4;
            let a = src[s + 3] as f32 / 255.0 * alpha;
            if a <= 0.0 {
                continue;
            }
            let da = dst[d + 3] as f32 / 255.0;
            let oa = a + da * (1.0 - a);
            for ch in 0..3 {
                let sc = if keep[ch] { src[s + ch] as f32 } else { 0.0 };
                dst[d + ch] = ((sc * a + dst[d + ch] as f32 * da * (1.0 - a)) / oa.max(0.001)) as u8;
            }
            dst[d + 3] = (oa * 255.0) as u8;
        }
    }
}

/// One frame of the glyph. Frame 0 is clean. A glitch frame splits the glyph into red and
/// cyan ghosts either side and shifts three random slices sideways. `running == false`
/// draws it at 40% strength.
pub fn glyph(base: &[u8], frame: u32, glitch: bool, running: bool) -> Vec<u8> {
    let all = 0..SIZE as i32;
    let mut out = vec![0u8; SIZE * SIZE * 4];
    if !glitch {
        over(&mut out, base, 0, [true; 3], if running { 1.0 } else { 0.4 }, all);
        return out;
    }
    let h = hash(frame, 7);
    let dx = 2 + (h % 3) as i32;
    over(&mut out, base, -dx, [true, false, false], 0.85, all.clone());
    over(&mut out, base, dx, [false, true, true], 0.85, all.clone());
    over(&mut out, base, 0, [true; 3], 0.55, all);
    for i in 0..3u32 {
        let r = hash(frame, 100 + i);
        let y = 2 + (r % 24) as i32;
        let hgt = 2 + ((r >> 8) % 4) as i32;
        let shift = ((r >> 16) % 13) as i32 - 6;
        for yy in y..(y + hgt).min(SIZE as i32) {
            let row = yy as usize * SIZE * 4;
            out[row..row + SIZE * 4].fill(0);
        }
        over(&mut out, base, shift, [true; 3], 1.0, y..(y + hgt).min(SIZE as i32));
    }
    out
}
/// A 32 px bar chart. Each sample is (whole machine, WSL share), both 0..1. The machine is
/// drawn muted, WSL's part of it in the accent colour, newest sample on the right.
pub fn chart(hist: &[(f32, f32)], accent: [u8; 3]) -> Vec<u8> {
    let mut b = vec![0u8; SIZE * SIZE * 4];
    for y in 0..SIZE as i32 {
        for x in 0..SIZE as i32 {
            let corner = (x < 2 || x > 29) && (y < 2 || y > 29);
            if !corner {
                put(&mut b, x, y, CHARCOAL, 235);
            }
        }
    }
    const COLS: usize = 13;
    let start = hist.len().saturating_sub(COLS);
    let shown = &hist[start..];
    let offset = COLS - shown.len();
    for (i, (host, wsl)) in shown.iter().enumerate() {
        let x0 = 3 + ((offset + i) * 2) as i32;
        let hh = (host.clamp(0.0, 1.0) * 26.0).round() as i32;
        let wh = (wsl.clamp(0.0, 1.0) * 26.0).round() as i32;
        let wh = if *wsl > 0.004 { wh.max(1) } else { wh };
        for dy in 0..hh.max(1) {
            let y = 28 - dy;
            let c = if dy < wh { accent } else { MUTED };
            let a = if dy < wh { 255 } else { 150 };
            put(&mut b, x0, y, c, a);
            put(&mut b, x0 + 1, y, c, a);
        }
    }
    b
}

/// `#rrggbb` (or `rrggbb`) as a colour.
pub fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 || !h.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let p = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some([p(0)?, p(2)?, p(4)?])
}

/// Recolour a mark: every pixel takes the colour, keeping its own light and shade.
pub fn tint(rgba: &mut [u8], rgb: [u8; 3]) {
    for px in rgba.chunks_exact_mut(4) {
        if px[3] == 0 {
            continue;
        }
        let lum = (0.30 * px[0] as f32 + 0.59 * px[1] as f32 + 0.11 * px[2] as f32) / 255.0;
        let k = 0.5 + 0.5 * lum;
        for c in 0..3 {
            px[c] = (rgb[c] as f32 * k).round().min(255.0) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tint_recolours_and_keeps_alpha() {
        assert_eq!(parse_hex("#ff4fd8"), Some([0xff, 0x4f, 0xd8]));
        assert_eq!(parse_hex("pink"), None);
        let mut px = vec![255, 255, 255, 200, 0, 0, 0, 0];
        tint(&mut px, [10, 200, 30]);
        assert_eq!(px, vec![10, 200, 30, 200, 0, 0, 0, 0]);
    }

    /// The app's icon is the mark alone, at every size Windows asks for, with a dark line round it.
    #[test]
    fn the_app_icon_is_the_mark_with_no_tile_behind_it() {
        let ico = include_bytes!("../icons/icon.ico");
        let number = |at: usize| u32::from_le_bytes(ico[at..at + 4].try_into().unwrap()) as usize;
        let mut sizes = Vec::new();
        for n in 0..ico[4] as usize {
            let at = 6 + n * 16;
            let img = tauri::image::Image::from_bytes(&ico[number(at + 12)..][..number(at + 8)]).unwrap();
            let (side, px) = (img.width() as usize, img.rgba());
            assert_eq!((side % 256, img.height() as usize), (ico[at] as usize, side));
            sizes.push(side);
            let alpha = |x: usize, y: usize| px[(y * side + x) * 4 + 3];
            // Nothing in the corners, where a tile would be.
            assert!([(0, 0), (side - 1, 0), (side / 8, side / 8), (side - 1, side - 1)].iter().all(|(x, y)| alpha(*x, *y) == 0), "{side}");
            let filled = px.chunks_exact(4).filter(|p| p[3] > 127).count() * 100 / (side * side);
            assert!((30..70).contains(&filled), "{side}: {filled}%");
            // It takes nearly all of the room there is, to the left and to the right.
            let seen = |x: usize| (0..side).any(|y| alpha(x, y) > 60);
            let (first, last) = ((0..side).find(|x| seen(*x)).unwrap(), (0..side).rfind(|x| seen(*x)).unwrap());
            assert!((last + 1 - first) * 100 >= side * 85, "{side}: {first} to {last}");
            // The light parts of the mark never lie at its very edge.
            let light = |x: usize, y: usize| { let p = &px[(y * side + x) * 4..][..4]; p[3] == 255 && p[..3].iter().all(|c| *c > 220) };
            assert!((1..side - 1).all(|y| (1..side - 1).all(|x| !light(x, y) || (alpha(x - 1, y) > 0 && alpha(x + 1, y) > 0 && alpha(x, y - 1) > 0 && alpha(x, y + 1) > 0))), "{side}");
        }
        assert_eq!(sizes, [16, 20, 24, 32, 40, 48, 64, 256]);
    }

    /// With ACE_RIG_DUMP set, writes a raw RGBA strip (clean, stopped, five glitch frames,
    /// one chart) there so the tray artwork can be looked at.
    #[test]
    fn frames_are_drawn() {
        let img = tauri::image::Image::from_bytes(include_bytes!("../icons/glyph.png")).unwrap();
        let base = fit(img.rgba(), img.width() as usize, img.height() as usize);
        let hist: Vec<(f32, f32)> = (0..13).map(|i| (0.3 + (i as f32 * 0.7).sin().abs() * 0.5, 0.1 + (i as f32 * 0.4).cos().abs() * 0.3)).collect();
        let mut tiles = vec![glyph(&base, 0, false, true), glyph(&base, 0, false, false)];
        tiles.extend((1..6).map(|f| glyph(&base, f, true, true)));
        tiles.push(chart(&hist, [0xff, 0x4f, 0xd8]));
        assert!(tiles.iter().all(|t| t.len() == SIZE * SIZE * 4));
        assert_ne!(tiles[0], tiles[2], "a glitch frame must differ from the clean glyph");
        if let Ok(path) = std::env::var("ACE_RIG_DUMP") {
            std::fs::write(path, tiles.concat()).unwrap();
        }
    }
}
