//! The Macintosh princess chamber in 3D (docs/mac.md, "Princess chamber"): the Mac's PV 951 is the whole painted room, so it is cut
//! into the set's pieces by a table measured on that picture (DOS px = half the 640 x 400 picture's px; every function works at the
//! picture's own scale): the front piers, the two front columns and the four thin columns (silhouettes: per row the run of column
//! colours around the axis, clamped to the measured widths), the arcade (column colours above `ARCADE_END`), the far wall (the rest
//! above `FLOOR_TOP`) and the floor with the baked bed and carpet (below). The pieces in front are filled in the pieces behind them
//! (`fill`), so a column never shows twice.
use pop_core::image::Image;

/// Pixel labels (`labels`).
pub const WALL: u8 = 0;
pub const ARCADE: u8 = 1;
pub const FLOOR: u8 = 2;
/// + i: front pier i (0 left, 1 right)
pub const PIER: u8 = 3;
/// + i: front column i (capital and shaft)
pub const FRONT: u8 = 5;
/// + i: thin column i (0..3, left to right)
pub const THIN: u8 = 7;

/// The floor's far edge, where it meets the far wall (picture row 289): the first floor line.
pub const FLOOR_TOP: f32 = 144.5;
/// Above this line the picture is the arcade (lattice ceiling and arches) and, between its column colours, the far wall behind it.
pub const ARCADE_END: f32 = 75.0;
/// Thin columns: shaft axes (picture shafts at x 79..86, 210..217, 394..401, 522..529), lines from the capital (under the arches'
/// springing, from picture row 151) to below the base (its last row is picture row 298).
pub const THIN_AXES: [f32; 4] = [41.25, 106.75, 198.75, 262.75];
pub const THIN_ROWS: (f32, f32) = (75.5, 149.5);
/// (until line, left, right): the most a row reaches from the axis (capital ±21 picture px, shaft and base ±9).
const THIN_BANDS: [(f32, f32, f32); 2] = [(95.0, -10.5, 10.5), (149.5, -4.5, 4.5)];
/// Front columns: shaft axes (shafts at x 120..143 and 477..500), from the capital (line 83) to the screen bottom.
pub const FRONT_AXES: [f32; 2] = [65.75, 244.25];
pub const FRONT_ROWS: (f32, f32) = (83.0, 200.0);
/// capital (x 97..163 and 457..522; the right one touches the fourth thin column's capital), lower capital (113..151), the rings, the plain shaft
const FRONT_BANDS: [(f32, f32, f32); 4] = [(99.0, -17.25, 17.25), (108.0, -10.0, 10.0), (120.0, -7.5, 7.5), (200.0, -5.5, 6.0)];
/// The front piers above the capitals: x ranges (picture x 102..147 and 474..519) of lines 0..83.
pub const PIERS: [(f32, f32); 2] = [(51.0, 74.0), (237.0, 260.0)];
/// The two empty brass wall lamps on the far wall (x0, y0, x1, y1: picture px 157..171 / 581..595, rows 243..271), left out of the
/// mirrored copies for wide views (no wider: the right one's mirrored filling would copy the window frame at px 566..571 into it).
pub const CUPS: [(f32, f32, f32, f32); 2] = [(78.5, 121.5, 86.0, 136.0), (290.5, 121.5, 298.0, 136.0)];
/// The arched window of the left wall with its frame (picture px 7..51, rows 176..284), left out of the mirrored copies too (the
/// left copy would show it twice).
const WINDOW: (f32, f32, f32, f32) = (3.0, 87.5, 26.5, 143.5);
/// Above this line the picture's left edge is the bed (blanket, mattress, the carpet's border) and the left wall's dark foot; the
/// floor goes on to the left there with the edge's own pixels (straight bands), below with the tiles.
const BED_END: f32 = 183.5;
/// The floor's perspective as painted: its tiles repeat every `TILE_PX` px on line `TILE_LINE`, every row converges on the
/// horizon line `HORIZON` (diamonds on picture rows 300 and 381: 78.5 and 134.5 px apart). The DOS camera's horizon is line 100;
/// the camera stays the DOS one (the actors are drawn with it), the floor mesh puts each line at the depth that camera sees it.
pub const HORIZON: f32 = 93.6;
const TILE_PX: f32 = 67.25;
const TILE_LINE: f32 = 190.5;

/// A column colour (arcade, columns, piers, brass, the floor's dark lines): brown to white; the far wall is purple and black, the
/// floor tiles pink (green close to blue).
pub fn column_colour([r, g, b]: [u8; 3]) -> bool {
    let (r, g, b) = (r as i32, g as i32, b as i32);
    (r > b + 15 && g > b + 15) || (r > 240 && g > 240 && b > 240)
}

/// The label of every pixel of the picture (`im` at any scale, `pal` its palette).
pub fn labels(im: &Image, pal: &[[u8; 3]]) -> Vec<u8> {
    let (w, h, s) = (im.width, im.height, im.scale as f32);
    let rgb = |x: usize, y: usize| pal.get(im.pixels[y * w + x] as usize).copied().unwrap_or([0; 3]);
    let mut lab = vec![u8::MAX; w * h];
    let line = |y: usize| y as f32 / s; // a row's top edge
    let cx = |x: usize| (x as f32 + 0.5) / s; // a pixel's centre
    for y in (0..h).filter(|&y| line(y) < FRONT_ROWS.0) {
        for x in 0..w {
            if let Some(i) = PIERS.iter().position(|&(a, b)| (a..b).contains(&cx(x))) {
                lab[y * w + x] = PIER + i as u8;
            }
        }
    }
    let runs = |axes: &[f32], rows: (f32, f32), bands: &[(f32, f32, f32)], base: u8, lab: &mut Vec<u8>| {
        for (i, &axis) in axes.iter().enumerate() {
            let ax = ((axis * s) as usize).min(w - 1);
            let mut last: Option<(usize, usize)> = None;
            for y in (0..h).filter(|&y| (rows.0..rows.1).contains(&line(y))) {
                let Some(&(_, lo, hi)) = bands.iter().find(|b| line(y) < b.0) else { continue };
                // on the floor its dark tile lines are not the column's (they ring the voxel bases in black)
                let ok = |x: usize| lab[y * w + x] == u8::MAX && (lo..=hi).contains(&(cx(x) - axis)) && column_colour(rgb(x, y)) && (line(y) < FLOOR_TOP || rgb(x, y)[0] > 60);
                let run = ok(ax).then(|| {
                    let (mut a, mut b) = (ax, ax);
                    while a > 0 && ok(a - 1) {
                        a -= 1;
                    }
                    while b + 1 < w && ok(b + 1) {
                        b += 1;
                    }
                    (a, b)
                });
                // a dark line across the column (between its rings, under the capital) takes the row above's extent
                if let Some((a, b)) = run.or(last) {
                    for x in a..=b {
                        if lab[y * w + x] == u8::MAX {
                            lab[y * w + x] = base + i as u8;
                        }
                    }
                }
                last = run.or(last);
            }
        }
    };
    runs(&FRONT_AXES, FRONT_ROWS, &FRONT_BANDS, FRONT, &mut lab);
    runs(&THIN_AXES, THIN_ROWS, &THIN_BANDS, THIN, &mut lab);
    for y in 0..h {
        for x in 0..w {
            let l = &mut lab[y * w + x];
            if *l == u8::MAX {
                *l = if line(y) >= FLOOR_TOP { FLOOR } else if line(y) < ARCADE_END && column_colour(rgb(x, y)) { ARCADE } else { WALL };
            }
        }
    }
    lab
}

/// The picture as RGBA (index 0 transparent).
pub fn rgba(im: &Image, pal: &[[u8; 3]]) -> Vec<u8> {
    im.pixels.iter().flat_map(|&p| { let c = pal.get(p as usize).copied().unwrap_or([255, 0, 255]); [c[0], c[1], c[2], if p == 0 { 0 } else { 255 }] }).collect()
}

/// Fill the `hole` pixels of an RGBA image row by row from their neighbours, mirrored at the hole's edges (the left half from the
/// left, the right half from the right), so the wall's or floor's pattern goes on behind a column instead of a smear.
pub fn fill(px: &mut [u8], w: usize, h: usize, hole: impl Fn(usize, usize) -> bool) {
    for y in 0..h {
        let mut x = 0;
        while x < w {
            if !hole(x, y) {
                x += 1;
                continue;
            }
            let a = x;
            while x < w && hole(x, y) {
                x += 1;
            }
            let b = x; // the hole is a..b
            for i in a..b {
                let from_left = i - a < (b - a).div_ceil(2);
                let src = if from_left { (2 * a).checked_sub(i + 1) } else { Some(2 * b - 1 - i).filter(|&s| s < w) };
                // too close to the picture's edge: the other side's nearest pixel
                let src = src.filter(|&s| !hole(s, y)).or_else(|| if from_left { Some(b).filter(|&s| s < w) } else { a.checked_sub(1) });
                if let Some(s) = src {
                    let (d, s) = ((y * w + i) * 4, (y * w + s) * 4);
                    px.copy_within(s..s + 4, d);
                }
            }
        }
    }
}

/// How far apart the floor's tiles are painted on `line` (DOS px).
pub fn tile_period(line: f32) -> f32 {
    TILE_PX * (line - HORIZON) / (TILE_LINE - HORIZON)
}

/// The floor's picture: the rows from `FLOOR_TOP` down with the columns filled in, `ext` DOS px wider on each side, where every
/// row goes on with the tile period of the picture's period next to that edge (so the painted lines go on where they end; the
/// carpet does not repeat), and the bed rows on the left with the edge's pixels (the bed goes on out of the view as painted instead
/// of ending in a cut). Returns the RGBA image and its width (native px).
pub fn floor_texture(px: &[u8], w: usize, h: usize, s: usize, ext: usize) -> (Vec<u8>, usize) {
    let y0 = (FLOOR_TOP * s as f32) as usize;
    let (e, nw) = (ext * s, w + 2 * ext * s);
    let mut out = vec![0u8; nw * (h - y0) * 4];
    for y in y0..h {
        let line = (y as f32 + 0.5) / s as f32;
        let p = (tile_period(line) * s as f32).min(w as f32);
        for i in 0..nw {
            let x = i as isize - e as isize;
            let x = if x < 0 && line < BED_END {
                0
            } else if x < 0 {
                (x as f32 + 0.5).rem_euclid(p) as isize
            } else if x >= w as isize {
                (w as f32 - p + ((x - w as isize) as f32 + 0.5).rem_euclid(p)) as isize
            } else {
                x
            };
            let x = (x.max(0) as usize).min(w - 1);
            let (d, s) = (((y - y0) * nw + i) * 4, (y * w + x) * 4);
            out[d..d + 4].copy_from_slice(&px[s..s + 4]);
        }
    }
    (out, nw)
}

/// A column's pixel or its neighbour: the painted outline beside a silhouette is filled too (it would show next to the column).
fn behind_column(lab: &[u8], w: usize, x: usize, y: usize) -> bool {
    (x.saturating_sub(1)..(x + 2).min(w)).any(|x| lab[y * w + x] >= FRONT)
}

/// The far wall's picture (the rows above the floor; `px` RGBA, `lab` its labels, scale `s`): the columns filled, the arcade and the
/// piers (in front of it) cut away; and the same without the lamps for the mirrored copies of a wide view (no flames burn there).
pub fn wall_textures(px: &[u8], lab: &[u8], w: usize, s: usize) -> (Vec<u8>, Vec<u8>) {
    let top = (FLOOR_TOP * s as f32) as usize;
    let mut wall = px[..w * top * 4].to_vec();
    fill(&mut wall, w, top, |x, y| behind_column(lab, w, x, y));
    for (c, &l) in wall.chunks_mut(4).zip(lab) {
        if l == ARCADE || l == PIER || l == PIER + 1 {
            c[3] = 0;
        }
    }
    let mut copy = wall.clone();
    let at = |v: usize| (v as f32 + 0.5) / s as f32;
    fill(&mut copy, w, top, |x, y| CUPS.iter().any(|&(a, b, c, d)| (a..c).contains(&at(x)) && (b..d).contains(&at(y))));
    // the window at the picture's edge: the wall right of it mirrored over it (the left of it is too narrow to mirror)
    let (a, b, c, d) = WINDOW;
    let (x1, rows) = ((c * s as f32) as usize, (b * s as f32) as usize..((d * s as f32) as usize).min(top));
    for y in rows {
        for x in (a * s as f32) as usize..x1 {
            let (dst, src) = ((y * w + x) * 4, (y * w + 2 * x1 - 1 - x) * 4);
            copy.copy_within(src..src + 4, dst);
        }
    }
    (wall, copy)
}

/// The floor's picture rows with the columns' feet filled (the rows above are left as they are; `floor_texture` takes the floor rows).
pub fn floor_filled(px: &[u8], lab: &[u8], w: usize, h: usize, s: usize) -> Vec<u8> {
    let top = (FLOOR_TOP * s as f32) as usize;
    let mut floor = px.to_vec();
    fill(&mut floor, w, h, |x, y| y >= top && behind_column(lab, w, x, y));
    floor
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mirrored filling keeps the pattern beside a hole and leaves the rest alone.
    #[test]
    fn fill_mirrors_the_neighbours() {
        let (w, h) = (8, 1);
        let mut px: Vec<u8> = (0..w as u8).flat_map(|x| [x, 0, 0, 255]).collect();
        fill(&mut px, w, h, |x, _| (3..5).contains(&x));
        let r: Vec<u8> = px.chunks(4).map(|c| c[0]).collect();
        assert_eq!(r, [0, 1, 2, 2, 5, 5, 6, 7]);
        // at the picture's edge the other side's pixel
        let mut px: Vec<u8> = (0..w as u8).flat_map(|x| [x, 0, 0, 255]).collect();
        fill(&mut px, w, h, |x, _| x < 2);
        assert_eq!(px.chunks(4).map(|c| c[0]).collect::<Vec<_>>(), [2, 2, 2, 3, 4, 5, 6, 7]);
    }

    /// The floor gets wider by `ext` on each side; the picture's part is unchanged; beside it the bed rows repeat the left edge's pixel,
    /// the tile rows repeat the period next to their edge.
    #[test]
    fn floor_texture_keeps_the_picture() {
        let (w, h, s, ext) = (200usize, 200usize, 1usize, 5usize);
        let px: Vec<u8> = (0..w * h).flat_map(|i| [(i % 251) as u8, 0, 0, 255]).collect();
        let (out, nw) = floor_texture(&px, w, h, s, ext);
        let y0 = FLOOR_TOP as usize;
        assert_eq!((nw, out.len()), (w + 2 * ext, nw * (h - y0) * 4));
        let at = |y: usize, i: usize| out[((y - y0) * nw + i) * 4];
        let src = |y: usize, x: usize| px[(y * w + x) * 4];
        for y in y0..h {
            assert_eq!(out[((y - y0) * nw + ext) * 4..((y - y0) * nw + ext + w) * 4], px[y * w * 4..(y + 1) * w * 4]);
            let p = tile_period(y as f32 + 0.5);
            assert_eq!(at(y, ext + w), src(y, (w as f32 - p + 0.5) as usize), "row {y}: right of the picture");
            if (y as f32 + 0.5) < BED_END {
                assert!((0..ext).all(|i| at(y, i) == src(y, 0)), "row {y}: bed edge");
            } else {
                assert_eq!(at(y, ext - 1), src(y, (p - 0.5) as usize), "row {y}: left of the picture");
            }
        }
        assert!(tile_period(TILE_LINE) == TILE_PX && tile_period(HORIZON) == 0.0);
    }

    fn row(line: f32, s: usize) -> usize {
        (line * s as f32) as usize
    }

    /// On the Mac's own picture (skips without the disk image): every column has a silhouette on every row of its range, the
    /// shafts are as wide as measured, the arcade and wall and floor are where the table puts them.
    /// The painted brass cups of picture 951 (rim on native row 245) are centred on the flame stem `MAC_TORCH_X + 8` (voxel flame
    /// axis 7.5 px), within half a DOS px (skips without the disk image).
    #[test]
    fn painted_lamp_cups_sit_under_the_flames() {
        let Some(img) = std::env::var("POP_MAC_IMG").ok().and_then(|p| pop_core::mac::find_image(std::path::Path::new(&p))) else { return eprintln!("skipping: no Mac image") };
        let files = pop_core::mac::Mac::open(img).unwrap().files();
        let pv = pop_core::dat::Dat::from_bytes(files["PV.DAT"].clone()).unwrap();
        let pal = pop_core::image::palette(pv.get(950).unwrap()).unwrap();
        let im = pop_core::image::decode_native(pv.get(951).unwrap()).unwrap();
        for x in super::super::MAC_TORCH_X {
            let want = x + 8.0;
            let (lo, hi) = (((want - 8.0) * 2.0) as usize, ((want + 8.0) * 2.0) as usize);
            let bright: Vec<usize> = (lo..hi).filter(|&c| pal[im.pixels[245 * im.width + c] as usize].iter().map(|&v| v as u32).sum::<u32>() > 330).collect();
            let centre = (bright[0] + bright[bright.len() - 1] + 1) as f32 / 4.0;
            assert!((centre - want).abs() <= 0.5, "lamp cup centre {centre}, flame stem {want}");
        }
    }

    #[test]
    fn the_mac_picture_is_cut_into_its_pieces() {
        let Some(img) = std::env::var("POP_MAC_IMG").ok().and_then(|p| pop_core::mac::find_image(std::path::Path::new(&p))) else { return eprintln!("skipping: no Mac image") };
        let files = pop_core::mac::Mac::open(img).unwrap().files();
        let pv = pop_core::dat::Dat::from_bytes(files["PV.DAT"].clone()).unwrap();
        let pal = pop_core::image::palette(pv.get(950).unwrap()).unwrap();
        for im in [pop_core::image::decode_native(pv.get(951).unwrap()).unwrap(), pop_core::image::decode(pv.get(951).unwrap()).unwrap()] {
            let (w, h, s) = (im.width, im.height, im.scale);
            let lab = labels(&im, &pal);
            let count = |y: usize, l: u8| (0..w).filter(|&x| lab[y * w + x] == l).count();
            let rows = |r: (f32, f32)| (0..h).filter(move |&y| (r.0..r.1).contains(&(y as f32 / s as f32)));
            for i in 0..4 {
                let empty: Vec<usize> = rows(THIN_ROWS).filter(|&y| count(y, THIN + i) == 0).collect();
                assert!(empty.is_empty(), "thin column {i} at scale {s}: rows {empty:?}");
            }
            for (i, &(a, b)) in PIERS.iter().enumerate() {
                let i = i as u8;
                assert!(rows(FRONT_ROWS).all(|y| count(y, FRONT + i) > 0), "front column {i} at scale {s}");
                assert!(rows((0.0, FRONT_ROWS.0)).all(|y| count(y, PIER + i) == ((b - a) as usize) * s));
            }
            if s == 2 {
                // the plain shaft rows: the measured widths (8 px thin, 24 px front)
                assert_eq!(count(250, THIN), 8);
                assert_eq!((count(250, THIN + 3), count(350, FRONT + 1), count(350, FRONT)), (8, 24, 24));
            }
            assert!(lab[..w * ((FLOOR_TOP * s as f32) as usize)].iter().all(|&l| l != FLOOR));
            assert!(rows((FLOOR_TOP, 200.0)).all(|y| count(y, FLOOR) > w / 2));
            assert!(rows((0.0, 30.0)).all(|y| count(y, ARCADE) > w / 2), "the lattice ceiling");
            assert!(lab.iter().all(|&l| l < THIN + 4));
            if s == 1 {
                continue; // the DOS-size copy only gives the voxel columns; the layers are made at the picture's own size
            }
            // the columns are gone from the pieces behind them: below the capitals no column colour is left where a shaft was (the
            // wall behind is purple and black above the pillows; on the floor, below the bed, pink tiles with dark brown lines)
            let px = rgba(&im, &pal);
            let colour = |t: &[u8], i: usize| t[i * 4] > 100 && column_colour([t[i * 4], t[i * 4 + 1], t[i * 4 + 2]]);
            let (wall, copy) = wall_textures(&px, &lab, w, s);
            let top = (FLOOR_TOP * s as f32) as usize;
            let shaft = |y: usize, x: usize| (THIN..THIN + 4).contains(&lab[y * w + x]) || (y as f32 / s as f32 >= 100.0 && (FRONT..FRONT + 2).contains(&lab[y * w + x]));
            let left: Vec<(usize, usize)> = (row(96.0, s)..row(134.0, s)).flat_map(|y| (0..w).map(move |x| (y, x))).filter(|&(y, x)| shaft(y, x) && colour(&wall, y * w + x)).collect();
            assert!(left.is_empty(), "scale {s}: column pixels left in the wall at {:?}", &left[..left.len().min(8)]);
            let floor = floor_filled(&px, &lab, w, h, s);
            assert!((row(186.0, s)..h).all(|y| (0..w).all(|x| !shaft(y, x) || !colour(&floor, y * w + x))), "scale {s}: column pixels left on the floor");
            // the lamps are kept in the wall and left out of its copies
            let cup = |t: &[u8]| (0..top).flat_map(|y| (0..w).map(move |x| (y, x))).filter(|&(y, x)| { let (cx, cy) = ((x as f32 + 0.5) / s as f32, (y as f32 + 0.5) / s as f32); CUPS.iter().any(|&(a, b, c, d)| (a..c).contains(&cx) && (b..d).contains(&cy)) } && colour(t, y * w + x)).count();
            assert!(cup(&wall) > 20 * s * s && cup(&copy) == 0, "{} {}", cup(&wall), cup(&copy));
        }
    }
}
