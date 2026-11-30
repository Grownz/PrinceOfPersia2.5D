//! Pitch audit of the Mac music (docs/audio.md 6.9.3): every MIDI resource of the image, every channel and program, the three
//! paths (SoundFont GM, OPL with the DOS bank, Mac sampler). Run with `--nocapture` for the table. Skips without POP_MAC_IMG.
use super::tests::open_or_skip;
use crate::midi::{fold_up, Msg, Smf, GM_BASS_FLOOR, MAC_MAP, MAC_ROOT, SAMPLER_FLOOR};

#[test]
fn mac_roots_match_the_image() {
    let Some(m) = open_or_skip() else { return };
    let roots: Vec<u8> = m.instruments().iter().map(|i| i.as_ref().map_or(0, |i| i.root)).collect();
    assert_eq!(roots, MAC_ROOT);
}

/// Per note-on the program in force: (cue, channel, program, written key, key after `fold_up` at `floor`).
fn notes(smf: &Smf, floor: i32) -> Vec<(u8, u8, u8, u8)> {
    let mut prog: [u8; 16] = std::array::from_fn(|c| c as u8);
    let mut out = vec![];
    for e in &smf.events {
        match e.msg {
            Msg::Program { ch, prog: p } => prog[ch as usize & 15] = p,
            Msg::NoteOn { ch, key, .. } => {
                let p = prog[ch as usize & 15];
                out.push((ch, p, key, fold_up(p as usize, key, floor)));
            }
            _ => {}
        }
    }
    out
}

#[test]
fn mac_music_pitch_audit_all_cues_all_paths() {
    let Some(m) = open_or_skip() else { return };
    let sh = |p: u8| MAC_MAP.get(p as usize).map_or(0, |m| m.1 as i32);
    let own = |p: u8| MAC_ROOT[p as usize] as i32 + sh(p); // the sample's own pitch
    let mut n_cues = 0;
    for (id, b) in m.app.all(b"MIDI") {
        let smf = Smf::parse(b).unwrap_or_else(|| panic!("MIDI {id} unparsable"));
        n_cues += 1;
        // nothing that moves a note after the fold: no bend, no controller, no transpose sysex in any cue
        assert!(smf.events.iter().all(|e| !matches!(e.msg, Msg::Bend { .. } | Msg::Control { .. } | Msg::Sysex { .. })), "MIDI {id}");
        // no percussion channel (10) and every program is one of the 28 instruments
        assert!(smf.events.iter().all(|e| match e.msg { Msg::NoteOn { ch, .. } => ch != 9, Msg::Program { prog, .. } => prog < 28, _ => true }), "MIDI {id}");
        let on: Vec<_> = smf.events.iter().filter_map(|e| if let Msg::NoteOn { ch, key, .. } = e.msg { Some((ch, key)) } else { None }).collect();
        for (gm, path, floor) in [(true, "soundfont", GM_BASS_FLOOR), (false, "opl", GM_BASS_FLOOR)] {
            // the path's own output (remap_mac, whatever `is_mac` says): keys of the rewritten file against the independent fold
            let r = smf.remap_mac(gm);
            let got: Vec<i32> = r.events.iter().filter_map(|e| if let Msg::NoteOn { key, .. } = e.msg { Some(key as i32) } else { None }).collect();
            let want: Vec<i32> = notes(&smf, floor).iter().map(|&(_, p, _, k)| k as i32 + sh(p)).collect();
            assert_eq!(got, want, "MIDI {id} {path}");
            let offs = |s: &Smf| s.events.iter().filter(|e| matches!(e.msg, Msg::NoteOff { .. })).count();
            assert_eq!(offs(&r), offs(&smf), "MIDI {id} {path}: note offs");
            for (&(ch, p, key, k), &g) in notes(&smf, floor).iter().zip(&got) {
                assert!(g >= floor && g >= own(p) - 12 && (g - (key as i32 + sh(p))) % 12 == 0, "MIDI {id} {path} ch{ch} prog{p}: key {key} sounds {g}");
                let _ = k;
            }
        }
        // sampler path: floor 24 and the sample slowed by at most an octave (key - root >= -12), whole octaves only
        for (ch, p, key, k) in notes(&smf, SAMPLER_FLOOR) {
            assert!(k as i32 + sh(p) >= SAMPLER_FLOOR && (MAC_ROOT[p as usize] == 0 || k as i32 - MAC_ROOT[p as usize] as i32 >= -12) && (k as i32 - key as i32) % 12 == 0, "MIDI {id} sampler ch{ch} prog{p}: key {key} -> {k}");
        }
        // the table: per cue, lowest sounding pitch (before / after) and notes changed, per path
        let all = |floor| notes(&smf, floor);
        let (gm, sp) = (all(GM_BASS_FLOOR), all(SAMPLER_FLOOR));
        let lo = |v: &[(u8, u8, u8, u8)], after: bool| v.iter().map(|&(_, p, key, k)| (if after { k } else { key }) as i32 + sh(p)).min().unwrap_or(0);
        let chg = |v: &[(u8, u8, u8, u8)]| v.iter().filter(|n| n.2 != n.3).count();
        println!("MIDI {id} is_mac={:<5} notes {:>3} | GM/OPL low {:>2} -> {:>2}, changed {:>3} | sampler low {:>2} -> {:>2}, changed {:>3} | progs {:?}", smf.is_mac(), on.len(), lo(&gm, false), lo(&gm, true), chg(&gm), lo(&sp, false), lo(&sp, true), chg(&sp), { let mut v: Vec<u8> = gm.iter().map(|n| n.1).collect(); v.sort(); v.dedup(); v });
    }
    assert!(n_cues >= 24, "{n_cues} MIDI resources");
    // the cues the game loads: music() = MIDI 4000+n for n 0..=56 (4057 = 56), all of them Mac cues for the remap
    assert!(m.music().len() >= 20);
}
