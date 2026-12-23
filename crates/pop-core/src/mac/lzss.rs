//! The two LZSS variants of the Mac version. Both: one flag byte per 8 tokens, flags read from the lowest bit; bytes before
//! the start of the output read as 0.

/// 'csnd' sounds: flag 1 = literal; a match is b1 b2 with length (b1 >> 4) + 3 and distance 4096 - ((b1 & 15) << 8 | b2).
pub fn csnd(src: &[u8], len: usize) -> Option<Vec<u8>> {
    run(src, len, true, |b1, b2| ((b1 >> 4) as usize + 3, 4096 - (((b1 as usize & 15) << 8) | b2 as usize)))
}

/// Shape blocks of the Persia(COLOR/LC/BW) packs: flag 1 = match, a big-endian word w with length (w >> 12) + 3 and
/// distance (w & 0xFFF) + 1.
pub fn shapes(src: &[u8], len: usize) -> Option<Vec<u8>> {
    run(src, len, false, |b1, b2| ((b1 >> 4) as usize + 3, (((b1 as usize & 15) << 8) | b2 as usize) + 1))
}

fn run(src: &[u8], len: usize, literal_bit: bool, mtch: impl Fn(u8, u8) -> (usize, usize)) -> Option<Vec<u8>> {
    // `len` comes from the file: reserve no more than the input can produce (a match of 18 bytes takes 2)
    let (mut out, mut i) = (Vec::with_capacity(len.min(src.len().saturating_mul(9))), 0);
    while out.len() < len {
        let flags = *src.get(i)?;
        i += 1;
        for k in 0..8 {
            if out.len() >= len {
                break;
            }
            if (flags >> k & 1 != 0) == literal_bit {
                out.push(*src.get(i)?);
                i += 1;
            } else {
                let (n, dist) = mtch(*src.get(i)?, *src.get(i + 1)?);
                i += 2;
                for _ in 0..n {
                    let b = if dist <= out.len() { out[out.len() - dist] } else { 0 };
                    out.push(b);
                }
            }
        }
    }
    out.truncate(len);
    Some(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn literal_and_match_in_both_variants() {
        // csnd: flags 0b01 = literal 'a', then a match of 3 at distance 1 (b1 = 0x0F, b2 = 0xFF: 4096 - 4095)
        assert_eq!(super::csnd(&[0b01, b'a', 0x0F, 0xFF], 4).unwrap(), b"aaaa");
        // shapes: flags 0b10 = literal 'b', then a match of 4 at distance 1 (w = 0x1000)
        assert_eq!(super::shapes(&[0b10, b'b', 0x10, 0x00], 5).unwrap(), b"bbbbb");
        // reading before the start yields zeros
        assert_eq!(super::shapes(&[0b1, 0x00, 0x05], 3).unwrap(), [0, 0, 0]);
        // a length from a damaged file does not reserve gigabytes
        assert!(super::shapes(&[0x00], u32::MAX as usize).is_none());
        assert!(super::csnd(&[], u32::MAX as usize).is_none());
    }
}
