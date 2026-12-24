//! The Macintosh version (1992) as a data source: reads the user's own HFS disk image and converts its levels, sounds, music,
//! tables and colour graphics into the DOS file layout the rest of the engine reads (docs/mac.md). Nothing is written to disk:
//! `Mac::files` returns the DOS-named .DAT / PRINCE.EXE images in memory, `crate::vfs::mount` serves them.
pub mod hfs;
pub mod lzss;
pub mod rsrc;
pub mod shapes;

use crate::exe::Frame;
use rsrc::Rsrc;
use std::collections::BTreeMap;
use std::{io, path::Path};

pub(crate) fn be16(b: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*b.get(o)?, *b.get(o + 1)?]))
}
pub(crate) fn be32(b: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes([*b.get(o)?, *b.get(o + 1)?, *b.get(o + 2)?, *b.get(o + 3)?]))
}

/// The A5 world is 27112 bytes; a file that unpacks to more than this limit is damaged (every zero word in DATA may add up to 65535).
const MAX_GLOBALS: usize = 1 << 20;

/// DATA with the runs of zeros from ZERO put back: after every zero word ZERO gives the number of further zero bytes.
fn unzero(d: &[u8], z: &[u8]) -> Option<Vec<u8>> {
    let (mut out, mut zi) = (Vec::with_capacity(32768), 0);
    for w in d.chunks(2) {
        out.extend_from_slice(w);
        if w == [0, 0] {
            out.resize(out.len() + be16(z, zi)? as usize, 0);
            zi += 2;
        }
        if out.len() > MAX_GLOBALS {
            return None;
        }
    }
    Some(out)
}

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

/// Nominal rate of the Mac's sampled sounds ('snd ' headers say 11127 Hz; 'csnd' carry none).
pub const RATE: u16 = 11127;

/// A sampled instrument of the Mac music (see `Mac::instruments`). `loop_start..loop_end` is the sustain loop (empty = plays once).
#[derive(Clone, Debug, PartialEq)]
pub struct Inst {
    pub rate: f32,
    pub loop_start: u32,
    pub loop_end: u32,
    /// key at which the sample plays at its own speed (INST root, or `base` when the INST has none)
    pub root: u8,
    pub base: u8,
    pub pcm: Vec<u8>,
}

impl Inst {
    /// Decodes a MACSND.DAT resource.
    pub fn parse(r: &[u8]) -> Option<Inst> {
        let le = |o: usize| r.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        Some(Inst { rate: le(0)? as f32, loop_start: le(4)?, loop_end: le(8)?, root: *r.get(12)?, base: *r.get(13)?, pcm: r.get(14..)?.to_vec() })
    }
}

pub struct Mac {
    /// resource fork of the application "Prince of Persia"
    pub app: Rsrc,
    /// Persia(COLOR): resource fork (SHPD / SHPT) and data fork (packed shape blocks)
    pub color: Option<(Rsrc, Vec<u8>)>,
}

impl Mac {
    /// Reads a disk image: a classic HFS volume with the application "Prince of Persia" (found by its LEVL resources, not by
    /// the file name of the image).
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        Self::from_image(&std::fs::read(path)?)
    }

    pub fn from_image(img: &[u8]) -> io::Result<Self> {
        let (files, _) = hfs::files(img).ok_or_else(|| bad("not a readable HFS volume"))?;
        let app = files
            .iter()
            .filter(|f| f.name == "Prince of Persia")
            .find_map(|f| Rsrc::parse(&f.rsrc).filter(|r| r.get(b"LEVL", 0).is_some()))
            .ok_or_else(|| bad("no Prince of Persia application on the volume"))?;
        let color = files.iter().find(|f| f.name == "Persia(COLOR)").and_then(|f| Some((Rsrc::parse(&f.rsrc)?, f.data.clone())));
        Ok(Mac { app, color })
    }

    /// The DOS-named files this source provides (see the module notes). Graphics only with the Persia(COLOR) pack.
    pub fn files(&self) -> BTreeMap<String, Vec<u8>> {
        let mut out = BTreeMap::new();
        let mut put = |name: &str, res: BTreeMap<u16, Vec<u8>>| {
            out.insert(name.to_string(), build_dat(&res));
        };
        put("LEVELS.DAT", self.levels());
        put("DIGISND1.DAT", self.sounds());
        put("MIDISND1.DAT", self.music());
        put("MACSND.DAT", self.instrument_files());
        if let Some(g) = self.graphics() {
            for (name, res) in g {
                put(name, res);
            }
        }
        if let Some(exe) = self.exe() {
            out.insert("PRINCE.EXE".into(), exe);
        }
        out
    }

    /// LEVL 0..15 -> LEVELS.DAT 2000 + n: the Mac record has 17 more bytes after the 2119 shared ones (the guard arrays follow
    /// at 2136 instead of 2119); the DOS tail of 18 bytes is never read and stays 0.
    pub fn levels(&self) -> BTreeMap<u16, Vec<u8>> {
        self.app
            .all(b"LEVL")
            .filter(|(id, m)| (0..16).contains(id) && m.len() == 2304)
            .map(|(id, m)| (2000 + id as u16, [&m[..2119], &m[2136..], &[0u8; 18][..]].concat()))
            .collect()
    }

    /// Digitized effects as DOS sound resources 10000 + n (type 1, rate, count, 0, 8 bits, unsigned samples): 'snd ' 5000 + n
    /// as stored, 'csnd' 5000 + n decompressed (a delta stream). Sound 15 (exit door) loops as in the DOS data (type 0x81).
    pub fn sounds(&self) -> BTreeMap<u16, Vec<u8>> {
        let mut out = BTreeMap::new();
        let mut add = |id: i16, pcm: Vec<u8>| {
            let n = id - 5000;
            if (0..100).contains(&n) && !pcm.is_empty() {
                let mut r = vec![if n == 15 { 0x81 } else { 1 }];
                r.extend(RATE.to_le_bytes());
                r.extend((pcm.len().min(65535) as u16).to_le_bytes());
                r.extend([0, 0, 8]);
                r.extend(&pcm[..pcm.len().min(65535)]);
                out.insert(10000 + n as u16, r);
            }
        };
        for (id, b) in self.app.all(b"snd ") {
            if let Some(p) = snd_pcm(b) {
                add(id, p);
            }
        }
        for (id, b) in self.app.all(b"csnd") {
            if let Some(p) = csnd_pcm(b) {
                add(id, p);
            }
        }
        out
    }

    /// MIDI 4000 + n -> MIDISND resource 10000 + n (type byte 2 + the SMF); the Mac's epilogue 4057 is the DOS cue 56.
    pub fn music(&self) -> BTreeMap<u16, Vec<u8>> {
        let mut out = BTreeMap::new();
        let mut ids: Vec<(i16, &[u8])> = self.app.all(b"MIDI").collect();
        ids.sort_by_key(|&(id, _)| id == 4057); // 4057 last: it replaces a 4056 if there is one
        for (id, b) in ids {
            let n = if id == 4057 { 56 } else { id - 4000 };
            if (0..=56).contains(&n) {
                out.insert(10000 + n as u16, [&[2u8][..], b].concat());
            }
        }
        out
    }

    /// The 28 sampled instruments the music plays (INST 0..27). Each INST names its sample (`snd ` id, not always 6000 + n: several
    /// instruments share one) and a root key (0 = the sample's own base note). The `snd ` header gives the 16.16 sample rate and
    /// the loop points. Instruments without a sample (12 and 25 are dummies) are None.
    pub fn instruments(&self) -> Vec<Option<Inst>> {
        (0..28)
            .map(|n| {
                let i = self.app.get(b"INST", n)?;
                let (sid, root) = (be16(i, 0)? as i16, be16(i, 2)? as i16);
                let s = self.app.get(b"snd ", sid)?;
                let fmt = be16(s, 0)?;
                let ptr = be32(s, if fmt == 1 { 4 + be16(s, 2)? as usize * 6 + 2 } else { 6 } + 4)? as usize;
                let len = be32(s, ptr + 4)? as usize;
                let pcm = s.get(ptr + 22..ptr + 22 + len)?.to_vec();
                let base = *s.get(ptr + 21)?;
                if pcm.is_empty() {
                    return None;
                }
                Some(Inst { rate: (be32(s, ptr + 8)? as f32 / 65536.0).round(), loop_start: be32(s, ptr + 12)?, loop_end: be32(s, ptr + 16)?, root: if root > 0 { root as u8 } else { base }, base, pcm })
            })
            .collect()
    }

    /// MACSND.DAT: instrument n as resource 10000 + n = u32 rate (Hz, LE), u32 loop start, u32 loop end, root key, base note, then
    /// the 8-bit unsigned samples. Absent for the dummies.
    fn instrument_files(&self) -> BTreeMap<u16, Vec<u8>> {
        let enc = |i: &Inst| [&(i.rate.round() as u32).to_le_bytes()[..], &i.loop_start.to_le_bytes(), &i.loop_end.to_le_bytes(), &[i.root, i.base], &i.pcm[..i.pcm.len().min(65000)]].concat();
        self.instruments().iter().enumerate().filter_map(|(n, i)| Some((10000 + n as u16, enc(i.as_ref()?)))).collect()
    }

    /// The application's DATA 0 with the runs of zeros from ZERO 0 put back (CODE 1's start-up loop copies DATA word by word;
    /// after every zero word ZERO gives the number of further zero bytes): the A5 world, A5 = its end.
    pub fn globals(&self) -> Option<Vec<u8>> {
        unzero(self.app.get(b"DATA", 0)?, self.app.get(b"ZERO", 0)?)
    }

    /// A PRINCE.EXE-shaped image with the tables the engine reads (exe.rs), taken from the Mac globals: kid / guard /
    /// cutscene frames (6-byte records, byte 0 unused), sword positions (4-byte records), sound priorities and the
    /// sequences. Offsets are those of the 1992 release (A5 world of 27112 bytes); another build returns None.
    pub fn exe(&self) -> Option<Vec<u8>> {
        let g = self.globals()?;
        if g.len() != 27112 {
            return None;
        }
        let frames = |at: usize, n: usize| -> Vec<Frame> {
            (0..n).map(|i| &g[at + i * 6 + 1..at + i * 6 + 6]).map(|b| Frame { image: b[0], sword: b[1], dx: b[2] as i8, dy: b[3] as i8, flags: b[4] }).collect()
        };
        let sword: Vec<(u8, i8, i8)> = g[7452..7452 + 51 * 4].chunks(4).map(|b| (b[0], b[1] as i8, b[2] as i8)).collect();
        let (starts, code) = sequences(&g, SEQ_CODE_AT)?;
        Some(crate::exe::synthesize(&frames(5243, crate::exe::KID_FRAMES), &frames(6695, crate::exe::GUARD_FRAMES), &frames(6935, crate::exe::CUT_FRAMES), &sword, &g[8922..8922 + 57], &starts, &code, SEQ_CODE_AT))
    }

    /// clut resource -> RGB8 entries (16-bit components, high byte kept).
    pub fn clut(&self, id: i16) -> Option<Vec<[u8; 3]>> {
        let c = self.app.get(b"clut", id)?;
        let n = be16(c, 6)? as usize + 1;
        (0..n).map(|i| Some([be16(c, 10 + i * 8)?, be16(c, 12 + i * 8)?, be16(c, 14 + i * 8)?].map(|v| (v >> 8) as u8))).collect()
    }

    /// The 19 shape blocks of the COLOR pack: block id -> slots (decoded shapes; None = empty slot or undecodable).
    pub fn shape_blocks(&self) -> Option<BTreeMap<i16, Vec<Option<shapes::Shape>>>> {
        let (r, data) = self.color.as_ref()?;
        let mut out = BTreeMap::new();
        for (id, d) in r.all(b"SHPD") {
            // one damaged block loses only its own shapes, not the whole pack
            let (Some(off), Some(packed), Some(size), Some(table)) = (be32(d, 0), be32(d, 4), be32(d, 8), r.get(b"SHPT", id)) else { continue };
            let Some(blob) = data.get(off as usize..(off as usize).saturating_add(packed as usize)).and_then(|p| lzss::shapes(p, size as usize)) else { continue };
            let slots = shapes::split(&blob, table).into_iter().map(|s| s.and_then(shapes::decode)).collect();
            out.insert(id, slots);
        }
        Some(out)
    }

    /// The graphics DATs: every Mac shape at its DOS resource id, halved to the DOS resolution (the COLOR art is drawn at
    /// twice the size), as 8-bit images on clut 2000 (see `image8`), and the palettes as 8-bit palette resources.
    pub fn graphics(&self) -> Option<Vec<(&'static str, BTreeMap<u16, Vec<u8>>)>> {
        let blocks = self.shape_blocks()?;
        let clut = self.clut(2000)?;
        let pal = palette8(&clut);
        // (file, Mac block, DOS id of slot 0, palette ids)
        const MAP: [(&str, i16, &[u16], &[u16]); 18] = [
            ("KID.DAT", 400, &[400], &[400]),
            ("GUARD.DAT", 1750, &[750], &[750]),
            ("SKEL.DAT", 2750, &[750], &[750]),
            ("FAT.DAT", 3750, &[750], &[750]),
            ("SHADOW.DAT", 4750, &[750], &[750]),
            ("VIZIER.DAT", 5750, &[750], &[750]),
            ("PRINCE.DAT", 150, &[150], &[150]),
            ("PRINCE.DAT", 700, &[700], &[700]),
            ("TITLE.DAT", 40, &[40], &[40]),
            ("TITLE.DAT", 50, &[50], &[50]),
            ("PV.DAT", 800, &[800], &[800]),
            ("PV.DAT", 850, &[850], &[850]),
            ("PV.DAT", 900, &[900], &[900]),
            ("PV.DAT", 950, &[950], &[950]),
            ("PV.DAT", 960, &[950], &[]), // Chamber2: slots index-aligned with DOS 950+i (hourglass 953..959, sand 960..962)
            // tiles: slot i is DOS 200 + i or 1200 + i, the one base the DOS sets use for it (`tile_id`)
            ("VDUNGEON.DAT", 1200, &[200, 1200], &[200]),
            ("VPALACE.DAT", 2200, &[200, 1200], &[200]),
            ("VDUNGEON.DAT", 1360, &[360], &[360]),
        ];
        let mut files: BTreeMap<&'static str, BTreeMap<u16, Vec<u8>>> = BTreeMap::new();
        for (file, block, bases, pals) in MAP {
            let f = files.entry(file).or_default();
            for &p in pals {
                f.insert(p, pal.clone());
            }
            for (i, s) in blocks.get(&block).into_iter().flatten().enumerate() {
                let Some(s) = s else { continue };
                let tile;
                let s = if [1200, 2200, 1360].contains(&block) { tile = tile_shape(block, i, s); &tile } else { s };
                let (mut h, mut full) = (halve(s), s.px.clone());
                if block == 150 {
                    // flames, gleam, potions and sparkles stand on black, which the Mac blits as see-through (OR mode, INFERRED);
                    // after the halving, so the DOS-size image stays as it was
                    for px in [&mut h.px, &mut full] {
                        px.iter_mut().filter(|p| p.is_some_and(|v| clut.get(v as usize) == Some(&[0, 0, 0]))).for_each(|p| *p = None);
                    }
                }
                let mut img = image8(&h, Some(&shapes::Shape { px: full, ..*s }));
                if block == 400 {
                    // the prince's body: the header's forward reach (positive dx, halved) rides in the flags' low bits, see `image::shift`
                    // (the guards' sword gaps are within 2 px without it)
                    img[4] |= h.dx.clamp(0, 0x3F) as u8;
                }
                if bases.len() == 2 {
                    f.entry(tile_id(i)).or_insert(img);
                } else {
                    for &b in bases {
                        f.entry(b + i as u16).or_insert_with(|| img.clone());
                    }
                }
            }
        }
        // the palace's wall blocks, and the guard palettes (dungeon / palace) and colours
        let pb: Vec<_> = blocks.get(&2360).into_iter().flatten().enumerate().filter_map(|(i, s)| { let s = tile_shape(2360, i, s.as_ref()?); Some((360 + i as u16, image8(&halve(&s), Some(&s)))) }).collect();
        let vp = files.entry("VPALACE.DAT").or_default();
        vp.insert(360, pal.clone());
        vp.extend(pb);
        for f in ["GUARD1.DAT", "GUARD2.DAT"] {
            files.entry(f).or_default().insert(750, pal.clone());
        }
        files.entry("PRINCE.DAT").or_default().insert(10, self.guard_colours(&clut));
        Some(files.into_iter().collect())
    }

    /// PRINCE.DAT resource 10 for the Mac: guard colours 1..=7 (slice c - 1; colour 0 is the default palette), each a 256-entry palette like `palette8` (8-bit RGB) with the 13 entries from
    /// clut 3000 + c put at index 105 (the game copies clut 3000 + the level's colour byte: CopyPalette(src, dst, 105, 105, 13)).
    fn guard_colours(&self, base: &[[u8; 3]]) -> Vec<u8> {
        let mut out = Vec::new();
        for c in 1..8 {
            let mut p = pal256(base);
            for (k, e) in self.clut(3000 + c).unwrap_or_default().into_iter().enumerate() {
                if let Some(slot) = p.get_mut(GUARD_COLOUR_AT + k) {
                    *slot = e;
                }
            }
            out.extend(p.iter().flatten());
        }
        out
    }
}

pub const GUARD_COLOUR_AT: usize = 105;

/// DOS resource id of tile slot `i` (blocks 1200 / 2200): the DOS VDUNGEON / VPALACE keep each record value under one base only,
/// 1200 + i for 1..=31 (palace arches, balconies, lattices; dungeon skeleton 1230 / 1231), 75..=83 and 86..=91 (mirror, tapestries, big pillar),
/// 101..=123 (chomper and its blood) and 127..=143 (spikes), else 200 + i. Putting every slot under both bases made `tiles::resolve`
/// (1200 + v first) pick 1295 / 1249 for the pillar and the door post, which have no voxel model (`items::COLUMN_IDS` holds
/// 295 / 249): they were drawn as flat boxes whose side faces showed as a second thin rod beside every pillar and post.
pub fn tile_id(i: usize) -> u16 {
    let high = matches!(i, 1..=31 | 75..=83 | 86..=91 | 101..=123 | 127..=143);
    i as u16 + if high { 1200 } else { 200 }
}

/// Palace slots 44 / 45 (VPALACE 244 / 245, the lattice strip the original draws right of a floor, 20 px up: `tiles::back_decor`).
/// On the Mac each is the strip with the floor's sloped right piece below it (64 x 87 / 64 x 95, anchored at the floor line like a
/// floor piece); drawn by the DOS rule the floor piece hung under the strip as a red triangle on the back wall. Only the strip is
/// kept, the DOS image's kind (32 x 14 / 32 x 17 there).
pub const PALACE_STRIP_SLOTS: [usize; 2] = [44, 45];

/// The rows of a shape above its first fully transparent row (the whole shape when there is none).
pub fn strip_only(s: &shapes::Shape) -> shapes::Shape {
    let h = (1..s.h).find(|&y| s.px[y * s.w..][..s.w].iter().all(Option::is_none)).unwrap_or(s.h);
    shapes::Shape { h, px: s.px[..h * s.w].to_vec(), ..*s }
}

/// A tile shape (blocks 1200 / 2200 / 1360 / 2360) in the DOS image's frame. The DOS tile images carry their offset from the draw
/// position as transparent columns on the left (a spike frame starts 9 px in, the torch holder's rod stands at x 15 of 32); the Mac
/// trims them and stores the offset as a negative header dx (the Mac draws at x - dx: spikes -18..-14, holder -21, door post
/// pieces 248 / 285 -36 / -50, lattice lip 1202 -17, palace pillar 295 -9, in 2x px). Those columns are put back, so the images
/// stand where the DOS draw positions expect them instead of up to 25 px to the left. A positive dx (a Mac piece reaching left of
/// the draw position: exit frames, 1 to 6 px of 2x art) cannot be put into an image and is ignored, and so is the Mac's whole exit
/// door 233 (dx -11 / -9), which room.rs centres in the doorway by its width. Palace 244 / 245 keep their strip only, 244 with 8 empty rows below so its band lines up with 245's.
pub fn tile_shape(block: i16, slot: usize, s: &shapes::Shape) -> shapes::Shape {
    let mut s = if block == 2200 && PALACE_STRIP_SLOTS.contains(&slot) { strip_only(s) } else { s.clone() };
    // 245's pointed middle strip ends 8 rows under its band; the images are bottom-anchored, so 244 gets the same 8 empty rows and
    // the two bands (and their ornament rows) line up
    if block == 2200 && slot == 44 {
        s.px.resize((s.h + 8) * s.w, None);
        s.h += 8;
    }
    let pad = if slot == 33 && block != 2360 { 0 } else { (-s.dx).max(0) as usize };
    let w = s.w + pad;
    let px = s.px.chunks(s.w.max(1)).flat_map(|r| std::iter::repeat_n(None, pad).chain(r.iter().copied())).collect();
    shapes::Shape { w, px, dx: s.dx + pad as i16, ..s }
}

/// Start of the sequence bytecode in the globals; the label table (u32 A5-relative pointers, entry 0 unused) follows it at
/// `LABELS_AT`, then one byte per sequence (its label).
const SEQ_CODE_AT: u16 = 23914;
const LABELS_AT: usize = 26316;

/// Mac sequences -> DOS bytecode. The Mac jump is `FF label` (`F7 label` for the feather jump), padded to an even address; the
/// label table gives the target. A label's own spot holds a jump to itself + its length (a jump to the next instruction), which
/// is dropped. Returns the DOS start offsets of sequences 1..=114 and the code, both placed at data-segment offset `at`.
fn sequences(g: &[u8], at: u16) -> Option<(Vec<u16>, Vec<u8>)> {
    let a5 = g.len() as i64;
    let mut labels = vec![0usize];
    while let Some(v) = be32(g, LABELS_AT + 4 * labels.len()) {
        if v < 0xFFFF_0000 {
            break;
        }
        labels.push((a5 + v as i32 as i64) as usize);
    }
    let seq_tab = g.get(LABELS_AT + 4 * labels.len()..)?;
    let (start, end) = (SEQ_CODE_AT as usize, LABELS_AT);
    // pass 1: tokens (mac position, length, kind)
    let mut toks = Vec::new();
    let mut p = start;
    while p < end {
        let b = g[p];
        let n = match b {
            0xFF | 0xF7 => {
                let q = p + 2;
                q + (q & 1) - p
            }
            0xFB | 0xFA | 0xF9 | 0xF3 | 0xF2 => 2,
            0xF8 => 3,
            _ => 1,
        };
        toks.push((p, n));
        p += n;
    }
    let target = |p: usize| labels.get(g[p + 1] as usize).copied().filter(|&t| t != 0);
    // pass 2: new offsets (a dropped fall-through jump takes no bytes), then the code with relocated jumps
    let mut new_at = std::collections::HashMap::new();
    let mut len = 0usize;
    for &(p, n) in &toks {
        new_at.insert(p, at as usize + len);
        len += match g[p] {
            0xFF if target(p) == Some(p + n) => 0,
            0xFF | 0xF7 => 3,
            _ => n,
        };
    }
    new_at.insert(end, at as usize + len);
    let mut code = Vec::with_capacity(len);
    for &(p, n) in &toks {
        match g[p] {
            0xFF if target(p) == Some(p + n) => {}
            op @ (0xFF | 0xF7) => {
                let t = *new_at.get(&target(p)?)? as u16;
                code.push(op);
                code.extend(t.to_le_bytes());
            }
            _ => code.extend_from_slice(&g[p..p + n]),
        }
    }
    let starts = (1..=crate::exe::SEQUENCES).map(|s| Some(*new_at.get(labels.get(*seq_tab.get(s)? as usize)?)? as u16)).collect::<Option<Vec<_>>>()?;
    Some((starts, code))
}

/// 'snd ' (format 1 or 2): the sampled sound header the first command points at; samples (8-bit unsigned) after its 22 bytes.
fn snd_pcm(b: &[u8]) -> Option<Vec<u8>> {
    let fmt = be16(b, 0)?;
    let cmds_at = if fmt == 1 { 4 + be16(b, 2)? as usize * 6 + 2 } else { 6 };
    let ptr = be32(b, cmds_at + 4)? as usize;
    let len = be32(b, ptr + 4)? as usize;
    b.get(ptr + 22..ptr + 22 + len).map(|s| s.to_vec())
}

/// 'csnd': u32 length, LZSS; the result has a 36-byte header, then signed 8-bit deltas from the start value 60 (its byte 35).
fn csnd_pcm(b: &[u8]) -> Option<Vec<u8>> {
    let d = lzss::csnd(b.get(4..)?, be32(b, 0)? as usize)?;
    let mut v = *d.get(35)?;
    Some(d.get(36..)?.iter().map(|&x| {
        v = v.wrapping_add(x);
        v
    }).collect())
}

/// A shape halved (2x2 cells -> 1 pixel: the most common opaque index when at least two of the four are opaque).
pub fn halve(s: &shapes::Shape) -> shapes::Shape {
    let (w, h) = (s.w.div_ceil(2), s.h.div_ceil(2));
    let mut px = vec![None; w * h];
    for y in 0..h {
        for x in 0..w {
            let cell: Vec<u8> = [(0, 0), (1, 0), (0, 1), (1, 1)].iter().filter_map(|&(a, b)| if 2 * x + a < s.w && 2 * y + b < s.h { s.px[(2 * y + b) * s.w + 2 * x + a] } else { None }).collect();
            if cell.len() >= 2 {
                px[y * w + x] = cell.iter().copied().max_by_key(|&v| (cell.iter().filter(|&&c| c == v).count(), std::cmp::Reverse(v)));
            }
        }
    }
    shapes::Shape { w, h, dx: s.dx / 2, dy: s.dy / 2, px }
}

/// DOS image resource with 8 bits per pixel, uncompressed (flags 0x7000: bpp - 1 = 7, compression 0). Transparent = 0; a Mac
/// pixel of index 0 (white) is moved to `WHITE`, a copy of entry 0 appended to the palette (`palette8`). With `full` (the shape
/// at the Mac's own 2x size) flags bit 7 (`image::NATIVE`) is set and its u16 height, u16 width and pixels follow
/// (`image::decode_native`).
pub fn image8(s: &shapes::Shape, full: Option<&shapes::Shape>) -> Vec<u8> {
    let mut r = Vec::with_capacity(6 + s.w * s.h);
    let px = |r: &mut Vec<u8>, s: &shapes::Shape| r.extend(s.px.iter().map(|p| match p {
        None => 0,
        Some(0) => WHITE,
        Some(v) => *v,
    }));
    r.extend((s.h as u16).to_le_bytes());
    r.extend((s.w as u16).to_le_bytes());
    r.extend((0x7000u16 | if full.is_some() { crate::image::NATIVE as u16 } else { 0 }).to_le_bytes());
    px(&mut r, s);
    if let Some(f) = full {
        r.extend((f.h as u16).to_le_bytes());
        r.extend((f.w as u16).to_le_bytes());
        px(&mut r, f);
    }
    r
}

/// Palette index that stands for the Mac's colour 0 (0 itself means transparent in the DOS images).
pub const WHITE: u8 = 255;

/// 8-bit palette resource: u16 id (unused), 0x88 (marks 8-bit entries, `image::palette`), count, entries; 256 entries, the
/// clut first, `WHITE` = clut entry 0, entry 0 black.
pub fn palette8(clut: &[[u8; 3]]) -> Vec<u8> {
    let mut r = vec![0, 0, 0x88, 0];
    r.extend(pal256(clut).iter().flatten());
    r
}

fn pal256(clut: &[[u8; 3]]) -> Vec<[u8; 3]> {
    let mut p: Vec<[u8; 3]> = clut.iter().copied().take(255).collect();
    p.resize(255, [0; 3]);
    p[0] = [0; 3]; // index 0 is transparent in the images; the DOS code reads it as the backdrop colour (black)
    p.push(clut.first().copied().unwrap_or([255; 3]));
    p
}

/// DOS .DAT container: u32 index offset, u16 index size, payloads each behind a checksum byte, index at the end.
pub fn build_dat(res: &BTreeMap<u16, Vec<u8>>) -> Vec<u8> {
    let mut out = vec![0u8; 6];
    let mut idx = Vec::new();
    for (&id, p) in res {
        idx.push((id, out.len() as u32, p.len() as u16));
        out.push(!p.iter().fold(0u8, |a, &b| a.wrapping_add(b)));
        out.extend(p);
    }
    let at = out.len() as u32;
    out.extend((idx.len() as u16).to_le_bytes());
    for (id, o, s) in &idx {
        out.extend(id.to_le_bytes());
        out.extend(o.to_le_bytes());
        out.extend(s.to_le_bytes());
    }
    out[..4].copy_from_slice(&at.to_le_bytes());
    out[4..6].copy_from_slice(&(2 + 8 * idx.len() as u16).to_le_bytes());
    out
}

/// A disk image in `dir` (any file name: found by content) with the Mac game, or `dir` itself when it is such a file.
pub fn find_image(dir: &Path) -> Option<std::path::PathBuf> {
    let ok = |p: &Path| std::fs::metadata(p).is_ok_and(|m| m.is_file() && (400_000..200_000_000).contains(&m.len())) && std::fs::read(p).is_ok_and(|d| hfs::is_hfs(&d) && Mac::from_image(&d).is_ok());
    if dir.is_file() {
        return ok(dir).then(|| dir.to_path_buf());
    }
    let mut entries: Vec<_> = std::fs::read_dir(dir).ok()?.filter_map(|e| Some(e.ok()?.path())).collect();
    entries.sort();
    entries.into_iter().find(|p| ok(p))
}

#[cfg(test)]
pub(crate) mod tests;
#[cfg(test)]
mod audit;

#[cfg(test)]
mod unzero_tests {
    use super::unzero;

    #[test]
    fn zero_runs_are_put_back_and_a_damaged_file_is_refused() {
        assert_eq!(unzero(&[1, 2, 0, 0, 3, 4], &[0, 2]).unwrap(), [1, 2, 0, 0, 0, 0, 3, 4]);
        assert!(unzero(&[0, 0], &[]).is_none(), "ZERO ends early");
        // 100 000 zero words each asking for 65 535 more bytes would be about 13 GB: refused at 1 MiB
        let (d, z) = (vec![0u8; 200_000], [0xFFu8; 200_000]);
        assert!(unzero(&d, &z).is_none());
    }
}
