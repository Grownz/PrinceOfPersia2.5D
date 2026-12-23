//! Standard MIDI file reader for the music resources (type 2 sound resources: the file follows the type byte).
//! Produces one time-ordered event list; times are absolute microseconds through the tempo map.
//! Same walker as tools/sound_inventory (running status, tempo, sysex), now keeping the events.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Msg {
    NoteOff { ch: u8, key: u8 },
    NoteOn { ch: u8, key: u8, vel: u8 },
    Control { ch: u8, num: u8, val: u8 },
    Program { ch: u8, prog: u8 },
    /// 14-bit value, 0x2000 = centre
    Bend { ch: u8, val: u16 },
    /// Channel pressure / key pressure: kept so the driver trace can decide what to ignore.
    Pressure { ch: u8, val: u8 },
    /// The AdLib driver's own sysex: 0 = transpose (signed 7 bit), 1 / 2 = disable / enable channel. Others are dropped.
    Sysex { sub: u8, arg: u8 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Event {
    pub tick: u64,
    pub micros: u64,
    pub msg: Msg,
}

#[derive(Debug, Default, PartialEq)]
pub struct Smf {
    pub division: u16,
    pub events: Vec<Event>,
    /// End of the longest track (End of Track meta), microseconds.
    pub length_micros: u64,
}

impl Smf {
    pub fn secs(&self) -> f64 {
        self.length_micros as f64 / 1e6
    }
    /// Time of the last note-off/note-on, microseconds (the "last note" end, vs the End of Track in `length_micros`).
    pub fn last_note_micros(&self) -> u64 {
        self.events.iter().filter(|e| matches!(e.msg, Msg::NoteOn { .. } | Msg::NoteOff { .. })).map(|e| e.micros).max().unwrap_or(0)
    }
    /// 60 Hz timer steps (the game's clock) for a time.
    pub fn steps60(micros: u64) -> u64 {
        micros * 60 / 1_000_000
    }

    pub fn parse(d: &[u8]) -> Option<Smf> {
        let be16 = |o: usize| d.get(o..o + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
        let be32 = |o: usize| d.get(o..o + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize);
        if d.get(0..4)? != b"MThd" {
            return None;
        }
        let division = be16(12)?;
        if division & 0x8000 != 0 || division == 0 {
            return None; // SMPTE timing: not used by the game
        }
        let mut tempos: Vec<(u64, u32)> = vec![];
        let mut raw: Vec<(u64, Msg)> = vec![];
        let mut end = 0u64;
        let mut o = 8 + be32(4)?;
        while let (Some(b"MTrk"), Some(len)) = (d.get(o..o + 4), be32(o + 4)) {
            let t = d.get(o + 8..o + 8 + len)?;
            let (mut p, mut tick, mut status) = (0usize, 0u64, 0u8);
            while p < t.len() {
                tick += vlq(t, &mut p)? as u64;
                let mut b = *t.get(p)?;
                if b >= 0x80 {
                    p += 1;
                    status = b;
                } else {
                    b = status;
                }
                match b {
                    0xFF => {
                        let ty = *t.get(p)?;
                        p += 1;
                        let n = vlq(t, &mut p)? as usize;
                        let data = t.get(p..p + n)?;
                        p += n;
                        match ty {
                            0x51 if n == 3 => tempos.push((tick, u32::from_be_bytes([0, data[0], data[1], data[2]]))),
                            0x2F => break,
                            _ => {}
                        }
                    }
                    0xF0 | 0xF7 => {
                        let n = vlq(t, &mut p)? as usize;
                        let s = t.get(p..p + n)?;
                        p += n;
                        // the driver accepts only `00 00 34 <00|01> sub arg` (docs/audio.md 6.4.6)
                        if let [0, 0, 0x34, 0 | 1, sub, arg, ..] = *s {
                            raw.push((tick, Msg::Sysex { sub, arg }));
                        }
                    }
                    0x80..=0xEF => {
                        let ch = b & 15;
                        let n = if matches!(b >> 4, 0xC | 0xD) { 1 } else { 2 };
                        let a = t.get(p..p + n)?;
                        p += n;
                        let msg = match b >> 4 {
                            0x8 => Msg::NoteOff { ch, key: a[0] },
                            0x9 if a[1] == 0 => Msg::NoteOff { ch, key: a[0] },
                            0x9 => Msg::NoteOn { ch, key: a[0], vel: a[1] },
                            0xA => Msg::Pressure { ch, val: a[1] },
                            0xB => Msg::Control { ch, num: a[0], val: a[1] },
                            0xC => Msg::Program { ch, prog: a[0] },
                            0xD => Msg::Pressure { ch, val: a[0] },
                            _ => Msg::Bend { ch, val: (a[0] as u16 & 0x7F) | ((a[1] as u16 & 0x7F) << 7) },
                        };
                        raw.push((tick, msg));
                    }
                    _ => return None,
                }
            }
            end = end.max(tick);
            o += 8 + len;
        }
        tempos.sort_by_key(|&(t, _)| t);
        let to_micros = |tick: u64| {
            let (mut us, mut at, mut tempo) = (0f64, 0u64, 500_000u32);
            for &(t, u) in tempos.iter().filter(|&&(t, _)| t <= tick) {
                us += (t - at) as f64 * tempo as f64 / division as f64;
                (at, tempo) = (t, u);
            }
            (us + (tick - at) as f64 * tempo as f64 / division as f64).round() as u64
        };
        raw.sort_by_key(|&(t, _)| t); // stable: tracks keep their order within a tick
        let events = raw.into_iter().map(|(tick, msg)| Event { tick, micros: to_micros(tick), msg }).collect();
        Some(Smf { division, events, length_micros: to_micros(end) })
    }
}


/// Mac version: the cues' program numbers 0..27 are the game's 28 sampled INST resources (docs/audio.md, mac.md).
/// (General MIDI program, octave shift of the sounding pitch against the key, AdLib bank patch of the DOS driver).
/// Shift = pitch of the sample minus its root key, rounded to octaves (`u` rows are unpitched or unreliable: 0). GM and AdLib
/// picks are by instrument name and by the DOS role of the patch (INFERRED, not listened to).
pub const MAC_MAP: [(u8, i8, u8); 28] = [
    (104, -12, 14), (104, 12, 1), (33, -12, 2), (73, 0, 6), (47, 0, 4), (14, 0, 5), (73, 0, 9), (89, 0, 6), (104, 0, 14), (104, 12, 1),
    (46, 12, 14), (20, 0, 12), (0, 0, 0), (61, 0, 8), (89, 0, 13), (117, 0, 15), (61, 0, 8), (73, 0, 9), (73, 12, 9), (73, 12, 9),
    (42, -12, 6), (42, 0, 6), (14, 0, 5), (38, -12, 2), (46, 0, 14), (0, 0, 0), (73, 12, 1), (46, 0, 14),
];

impl Smf {
    /// A Mac cue: a program change >= 18 (DOS files only use the 18 AdLib patches).
    pub fn is_mac(&self) -> bool {
        self.events.iter().any(|e| matches!(e.msg, Msg::Program { prog, .. } if prog >= 18))
    }
    /// Rewrites a Mac cue into the shape the DOS paths play unchanged: programs become AdLib patch indices (`gm` = General MIDI
    /// programs for the SoundFont path, which then must not go through GM_MAP), keys carry the instrument's octave shift, and
    /// the file gets transpose +12 (equal to General MIDI pitch, see `render_sf`). Channels without a program change use the
    /// program = channel default of the DOS driver.
    pub fn remap_mac(&self, gm: bool) -> Smf {
        let pick = |p: u8| MAC_MAP.get(p as usize).map_or(0, |m| if gm { m.0 } else { m.2 });
        let shift = |p: u8| MAC_MAP.get(p as usize).map_or(0, |m| m.1 as i32);
        let fold = |p: u8, key: u8| fold_up(p as usize, key, GM_BASS_FLOOR);
        let mut prog: [u8; 16] = std::array::from_fn(|c| c as u8);
        // (ch, key) -> the shifted keys of its sounding notes, oldest first, so a note off follows a program change (and the same
        // key struck twice releases the two notes in turn)
        let mut held: std::collections::HashMap<(u8, u8), Vec<u8>> = std::collections::HashMap::new();
        let mut events = vec![Event { tick: 0, micros: 0, msg: Msg::Sysex { sub: 0, arg: 12 } }];
        events.extend((0..16u8).map(|ch| Event { tick: 0, micros: 0, msg: Msg::Program { ch, prog: pick(ch) } }));
        for e in &self.events {
            let msg = match e.msg {
                Msg::Program { ch, prog: p } => {
                    prog[ch as usize & 15] = p;
                    Msg::Program { ch, prog: pick(p) }
                }
                Msg::NoteOn { ch, key, vel } => {
                    let p = prog[ch as usize & 15];
                    let k = (fold(p, key) as i32 + shift(p)).clamp(0, 127) as u8;
                    held.entry((ch, key)).or_default().push(k);
                    Msg::NoteOn { ch, key: k, vel }
                }
                Msg::NoteOff { ch, key } => Msg::NoteOff { ch, key: held.get_mut(&(ch, key)).filter(|v| !v.is_empty()).map_or(key, |v| v.remove(0)) },
                Msg::Control { .. } | Msg::Bend { .. } | Msg::Pressure { .. } | Msg::Sysex { .. } => continue, // ignored by the driver anyway
            };
            events.push(Event { msg, ..*e });
        }
        Smf { division: self.division, events, length_micros: self.length_micros }
    }
}

/// Lowest sounding key of a GM bass (E1): `remap_mac` folds notes below it up by octaves (SoundFont and OPL paths).
pub const GM_BASS_FLOOR: i32 = 28;
/// Lowest sounding key of the Mac sampler path (its own floor: the 11 kHz Bass sample carries nothing under MIDI 24).
pub const SAMPLER_FLOOR: i32 = 24;

/// Root key of each of the 28 Mac INST samples (the key at which the sample plays at its own speed; 12 and 25 are dummies: 0).
/// Read from the image (`Mac::instruments`), checked against it by the test `mac_roots_match_the_image`.
pub const MAC_ROOT: [u8; 28] = [60, 48, 48, 60, 60, 72, 67, 48, 60, 48, 48, 60, 0, 55, 48, 72, 55, 60, 60, 60, 72, 60, 72, 48, 60, 0, 60, 60];

/// A Mac note that would sound below the instrument's floor goes up whole octaves until it does not; everything else is
/// unchanged. The floor is the path's (`GM_BASS_FLOOR` / `SAMPLER_FLOOR`) or, when higher, one octave under the instrument's own
/// sampled pitch (root + the octave shift of `MAC_MAP`): the sampler never stretches a sample down by more than an octave, and
/// the GM / OPL voices stay as near to the sample's register. The sounding pitch of a key is key + the `MAC_MAP` shift.
pub fn fold_up(prog: usize, key: u8, floor: i32) -> u8 {
    let shift = MAC_MAP.get(prog).map_or(0, |m| m.1 as i32);
    let floor = floor.max(MAC_ROOT.get(prog).map_or(0, |&r| if r > 0 { r as i32 + shift - 12 } else { 0 }));
    let mut k = key as i32;
    while k + shift < floor && k < 115 {
        k += 12;
    }
    k as u8
}

fn vlq(d: &[u8], p: &mut usize) -> Option<u32> {
    let mut v = 0u32;
    for _ in 0..4 {
        let b = *d.get(*p)?;
        *p += 1;
        v = (v << 7) | (b & 0x7F) as u32;
        if b < 0x80 {
            return Some(v);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Format 0, 480 ticks, one track: tempo 500000, program 3, note on 60 at 0, off at 480, End of Track at 960.
    fn tiny() -> Vec<u8> {
        let mut t = vec![0, 0xFF, 0x51, 3, 0x07, 0xA1, 0x20, 0, 0xC0, 3, 0, 0x90, 60, 100, 0x83, 0x60, 0x80, 60, 0, 0x83, 0x60, 0xFF, 0x2F, 0];
        let mut d = b"MThd".to_vec();
        d.extend([0, 0, 0, 6, 0, 0, 0, 1, 0x01, 0xE0]);
        d.extend(b"MTrk");
        d.extend((t.len() as u32).to_be_bytes());
        d.append(&mut t);
        d
    }

    #[test]
    fn walks_events_and_times() {
        let s = Smf::parse(&tiny()).unwrap();
        assert_eq!(s.events.len(), 3);
        assert_eq!(s.events[1].msg, Msg::NoteOn { ch: 0, key: 60, vel: 100 });
        assert_eq!((s.events[2].tick, s.events[2].micros), (480, 500_000));
        assert_eq!(s.length_micros, 1_000_000);
        assert_eq!(Smf::steps60(s.length_micros), 60);
        assert_eq!(s.last_note_micros(), 500_000);
    }

    #[test]
    fn running_status_and_velocity_zero() {
        let t = [0, 0x90, 60, 100, 0, 62, 100, 0, 62, 0, 0, 0xFF, 0x2F, 0];
        let mut d = b"MThd".to_vec();
        d.extend([0, 0, 0, 6, 0, 0, 0, 1, 0x01, 0xE0]);
        d.extend(b"MTrk");
        d.extend((t.len() as u32).to_be_bytes());
        d.extend(t);
        let s = Smf::parse(&d).unwrap();
        let m: Vec<_> = s.events.iter().map(|e| e.msg).collect();
        assert_eq!(m[1], Msg::NoteOn { ch: 0, key: 62, vel: 100 });
        assert_eq!(m[2], Msg::NoteOff { ch: 0, key: 62 });
        assert!(Smf::parse(b"RIFF").is_none());
    }

    #[test]
    fn game_music_lengths_match_inventory() {
        if crate::no_game_data() { return; }
        let d = crate::dat::Dat::open(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Original_data/MIDISND2.DAT")).unwrap();
        // docs/audio.md 3.1: sound 54 = 24.29 s
        let s = Smf::parse(&d.get(10054).unwrap()[1..]).unwrap();
        assert!((s.secs() - 24.29).abs() < 0.01, "{}", s.secs());
        // a Mac cue carries INST programs 0..27: after the remap they are AdLib patches again
        let s = if s.is_mac() { s.remap_mac(false) } else { s };
        assert!(s.events.iter().all(|e| match e.msg { Msg::Program { prog, .. } => prog < 18, _ => true }));
    }

    #[test]
    fn mac_remap_programs_shift_and_note_off() {
        // channel 0: Mac program 2 (Bass: AdLib 2, GM 33, shift -12), key 60 on, program 20 (Cello C3, shift -12) mid-note, key 60 off
        let ev = |msg| Event { tick: 0, micros: 0, msg };
        let s = Smf { division: 480, events: vec![ev(Msg::Program { ch: 0, prog: 2 }), ev(Msg::NoteOn { ch: 0, key: 60, vel: 90 }), ev(Msg::Program { ch: 0, prog: 18 }), ev(Msg::NoteOff { ch: 0, key: 60 })], length_micros: 1 };
        assert!(s.is_mac());
        let m = s.remap_mac(false).events.into_iter().map(|e| e.msg).collect::<Vec<_>>();
        assert!(m.contains(&Msg::NoteOn { ch: 0, key: 48, vel: 90 }) && m.contains(&Msg::NoteOff { ch: 0, key: 48 }) && m.contains(&Msg::Program { ch: 0, prog: 9 }));
        assert!(s.remap_mac(true).events.iter().any(|e| e.msg == Msg::Program { ch: 0, prog: 33 }));
    }

    /// The same key struck twice on a channel with a program change between: the two note offs release the two notes in turn.
    #[test]
    fn mac_remap_pairs_two_notes_of_the_same_key() {
        let ev = |msg| Event { tick: 0, micros: 0, msg };
        for (p1, p2) in (2u8..28).flat_map(|a| (2u8..28).map(move |b| (a, b))) {
            let s = Smf {
                division: 480,
                events: vec![
                    ev(Msg::Program { ch: 0, prog: p1 }),
                    ev(Msg::NoteOn { ch: 0, key: 60, vel: 90 }),
                    ev(Msg::Program { ch: 0, prog: p2 }),
                    ev(Msg::NoteOn { ch: 0, key: 60, vel: 90 }),
                    ev(Msg::NoteOff { ch: 0, key: 60 }),
                    ev(Msg::NoteOff { ch: 0, key: 60 }),
                ],
                length_micros: 1,
            };
            let m = s.remap_mac(false).events;
            let keys = |on: bool| m.iter().filter_map(|e| match e.msg { Msg::NoteOn { key, .. } if on => Some(key), Msg::NoteOff { key, .. } if !on => Some(key), _ => None }).collect::<Vec<_>>();
            assert_eq!(keys(true), keys(false), "programs {p1} then {p2}");
        }
    }

    /// The fold: whole octaves only, up to the floor of the path or (higher) one octave under the sample's own pitch; the data
    /// check over every Mac cue and path is `mac::audit` (needs the image).
    #[test]
    fn fold_up_floors() {
        assert_eq!(fold_up(30, 60, GM_BASS_FLOOR), 60); // not a Mac instrument: only the path floor
        assert_eq!(fold_up(2, 16, GM_BASS_FLOOR), 40); // Bass (shift -12): 16 -> sounds 4 -> raised to 28 at least
        assert_eq!(fold_up(2, 40, GM_BASS_FLOOR), 40); // already above
        assert_eq!(fold_up(15, 55, GM_BASS_FLOOR), 67); // melodic tom, root 72: no more than an octave under it (60)
        assert_eq!(fold_up(2, 40, 24), 40);
    }
}
