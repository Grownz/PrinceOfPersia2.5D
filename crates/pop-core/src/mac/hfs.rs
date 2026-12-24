//! Classic HFS volume reader (read-only, just enough for the Prince of Persia disk image).
//! Boot blocks 'LK' at 0, master directory block 'BD' at 1024; files are found in the catalog B-tree's leaf nodes.
use super::{be16, be32};

pub struct File {
    pub name: String,
    /// catalog id of the folder that holds the file
    pub parent: u32,
    pub data: Vec<u8>,
    pub rsrc: Vec<u8>,
}

/// Byte offsets where a raw HFS volume may start inside an image file: plain (0) or behind a DiskCopy 4.2 header (84).
const STARTS: [usize; 2] = [0, 84];

/// True when `img` holds a classic HFS volume (checks the MDB signature only).
pub fn is_hfs(img: &[u8]) -> bool {
    STARTS.iter().any(|&s| img.get(s + 1024..s + 1026) == Some(b"BD"))
}

/// Every file of the volume with both forks, plus the folder names (id -> (parent, name)).
pub fn files(img: &[u8]) -> Option<(Vec<File>, std::collections::HashMap<u32, (u32, String)>)> {
    let vol = &img[*STARTS.iter().find(|&&s| img.get(s + 1024..s + 1026) == Some(b"BD"))?..];
    let m = vol.get(1024..1024 + 162)?;
    let (ab_size, ab_start) = (be32(m, 20)? as usize, be16(m, 28)? as usize);
    // fork bytes from up to three extents (start block, count); the extents overflow file is not read
    let read = |ext: &[u8], size: usize| -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(size.min(vol.len())); // `size` comes from the volume: no gigabyte reserve for a damaged one
        for e in ext.chunks(4) {
            let (s, c) = (be16(e, 0)? as usize, be16(e, 2)? as usize);
            let at = ab_start * 512 + s * ab_size;
            out.extend_from_slice(vol.get(at..at + c * ab_size)?);
        }
        // shortcut: a fork with more than three extents is reported as unreadable; read the extents B-tree if a disk needs it
        (out.len() >= size).then(|| {
            out.truncate(size);
            out
        })
    };
    let cat = read(m.get(150..162)?, be32(m, 146)? as usize)?;
    let node_size = be16(&cat, 14 + 18)? as usize;
    let mut node = be32(&cat, 14 + 10)? as usize; // first leaf
    let (mut files, mut dirs) = (Vec::new(), std::collections::HashMap::new());
    let mut guard = 0;
    while node != 0 && guard < 100_000 {
        guard += 1;
        let nd = cat.get(node * node_size..(node + 1) * node_size)?;
        let n = be16(nd, 10)? as usize;
        for i in 0..n {
            let o = be16(nd, node_size.checked_sub(2 * (i + 1))?)? as usize;
            let kl = *nd.get(o)? as usize;
            if kl == 0 {
                continue;
            }
            let parent = be32(nd, o + 2)?;
            let nl = *nd.get(o + 6)? as usize;
            let name = mac_roman(nd.get(o + 7..o + 7 + nl)?);
            let r = (o + 1 + kl + 1) & !1;
            match nd.get(r)? {
                1 => {
                    dirs.insert(be32(nd, r + 6)?, (parent, name));
                }
                2 => {
                    let (dl, rl) = (be32(nd, r + 26)? as usize, be32(nd, r + 36)? as usize);
                    let data = read(nd.get(r + 74..r + 86)?, dl);
                    let rsrc = read(nd.get(r + 86..r + 98)?, rl);
                    // unreadable forks (overflow extents) leave the file empty instead of failing the volume
                    files.push(File { name, parent, data: data.unwrap_or_default(), rsrc: rsrc.unwrap_or_default() });
                }
                _ => {}
            }
        }
        node = be32(nd, 0)? as usize;
    }
    Some((files, dirs))
}

/// MacRoman to a Rust string (ASCII kept, the rest as '?': the names this reader needs are ASCII).
fn mac_roman(b: &[u8]) -> String {
    b.iter().map(|&c| if c.is_ascii() { c as char } else { '?' }).collect()
}
