//! Shapes of the Persia(COLOR/LC) packs: an 8-byte big-endian header (width, height, dx, dy) and a token stream
//! (port of the 68000 blitter, CODE 2 at 0x3A24). Pixels are clut 2000 indices; `None` = transparent.
use super::be16;

#[derive(Clone)]
pub struct Shape {
    pub w: usize,
    pub h: usize,
    pub dx: i16,
    pub dy: i16,
    /// row-major, w * h
    pub px: Vec<Option<u8>>,
}

/// Largest shape (pixels) and most tokens (loop passes included) `decode` accepts; the game's shapes are far below both.
const MAX_PIXELS: usize = 1 << 20;
const MAX_TOKENS: u32 = 1 << 22;

/// Token b: bit 7 = next row (before the token); n = b & 0x1F (0x1F: n = next byte + 0x1F); count = n + 1; type (b >> 5) & 3:
/// 0 = run of one byte (n = 0: end), 1 = count literal bytes, 2 = skip count pixels, 3 = loop (n > 0 opens a block run
/// n + 1 times, n = 0 closes it; with no open block it ends the shape). Returns None for a stream that runs off its end or draws
/// outside the box.
pub fn decode(s: &[u8]) -> Option<Shape> {
    let (w, h) = (be16(s, 0)? as usize, be16(s, 2)? as usize);
    let (dx, dy) = (be16(s, 4)? as i16, be16(s, 6)? as i16);
    let d = s.get(8..)?;
    // a shape is at most a few hundred pixels wide; the header is not trusted (0xFFFF x 0xFFFF would be 8.6 GB)
    if w == 0 || h == 0 || w.checked_mul(h)? > MAX_PIXELS {
        return None;
    }
    let mut px = vec![None; w * h];
    let mut budget = MAX_TOKENS;
    let (mut i, mut x, mut y, mut stack): (usize, usize, usize, Vec<(usize, i32)>) = (0, 0, 0, Vec::new());
    let mut put = |x: &mut usize, y: usize, v: u8| -> Option<()> {
        if *x >= w || y >= h {
            return None;
        }
        px[y * w + *x] = Some(v);
        *x += 1;
        Some(())
    };
    loop {
        // nested loop tokens multiply (287 passes per level): four levels would never end
        budget = budget.checked_sub(1)?;
        let b = *d.get(i)?;
        i += 1;
        if b & 0x80 != 0 {
            y += 1;
            x = 0;
        }
        let mut n = (b & 0x1F) as usize;
        if n == 0x1F {
            n = *d.get(i)? as usize + 0x1F;
            i += 1;
        }
        let count = n + 1;
        match (b >> 5) & 3 {
            0 if n == 0 => break,
            0 => {
                let v = *d.get(i)?;
                i += 1;
                for _ in 0..count {
                    put(&mut x, y, v)?;
                }
            }
            1 => {
                for _ in 0..count {
                    put(&mut x, y, *d.get(i)?)?;
                    i += 1;
                }
            }
            2 => x += count,
            _ if n != 0 => stack.push((i, n as i32)),
            _ => {
                let Some(top) = stack.last_mut() else { break };
                top.1 -= 1;
                if top.1 < 0 {
                    stack.pop();
                } else {
                    i = top.0;
                }
            }
        }
    }
    Some(Shape { w, h, dx, dy, px })
}

/// The shapes of one unpacked block: SHPT holds a u32 offset per slot (0xFFFFFFFF = empty); a shape ends where the next one
/// (in offset order) starts.
pub fn split<'a>(blob: &'a [u8], shpt: &[u8]) -> Vec<Option<&'a [u8]>> {
    let offs: Vec<u32> = shpt.chunks(4).filter(|c| c.len() == 4).map(|c| u32::from_be_bytes([c[0], c[1], c[2], c[3]])).collect();
    let mut sorted: Vec<u32> = offs.iter().copied().filter(|&o| o != u32::MAX).collect();
    sorted.sort_unstable();
    sorted.dedup();
    offs.iter()
        .map(|&o| {
            if o == u32::MAX {
                return None;
            }
            let end = sorted.iter().find(|&&x| x > o).map_or(blob.len(), |&x| x as usize);
            blob.get(o as usize..end)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn tokens_run_literal_skip_loop_and_rows() {
        // 4x2: run of 2 x 7, skip 1, literal 9; next row: a loop block (n = 1, twice) of a literal 5, then end markers
        let s = [0, 4, 0, 2, 0, 0, 0, 0, 0x01, 7, 0x40, 0x20, 9, 0x80 | 0x61, 0x20, 5, 0x60, 0x60, 0];
        let sh = super::decode(&s).unwrap();
        assert_eq!(sh.px, [Some(7), Some(7), None, Some(9), Some(5), Some(5), None, None]);
    }

    #[test]
    fn a_damaged_shape_is_refused_not_allocated_or_looped_forever() {
        // header 0xFFFF x 0xFFFF
        assert!(super::decode(&[0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0, 0]).is_none());
        // four nested loop blocks of 287 passes each: about 6.8e9 passes without the budget
        let mut s = vec![0, 1, 0, 1, 0, 0, 0, 0];
        s.extend([0x7F, 0xFF].repeat(4));
        s.extend([0x60; 4]);
        s.push(0);
        assert!(super::decode(&s).is_none());
    }
}
