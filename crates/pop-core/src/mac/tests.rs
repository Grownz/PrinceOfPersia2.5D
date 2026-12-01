//! Tests on the user's own Mac disk image: POP_MAC_IMG (the image or its folder) or `Original_data_mac/` at the repository
//! root. Without it every test prints "skipping" and passes (CI has no game data).
use super::*;
use crate::dat::Dat;

/// The Mac data, parsed once per test run; None (with a message) when no image is there.
pub(crate) fn open_or_skip() -> Option<&'static Mac> {
    static MAC: std::sync::OnceLock<Option<Mac>> = std::sync::OnceLock::new();
    let m = MAC.get_or_init(|| {
        let p = std::env::var_os("POP_MAC_IMG").map(std::path::PathBuf::from).unwrap_or_else(|| concat!(env!("CARGO_MANIFEST_DIR"), "/../../Original_data_mac").into());
        find_image(&p).and_then(|f| Mac::open(f).ok())
    });
    if m.is_none() {
        eprintln!("skipping: no Mac disk image (set POP_MAC_IMG or put it into Original_data_mac)");
    }
    m.as_ref()
}

fn dos(f: &str) -> Option<Dat> {
    let dir = std::env::var("POP_DATA").unwrap_or_else(|_| format!("{}/../../Original_data", env!("CARGO_MANIFEST_DIR")));
    Dat::open(format!("{dir}/{f}")).ok()
}

#[test]
fn volume_and_resources() {
    let Some(m) = open_or_skip() else { return };
    assert_eq!(m.app.all(b"LEVL").count(), 16);
    assert_eq!(m.app.all(b"MIDI").count(), 24);
    let (r, data) = m.color.as_ref().expect("Persia(COLOR)");
    assert_eq!((r.all(b"SHPD").count(), r.all(b"SHPT").count(), data.len()), (19, 19, 470_375));
    assert_eq!(m.clut(2000).unwrap().len(), 201);
    assert_eq!(m.globals().unwrap().len(), 27112, "DATA 0 + ZERO 0 must fill the A5 world exactly");
}

#[test]
fn levels_match_the_dos_bytes_that_are_read() {
    let Some(m) = open_or_skip() else { return };
    let lv = m.levels();
    assert_eq!(lv.len(), 16);
    let Some(d) = dos("LEVELS.DAT") else { return eprintln!("skipping the DOS comparison: no Original_data") };
    for (id, p) in &lv {
        assert_eq!(p[..2287], d.get(*id).unwrap()[..2287], "level {}", id - 2000);
    }
}

#[test]
fn all_colour_shapes_decode() {
    let Some(m) = open_or_skip() else { return };
    let b = m.shape_blocks().unwrap();
    let (slots, ok): (usize, usize) = b.values().map(|v| (v.len(), v.iter().flatten().count())).fold((0, 0), |a, c| (a.0 + c.0, a.1 + c.1));
    // 820 shapes in 19 blocks, every one ends with its end marker inside its box
    assert_eq!((b.len(), ok), (19, 820), "{slots} slots");
    // the kid's first running frame: a figure about twice the DOS size (DOS KID.DAT 401 is 13 x 34... see the halved check)
    let k = b[&400][1].as_ref().unwrap();
    assert!(k.px.iter().flatten().count() > 200 && k.px.iter().all(|p| p.map_or(true, |v| v <= 200)));
    if let Some(kd) = dos("KID.DAT") {
        let (h, w) = crate::image::image_sizes(&kd, 401, 1)[0];
        let half = halve(k);
        assert!((half.w as i32 - w as i32).abs() <= 3 && (half.h as i32 - h as i32).abs() <= 3, "halved {}x{} vs DOS {w}x{h}", half.w, half.h);
    }
}

#[test]
fn sounds_and_music() {
    let Some(m) = open_or_skip() else { return };
    let s = m.sounds();
    // id 0 (land hard) is a csnd: 1657 samples at 11127 Hz (DOS: 1655 at 11000 Hz)
    let r = &s[&10000];
    assert_eq!((r[0], u16::from_le_bytes([r[1], r[2]]), u16::from_le_bytes([r[3], r[4]]) as usize, r.len() - 8), (1, RATE, 1657, 1657));
    assert_eq!(s[&10015][0], 0x81);
    let mu = m.music();
    // 24 MIDI resources: 4057 takes cue 56 (4056 dropped), 4060 has no DOS cue
    assert_eq!(mu.len(), 22);
    // the digitized effects of the DOS game (0..=23, 44..=49, 51) are all there, plus 38
    assert!((0..=23).chain(44..=49).chain([51, 38]).all(|n| s.contains_key(&(10000 + n))));
    for (id, b) in &mu {
        let smf = crate::midi::Smf::parse(&b[1..]).unwrap_or_else(|| panic!("cue {id}"));
        assert!(smf.secs() > 0.5);
    }
    assert!(mu.values().any(|b| crate::midi::Smf::parse(&b[1..]).unwrap().is_mac()));
}

/// The 28 sampled instruments of the music: dummies 12 and 25, loops inside their samples, root keys set, and the MACSND.DAT copy
/// the app reads decodes to the same data.
#[test]
fn instruments_are_complete() {
    let Some(m) = open_or_skip() else { return };
    let ins = m.instruments();
    assert_eq!(ins.len(), 28);
    assert_eq!(ins.iter().flatten().count(), 26);
    assert!(ins[12].is_none() && ins[25].is_none());
    for (n, i) in ins.iter().enumerate().filter_map(|(n, i)| Some((n, i.as_ref()?))) {
        assert!((1_000..=30_000).contains(&i.pcm.len()), "inst {n} {}", i.pcm.len());
        assert!((10_000.0..=30_000.0).contains(&i.rate), "inst {n} rate {}", i.rate);
        assert!(i.loop_start <= i.loop_end && i.loop_end as usize <= i.pcm.len(), "inst {n} loop {}..{}", i.loop_start, i.loop_end);
        assert!((24..=96).contains(&i.root), "inst {n} root {}", i.root);
    }
    assert_eq!((ins[1].as_ref().unwrap().root, ins[0].as_ref().unwrap().root, ins[0].as_ref().unwrap().base), (48, 60, 60));
    let d = Dat::from_bytes(m.files()["MACSND.DAT"].clone()).unwrap();
    assert_eq!(d.ids().count(), 26);
    assert!(Inst::parse(d.get(10002).unwrap()).unwrap() == ins[2].clone().unwrap());
}

#[test]
fn guard_colour_c_uses_clut_3000_plus_c() {
    let Some(m) = open_or_skip() else { return };
    let base = m.clut(2000).unwrap();
    let g = m.guard_colours(&base);
    assert_eq!(g.len(), 7 * 3 * 256);
    for c in [1usize, 7] {
        let want = m.clut(3000 + c as i16).unwrap();
        let o = 3 * 256 * (c - 1) + 3 * GUARD_COLOUR_AT;
        assert_eq!(&g[o..o + 3 * 13], &want[..13].iter().flatten().copied().collect::<Vec<u8>>()[..], "colour {c}");
    }
}

#[test]
fn tables_and_sequences_match_dos() {
    let Some(m) = open_or_skip() else { return };
    let e = crate::exe::Exe::from_bytes(m.exe().unwrap()).unwrap();
    // every sequence decodes and ends in a jump inside the code
    for n in 1..=crate::exe::SEQUENCES {
        assert!(e.sequence(n).is_some(), "seq {n}");
    }
    let Ok(d) = crate::exe::Exe::open(format!("{}/../../Original_data/PRINCE.EXE", env!("CARGO_MANIFEST_DIR"))) else { return };
    assert_eq!(e.kid_frames(), d.kid_frames());
    assert_eq!(e.cutscene_frames(), d.cutscene_frames());
    assert_eq!(e.guard_frames()[..40], d.guard_frames()[..40]);
    // follow each sequence through its jumps (to a loop or 60 ops) and compare what it does
    let trace = |x: &crate::exe::Exe, n: usize| {
        let (mut out, mut at, mut seen) = (Vec::new(), x.seq_offset(n).unwrap(), std::collections::HashSet::new());
        'run: while out.len() < 60 && seen.insert(at) {
            for op in x.ops_from(at).unwrap() {
                match op {
                    crate::exe::Op::Jmp(t) => {
                        at = t;
                        continue 'run;
                    }
                    crate::exe::Op::JmpIfFeather(_) => out.push(None),
                    o => out.push(Some(o)),
                }
            }
        }
        out
    };
    let differ: Vec<usize> = (1..=crate::exe::SEQUENCES).filter(|&n| trace(&e, n) != trace(&d, n)).collect();
    // only 27 (no caller), 100 (Dx 16 + 3 instead of 15) and 111 (Dx 12 instead of 13) differ; 70 is a loop-unrolling artifact of this trace
    assert!(differ.len() <= 4, "sequences differing from DOS: {differ:?}");
    let (ms, ds) = (e.sound_priorities(), d.sound_priorities());
    assert_eq!(ms.iter().zip(&ds).filter(|(a, b)| a != b).count(), 1, "the Mac lowers sound 24's priority only");
}

#[test]
fn files_cover_what_the_app_opens() {
    let Some(m) = open_or_skip() else { return };
    let f = m.files();
    for n in ["LEVELS.DAT", "PRINCE.EXE", "KID.DAT", "PRINCE.DAT", "GUARD.DAT", "GUARD1.DAT", "GUARD2.DAT", "FAT.DAT", "SKEL.DAT", "VIZIER.DAT", "SHADOW.DAT", "TITLE.DAT", "PV.DAT", "VDUNGEON.DAT", "VPALACE.DAT", "DIGISND1.DAT", "MIDISND1.DAT"] {
        assert!(f.contains_key(n), "{n}");
    }
    let kid = Dat::from_bytes(f["KID.DAT"].clone()).unwrap();
    let im = crate::image::decode(kid.get(401).unwrap()).unwrap();
    assert_eq!(im.bpp, 8);
    let pal = crate::image::palette(kid.get(400).unwrap()).unwrap();
    assert_eq!(pal.len(), 256);
    assert!(im.pixels.iter().any(|&p| p != 0));
}

/// PV.DAT of the Mac: Chamber1 (block 950) and Chamber2 (block 960, index-aligned with DOS 950 + i) give the DOS ids the
/// chamber code reads: the 320 x 200 background 951, the hourglass frames 953..959 and the sand streams 960..962.
#[test]
fn chamber_ids_exist_with_dos_sizes() {
    let Some(m) = open_or_skip() else { return };
    let pv = Dat::from_bytes(m.files()["PV.DAT"].clone()).unwrap();
    let size = |id: u16| crate::image::decode(pv.get(id).unwrap_or_else(|| panic!("PV {id}"))).map(|i| (i.width, i.height));
    assert_eq!(size(951), Some((320, 200)));
    // the 2x art rides along (256 000 bytes: a resource over 64 KiB, see Dat::from_bytes); DOS sizes = ceil(native / 2)
    let n = crate::image::decode_native(pv.get(951).unwrap()).unwrap();
    assert_eq!((n.width, n.height, n.scale, n.dos_size()), (640, 400, 2, (320.0, 200.0)));
    for (name, bytes) in m.files().iter().filter(|(n, _)| n.ends_with(".DAT") && !n.contains("SND") && !n.starts_with("LEVELS")) {
        let d = Dat::from_bytes(bytes.clone()).unwrap();
        for id in d.ids() {
            let (Some(a), Some(b)) = (crate::image::decode(d.get(id).unwrap()), crate::image::decode_native(d.get(id).unwrap())) else { continue };
            if a.pixels.is_empty() {
                continue; // a palette resource
            }
            assert!(b.scale == 2 && a.width == b.width.div_ceil(2) && a.height == b.height.div_ceil(2), "{name} {id}");
        }
    }
    for id in 953..=962 {
        assert!(size(id).is_some(), "PV {id}");
    }
    if let Some(dp) = dos("PV.DAT") {
        for id in 953..=962u16 {
            let (h, w) = crate::image::image_sizes(&dp, id, 1)[0];
            let (mw, mh) = size(id).unwrap();
            assert!((mw as i32 - w as i32).abs() <= 3 && (mh as i32 - h as i32).abs() <= 3, "PV {id}: Mac {mw}x{mh} vs DOS {w}x{h}");
        }
    }
    // throwaway dump for looking at the pictures: POP_DUMP_DIR=<folder> (PPM, never inside the repository)
    if let Some(dir) = std::env::var_os("POP_DUMP_DIR") {
        let pal = crate::image::palette(pv.get(950).unwrap()).unwrap();
        for id in (951..=980u16).filter(|&i| pv.get(i).is_some()) {
            let im = crate::image::decode(pv.get(id).unwrap()).unwrap();
            let mut out = format!("P6\n{} {}\n255\n", im.width, im.height).into_bytes();
            out.extend(im.pixels.iter().flat_map(|&p| if p == 0 { [255, 0, 255] } else { pal[p as usize] }));
            std::fs::write(std::path::Path::new(&dir).join(format!("pv{id}.ppm")), out).unwrap();
            eprintln!("PV {id}: {}x{}", im.width, im.height);
        }
    }
}

/// The tile mapping (docs/mac.md "Graphics"): every VDUNGEON / VPALACE image the DOS files have comes from the Mac slot of the same
/// kind, so its size is the DOS size within 4 px, apart from the listed Mac redraws. Pins the two fixes: palace 244 / 245 are the
/// lattice strip alone (no floor piece under it), and the left offset (negative dx) is put back (spike frames, torch holder,
/// door post pieces, lattice lip would be up to 25 px narrower and stand to the left).
#[test]
fn tile_images_match_the_dos_kind() {
    let Some(m) = open_or_skip() else { return };
    let f = m.files();
    let size = |d: &Dat, id: u16| d.get(id).and_then(crate::image::decode).filter(|i| !i.pixels.is_empty()).map(|i| (i.width as i32, i.height as i32));
    let palace = Dat::from_bytes(f["VPALACE.DAT"].clone()).unwrap();
    let dungeon = Dat::from_bytes(f["VDUNGEON.DAT"].clone()).unwrap();
    // the strip only: 64 x 28 / 64 x 36 rows at 2x (DOS 32 x 14 / 32 x 17)
    assert_eq!((size(&palace, 244), size(&palace, 245)), (Some((32, 14)), Some((32, 18))));
    // both end 4 px under the band (244 padded), so the pointed middle strip's band lines up with the side strip's
    assert_eq!(size(&palace, 245), size(&palace, 325));
    // offsets put back: torch holder rod at x 15 of 32 (DOS), spike frame 1328 starts 9 px in, door post piece 285 25 px in
    assert_eq!(size(&dungeon, 346).map(|s| s.0), Some(22));
    let rod = crate::image::decode(dungeon.get(346).unwrap()).unwrap();
    assert!((0..rod.width).filter(|&x| (0..rod.height).any(|y| rod.pixels[y * rod.width + x] != 0)).min() >= Some(10), "holder padded on the left");
    // Mac redraws of another size (same thing, other drawing): exit door (one image, 234 absent), lintels, stairs, the dungeon holder,
    // the dungeon's wall marks 245 / 324 / 325 and window 326, the chomper's open frames (lower jaw only), its blood (1314..1323) and
    // the unused 284 / 299 (299 and 1314..1323 are not drawn)
    let redrawn: &[(&str, &[u16])] = &[
        ("VDUNGEON", &[233, 238, 240, 245, 299, 324, 325, 326, 344, 346, 1314, 1315, 1316, 1317, 1318, 1319, 1320, 1321, 1322, 1323]),
        ("VPALACE", &[233, 238, 240, 284, 299, 326, 344, 1303, 1304, 1305, 1314, 1315, 1316, 1317, 1318, 1319, 1320, 1321, 1322, 1323]),
    ];
    for (name, mac, skip) in [("VDUNGEON", &dungeon, redrawn[0].1), ("VPALACE", &palace, redrawn[1].1)] {
        let Some(d) = dos(&format!("{name}.DAT")) else { return eprintln!("skipping the DOS comparison: no Original_data") };
        // one base per slot, the DOS one: no Mac image under the base the DOS set does not use (1295 beside 295 made the pillar a flat box)
        for id in mac.ids().filter(|&id| (201..=1351).contains(&id) && size(mac, id).is_some()) {
            let other = if id >= 1200 { id - 1000 } else { id + 1000 };
            assert!(size(&d, other).is_none(), "{name}: Mac {id}, DOS has it as {other}");
        }
        let mut n = 0;
        for id in d.ids().filter(|id| !skip.contains(id) && *id != 200 && *id != 360) {
            let (Some(a), Some(b)) = (size(&d, id), size(mac, id)) else { continue };
            n += 1;
            assert!((a.0 - b.0).abs() <= 4 && (a.1 - b.1).abs() <= 4, "{name} {id}: DOS {a:?} Mac {b:?}");
        }
        assert!(n > 90, "{name}: {n} images compared");
    }
}

/// The Mac's exit doorway between its drawn posts (kid::exit_door_area, px from the ExitLeft cell): its posts are wider than
/// the DOS ones (dungeon left post to + 48, right post from + 77; palace to + 44, from + 79).
#[test]
fn exit_doorway_of_the_mac_frames() {
    let Some(m) = open_or_skip() else { return };
    let f = m.files();
    let area = |n: &str| {
        let d = Dat::from_bytes(f[n].clone()).unwrap();
        let im = |id| crate::image::decode(d.get(id).unwrap()).unwrap();
        crate::kid::exit_door_area(&im(237), &im(239))
    };
    assert_eq!((area("VDUNGEON.DAT"), area("VPALACE.DAT")), ((49, 76), (45, 78)));
}