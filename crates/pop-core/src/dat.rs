//! Reader for Prince of Persia `.DAT` archives.
//! Layout: u32 index offset, then u16 index size; at the index offset: u16 count, count * {u16 id, u32 offset, u16 size}.
//! Each resource is a 1-byte checksum followed by `size` payload bytes.
use std::{collections::BTreeMap, io, path::Path};

pub struct Dat {
    data: Vec<u8>,
    /// resource id -> (offset, size) of the payload (the checksum byte before it is excluded)
    index: BTreeMap<u16, (usize, usize)>,
}

fn u16le(b: &[u8], o: usize) -> io::Result<u16> {
    b.get(o..o + 2).map(|s| u16::from_le_bytes([s[0], s[1]])).ok_or_else(bad)
}
fn u32le(b: &[u8], o: usize) -> io::Result<u32> {
    b.get(o..o + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]])).ok_or_else(bad)
}
fn bad() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "corrupt DAT file")
}

impl Dat {
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        Self::from_bytes(crate::vfs::read(path.as_ref())?)
    }

    pub fn from_bytes(data: Vec<u8>) -> io::Result<Self> {
        let idx = u32le(&data, 0)? as usize;
        let count = u16le(&data, idx)? as usize;
        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            let e = idx + 2 + i * 8;
            entries.push((u16le(&data, e)?, u32le(&data, e + 2)? as usize, u16le(&data, e + 6)? as usize));
        }
        let mut ends: Vec<usize> = entries.iter().map(|e| e.1).chain([idx]).collect();
        ends.sort_unstable();
        let mut index = BTreeMap::new();
        for (id, off, mut size) in entries {
            // a payload over 64 KiB (the Mac source's 2x art, `mac::image8`) keeps only its low 16 bits in the size field: the gap
            // to the next resource (or the index) gives the rest when it is larger by whole multiples of 65536
            let gap = ends.iter().find(|&&o| o > off).map_or(0, |&o| o - off - 1);
            if gap > size && (gap - size) % 65536 == 0 {
                size = gap;
            }
            // the size field counts the payload only; a 1-byte checksum precedes it
            if off + 1 + size > data.len() {
                return Err(bad());
            }
            index.insert(id, (off + 1, size));
        }
        Ok(Self { data, index })
    }

    pub fn ids(&self) -> impl Iterator<Item = u16> + '_ {
        self.index.keys().copied()
    }

    pub fn get(&self, id: u16) -> Option<&[u8]> {
        self.index.get(&id).map(|&(o, s)| &self.data[o..o + s])
    }
}
