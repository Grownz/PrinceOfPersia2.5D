//! Image and palette resources.
//! Image: u16 height, u16 width, u16 flags, data. flags: bits 12..14 = bits per pixel - 1,
//! bits 8..11 = compression (0 raw, 1 RLE left-right, 2 RLE up-down, 3 LZG left-right, 4 LZG up-down).
//! Decompressed data is planar: per row, `bpp` bit planes of `(width+7)/8` bytes each.
//! Flags bit 7 (`NATIVE`, never set in the DOS images) marks a Mac source image that carries its art at twice the DOS size after
//! the DOS-size pixels: u16 height, u16 width, 8-bit pixels (`crate::mac::image8`); `decode` ignores it, `decode_native` reads it.
#[derive(Clone)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub bpp: usize,
    /// one palette index per pixel, row-major
    pub pixels: Vec<u8>,
    /// image pixels per DOS pixel: 1, or 2 for the Mac art at its own resolution (`decode_native`)
    pub scale: usize,
}

pub const NATIVE: usize = 0x80;

/// DOS px a Mac character body is drawn forward of the DOS anchor (the Mac shape header's positive dx, halved; flags bits 0..6, 0 in the DOS images).
pub fn shift(res: &[u8]) -> i32 {
    (rd16(res, 4).unwrap_or(0) & 0x3F) as i32
}

impl Image {
    /// Width and height in DOS pixels (pixels / scale).
    pub fn dos_size(&self) -> (f32, f32) {
        (self.width as f32 / self.scale as f32, self.height as f32 / self.scale as f32)
    }

    /// The image at scale `k` (a multiple of its own): every pixel repeated (k / scale) x (k / scale) times.
    pub fn at_scale(&self, k: usize) -> Image {
        let n = (k / self.scale).max(1);
        let (w, h) = (self.width * n, self.height * n);
        Image { width: w, height: h, bpp: self.bpp, pixels: (0..w * h).map(|i| self.pixels[i / w / n * self.width + i % w / n]).collect(), scale: self.scale * n }
    }
}

/// The image at its own resolution: the Mac art's 2x pixels (scale 2) when the resource carries them, else `decode` (scale 1).
pub fn decode_native(res: &[u8]) -> Option<Image> {
    let (h, w, flags) = (rd16(res, 0)?, rd16(res, 2)?, rd16(res, 4)?);
    if flags & NATIVE == 0 {
        return decode(res);
    }
    let at = 6 + h * w; // the 2x part follows the DOS-size 8-bit pixels
    let (height, width) = (rd16(res, at)?, rd16(res, at + 2)?);
    Some(Image { width, height, bpp: 8, pixels: res.get(at + 4..at + 4 + width * height)?.to_vec(), scale: 2 })
}

/// 6-bit VGA palette entries -> RGB8. Palette resource: u16 id, u8, u8 count, then `count` * (r,g,b) at offset 4.
/// Byte 2 = 0x88: 8-bit entries, count 0 = 256 (the Mac data source's palettes, `crate::mac::palette8`).
pub fn palette(res: &[u8]) -> Option<Vec<[u8; 3]>> {
    if res.get(2) == Some(&0x88) {
        let n = match *res.get(3)? { 0 => 256, n => n as usize };
        return Some(res.get(4..4 + 3 * n)?.chunks(3).map(|v| [v[0], v[1], v[2]]).collect());
    }
    let n = *res.get(3)? as usize;
    let c = res.get(4..4 + 3 * n)?;
    Some(c.chunks(3).map(|v| [0, 1, 2].map(|i| (v[i] as u32 * 255 / 63) as u8)).collect())
}

fn rd16(b: &[u8], o: usize) -> Option<usize> {
    Some(u16::from_le_bytes([*b.get(o)?, *b.get(o + 1)?]) as usize)
}

pub fn decode(res: &[u8]) -> Option<Image> {
    let (height, width, flags) = (rd16(res, 0)?, rd16(res, 2)?, rd16(res, 4)?);
    let (bpp, comp) = (((flags >> 12) & 7) + 1, (flags >> 8) & 15);
    let stride = (width * bpp + 7) / 8;
    let len = stride * height;
    let src = &res[6..];
    let mut out = match comp {
        0 => src.get(..len)?.to_vec(),
        1 | 2 => rle(src, len)?,
        3 | 4 => lzg(src, len)?,
        _ => return None,
    };
    if comp == 2 || comp == 4 {
        // stream order was column-major over a `stride` x `height` byte array
        let mut t = vec![0; len];
        for (k, &b) in out.iter().enumerate() {
            t[(k % height) * stride + k / height] = b;
        }
        out = t;
    }
    let mut pixels = vec![0u8; width * height];
    for y in 0..height {
        for x in 0..width {
            pixels[y * width + x] = if bpp == 8 {
                out[y * stride + x] // the Mac data source's images (`crate::mac::image8`)
            } else if bpp == 4 {
                out[y * stride + x / 2] >> (4 - 4 * (x % 2)) & 15
            } else {
                out[y * stride + x / 8] >> (7 - x % 8) & 1
            };
        }
    }
    Some(Image { width, height, bpp, pixels, scale: 1 })
}

fn rle(src: &[u8], len: usize) -> Option<Vec<u8>> {
    let (mut out, mut i) = (Vec::with_capacity(len), 0);
    while out.len() < len {
        let c = *src.get(i)? as i8;
        i += 1;
        if c >= 0 {
            out.extend_from_slice(src.get(i..i + c as usize + 1)?);
            i += c as usize + 1;
        } else {
            let v = *src.get(i)?;
            i += 1;
            out.extend(std::iter::repeat(v).take(-(c as i32) as usize));
        }
    }
    out.truncate(len);
    Some(out)
}

fn lzg(src: &[u8], len: usize) -> Option<Vec<u8>> {
    let (mut win, mut wp) = ([0u8; 1024], 1024 - 66);
    let (mut out, mut i, mut mask) = (Vec::with_capacity(len), 0usize, 0u16);
    while out.len() < len {
        if mask <= 1 {
            mask = *src.get(i)? as u16 | 0x100;
            i += 1;
        }
        let lit = mask & 1 != 0;
        mask >>= 1;
        if lit {
            let b = *src.get(i)?;
            i += 1;
            out.push(b);
            win[wp] = b;
            wp = (wp + 1) & 1023;
        } else {
            let (a, b) = (*src.get(i)? as usize, *src.get(i + 1)? as usize);
            i += 2;
            let (n, pos) = ((a >> 2) + 3, (a & 3) << 8 | b);
            for k in 0..n {
                let b = win[(pos + k) & 1023];
                out.push(b);
                win[wp] = b;
                wp = (wp + 1) & 1023;
            }
        }
    }
    out.truncate(len);
    Some(out)
}

/// (height, width) in DOS pixels of every image resource `base + i` (i = 0..count) of a character DAT, read from the image
/// headers (the DOS-size part of a `NATIVE` image).
pub fn image_sizes(dat: &crate::dat::Dat, base: u16, count: usize) -> Vec<(u16, u16)> {
    (0..count as u16)
        .map(|i| dat.get(base + i).and_then(|r| Some((rd16(r, 0)? as u16, rd16(r, 2)? as u16))).unwrap_or((0, 0)))
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn at_scale_repeats_pixels() {
        let im = super::Image { width: 2, height: 1, bpp: 8, pixels: vec![1, 2], scale: 1 };
        let d = im.at_scale(2);
        assert_eq!(d.dos_size(), (2.0, 1.0));
        assert_eq!((d.width, d.height, d.scale, d.pixels), (4, 2, 2, vec![1, 1, 2, 2, 1, 1, 2, 2]));
    }
}
