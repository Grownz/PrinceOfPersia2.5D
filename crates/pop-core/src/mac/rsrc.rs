//! Macintosh resource fork reader: header (data offset, map offset, lengths), map with the type list and reference lists.
use super::{be16, be32};
use std::collections::BTreeMap;

pub struct Rsrc(pub BTreeMap<([u8; 4], i16), Vec<u8>>);

impl Rsrc {
    pub fn parse(d: &[u8]) -> Option<Self> {
        let (data_off, map_off) = (be32(d, 0)? as usize, be32(d, 4)? as usize);
        let m = d.get(map_off..)?;
        let tl = be16(m, 24)? as usize;
        let types = be16(m, tl)?.wrapping_add(1) as usize;
        let mut out = BTreeMap::new();
        for i in 0..types {
            let t = m.get(tl + 2 + i * 8..tl + 10 + i * 8)?;
            let (ty, count, refs) = ([t[0], t[1], t[2], t[3]], be16(t, 4)? as usize + 1, be16(t, 6)? as usize);
            for j in 0..count {
                let r = m.get(tl + refs + j * 12..tl + refs + j * 12 + 12)?;
                let id = be16(r, 0)? as i16;
                let off = data_off + (be32(r, 4)? & 0xFF_FFFF) as usize;
                let len = be32(d, off)? as usize;
                out.insert((ty, id), d.get(off + 4..off + 4 + len)?.to_vec());
            }
        }
        Some(Rsrc(out))
    }

    pub fn get(&self, ty: &[u8; 4], id: i16) -> Option<&[u8]> {
        self.0.get(&(*ty, id)).map(|v| v.as_slice())
    }

    /// All resources of one type: (id, bytes) in id order.
    pub fn all<'a>(&'a self, ty: &'a [u8; 4]) -> impl Iterator<Item = (i16, &'a [u8])> + 'a {
        self.0.iter().filter(move |((t, _), _)| t == ty).map(|((_, id), v)| (*id, v.as_slice()))
    }
}
