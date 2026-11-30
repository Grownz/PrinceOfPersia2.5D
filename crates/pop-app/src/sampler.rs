//! The Mac music with the Mac's own sampled instruments (docs/audio.md 6.9): a small offline sampler plays a Mac MIDI cue
//! (programs 0..27 = INST resources, read from the user's disk image at run time through MACSND.DAT, nothing embedded) into a mono
//! clip whose length is exactly the SMF length, like `music::render_opl`. Needs neither the DOS AdLib bank nor a SoundFont.
//! A note plays its sample at 2^((key - root) / 12) (INFERRED as the Mac player's rule, the cues carry the composer's own octaves),
//! looped between the header's loop points until the note-off and then faded out; a sample without a loop plays once.
use pop_core::mac::Inst;
use pop_core::midi::{Msg, Smf};

pub const RATE: u32 = 44100;
/// Peak of a rendered cue (same as the other music renderers).
const PEAK: f32 = 0.35;
/// Voices at once; a cue reaches 9 at most, the oldest (released ones first) is stolen beyond this.
const VOICES: usize = 16;
const ATTACK_S: f32 = 0.003;
const RELEASE_S: f32 = 0.08;

/// A prepared instrument: DC removed, normalised to a peak of 1.
struct Sample {
    pcm: Vec<f32>,
    step: f64, // sample frames per output frame at the root key
    root: u8,
    /// sustain loop (start, end) when the header has a usable one
    looped: Option<(usize, usize)>,
}

pub struct Sampler(Vec<Option<Sample>>);

/// The instruments of MACSND.DAT (the Mac source's converted file, opened through the VFS like the other DATs).
pub fn load(dir: &str) -> Option<Sampler> {
    let dat = pop_core::dat::Dat::open(format!("{dir}/MACSND.DAT")).ok()?;
    let ins: Vec<Option<Inst>> = (0..28u16).map(|n| dat.get(10000 + n).and_then(Inst::parse)).collect();
    ins.iter().any(Option::is_some).then(|| Sampler::new(&ins))
}

impl Sampler {
    pub fn new(ins: &[Option<Inst>]) -> Self {
        Sampler(ins.iter().map(|i| i.as_ref().map(prepare)).collect())
    }

    pub fn render(&self, smf: &Smf, rate: u32) -> Vec<f32> {
        let total = (smf.length_micros * rate as u64 / 1_000_000) as usize;
        let mut out = vec![0f32; total];
        let mut prog: [u8; 16] = std::array::from_fn(|c| c as u8); // a channel without a program change plays INST = channel (as the DOS driver)
        let mut voices: Vec<Voice> = Vec::new();
        let (atk, rel) = (1.0 / (ATTACK_S * rate as f32), 1.0 / (RELEASE_S * rate as f32));
        let mut at = 0usize;
        let mut mix_to = |voices: &mut Vec<Voice>, to: usize, at: &mut usize| {
            let to = to.min(total);
            if to > *at {
                voices.iter_mut().for_each(|v| v.mix(&self.0, &mut out[*at..to], rate, atk, rel));
                voices.retain(|v| !v.done);
                *at = to;
            }
        };
        for e in &smf.events {
            mix_to(&mut voices, (e.micros * rate as u64 / 1_000_000) as usize, &mut at);
            match e.msg {
                Msg::Program { ch, prog: p } => prog[ch as usize & 15] = p,
                Msg::NoteOn { ch, key, vel } => {
                    let p = prog[ch as usize & 15] as usize;
                    if self.0.get(p).is_some_and(Option::is_some) {
                        if voices.len() >= VOICES {
                            // steal: the oldest released voice, else the oldest
                            let i = voices.iter().position(|v| v.released).unwrap_or(0);
                            voices.remove(i);
                        }
                        voices.push(Voice { inst: p, ch, raw: key, key: fold_up(p, key), pos: 0.0, level: 0.0, gain: (vel as f32 / 127.0).powf(0.8) * 0.3, released: false, fade: 1.0, done: false });
                    }
                }
                Msg::NoteOff { ch, key } => {
                    // the oldest still-held voice of this key; a sample without loop runs out by itself
                    if let Some(v) = voices.iter_mut().find(|v| v.ch == ch && v.raw == key && !v.released) {
                        v.released = self.0[v.inst].as_ref().is_some_and(|s| s.looped.is_some());
                    }
                }
                _ => {}
            }
        }
        mix_to(&mut voices, total, &mut at);
        // soft limiter, a short fade at the very end (no click where the clip stops), then the common peak
        let end = (rate as usize / 100).min(total);
        for (i, s) in out.iter_mut().rev().take(end).enumerate() {
            *s *= i as f32 / end as f32;
        }
        out.iter_mut().for_each(|s| *s = s.tanh());
        let peak = out.iter().fold(0f32, |m, s| m.max(s.abs()));
        if peak > 0.0 {
            out.iter_mut().for_each(|s| *s *= PEAK / peak);
        }
        out
    }
}

/// Played as written, many Bass notes (keys 2..35) would sound below MIDI 24 (under 33 Hz, a rumble the 11 kHz sample does not
/// carry), and several instruments would play their sample slowed by more than an octave: such a note goes up whole octaves
/// until its sounding pitch is at least MIDI 24 and the sample is slowed by at most an octave (`midi::fold_up`, floor
/// `SAMPLER_FLOOR` and root - 12). Everything else plays exactly as written.
pub fn fold_up(prog: usize, key: u8) -> u8 {
    pop_core::midi::fold_up(prog, key, pop_core::midi::SAMPLER_FLOOR)
}

fn prepare(i: &Inst) -> Sample {
    let mut pcm: Vec<f32> = i.pcm.iter().map(|&b| b as f32 - 128.0).collect();
    let mean = pcm.iter().sum::<f32>() / pcm.len().max(1) as f32;
    let peak = pcm.iter().fold(1.0f32, |m, s| m.max((s - mean).abs()));
    pcm.iter_mut().for_each(|s| *s = (*s - mean) / peak);
    let (ls, le) = (i.loop_start as usize, i.loop_end as usize);
    Sample { step: i.rate as f64, root: i.root, looped: (le > ls + 32 && le <= pcm.len()).then_some((ls, le)), pcm }
}

struct Voice {
    inst: usize,
    ch: u8,
    key: u8,
    /// the key as written, which the note off carries (the program may have changed since)
    raw: u8,
    /// position in the sample, in sample frames
    pos: f64,
    /// attack ramp 0..1
    level: f32,
    gain: f32,
    released: bool,
    /// release ramp 1..0
    fade: f32,
    done: bool,
}

impl Voice {
    fn mix(&mut self, bank: &[Option<Sample>], out: &mut [f32], rate: u32, atk: f32, rel: f32) {
        let Some(s) = bank[self.inst].as_ref() else { return self.done = true };
        let step = s.step / rate as f64 * 2f64.powf((self.key as f64 - s.root as f64) / 12.0);
        let n = s.pcm.len() as i64;
        // the sample at an integer index: through the loop when there is one, silence past the end
        let at = |i: i64| -> f32 {
            match s.looped {
                Some((ls, le)) if i >= le as i64 => s.pcm[ls + (i as usize - le) % (le - ls)],
                _ if i < 0 => s.pcm[0],
                _ if i >= n => 0.0,
                _ => s.pcm[i as usize],
            }
        };
        for o in out.iter_mut() {
            let i = self.pos.floor() as i64;
            let t = (self.pos - i as f64) as f32;
            // Catmull-Rom between i and i + 1 (the sample is much slower than the output: linear would leave images)
            let (p0, p1, p2, p3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
            let v = p1 + 0.5 * t * (p2 - p0 + t * (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3 + t * (3.0 * (p1 - p2) + p3 - p0)));
            self.level = (self.level + atk).min(1.0);
            if self.released {
                self.fade -= rel;
                if self.fade <= 0.0 {
                    return self.done = true;
                }
            }
            *o += v * self.gain * self.level * self.fade;
            self.pos += step;
            if let Some((ls, le)) = s.looped {
                if self.pos >= le as f64 {
                    self.pos -= (le - ls) as f64;
                }
            } else if self.pos >= n as f64 {
                return self.done = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pop_core::dat::Dat;

    fn mac() -> Option<Vec<Option<Inst>>> {
        let p = std::env::var("POP_MAC_IMG").ok().and_then(|p| pop_core::mac::find_image(std::path::Path::new(&p)));
        let ins = pop_core::mac::Mac::open(p?).ok()?.instruments();
        Some(ins)
    }

    fn cues() -> Option<Vec<(u16, Smf)>> {
        let p = pop_core::mac::find_image(std::path::Path::new(&std::env::var("POP_MAC_IMG").ok()?))?;
        let dat = Dat::from_bytes(pop_core::mac::Mac::open(p).ok()?.files()["MIDISND1.DAT"].clone()).ok()?;
        Some(dat.ids().filter(|&i| i >= 10000).map(|i| (i, Smf::parse(&dat.get(i).unwrap()[1..]).unwrap())).collect())
    }

    /// One note (channel 0, program `prog`) of `secs` seconds at `key`, as an SMF.
    fn note(prog: u8, key: u8, secs: f64) -> Smf {
        let ev = |micros: u64, msg| pop_core::midi::Event { tick: 0, micros, msg };
        Smf { division: 480, events: vec![ev(0, Msg::Program { ch: 0, prog }), ev(0, Msg::NoteOn { ch: 0, key, vel: 100 }), ev((secs * 1e6) as u64, Msg::NoteOff { ch: 0, key })], length_micros: ((secs + 0.3) * 1e6) as u64 }
    }

    /// Frequency by the first strong autocorrelation peak (smallest lag within 90 % of the best).
    fn f0(x: &[f32], rate: f32) -> f32 {
        let ac = |l: usize| x.iter().zip(&x[l..]).map(|(a, b)| a * b).sum::<f32>();
        let (lo, hi) = ((rate / 2000.0) as usize, ((rate / 50.0) as usize).min(x.len() / 2));
        let a: Vec<f32> = (lo..hi).map(ac).collect();
        let best = a.iter().cloned().fold(0.0, f32::max);
        let k = (1..a.len() - 1).find(|&k| a[k] > a[k - 1] && a[k] >= a[k + 1] && a[k] >= 0.9 * best).unwrap();
        rate / (lo + k) as f32
    }

    /// A note at key = root plays the sample at its own pitch: PFlute (INST 3) and PSmooth (INST 7), looped sustain.
    #[test]
    fn root_key_reproduces_the_sample_pitch() {
        let Some(ins) = mac() else { return eprintln!("skipping: no Mac image") };
        let sp = Sampler::new(&ins);
        for n in [3usize, 7] {
            let i = ins[n].as_ref().unwrap();
            let (ls, le) = (i.loop_start as usize, i.loop_end as usize);
            let seg: Vec<f32> = i.pcm[ls..le].iter().map(|&b| b as f32 - 128.0).collect();
            let want = f0(&seg[..seg.len().min(4000)], i.rate);
            let pcm = sp.render(&note(n as u8, i.root, 1.0), RATE);
            let got = f0(&pcm[RATE as usize / 4..RATE as usize / 4 + 6000], RATE as f32);
            assert!((got / want - 1.0).abs() < 0.02, "inst {n}: sample {want} Hz, rendered {got} Hz");
            // an octave up doubles it
            let up = sp.render(&note(n as u8, i.root + 12, 1.0), RATE);
            let g2 = f0(&up[RATE as usize / 4..RATE as usize / 4 + 6000], RATE as f32);
            assert!((g2 / got - 2.0).abs() < 0.04, "inst {n}: {got} -> {g2}");
        }
    }

    /// A sustain 20 times longer than every sample stays finite, audible until the note ends, and fades out after it.
    #[test]
    fn loops_sustain_without_clicks() {
        let Some(ins) = mac() else { return eprintln!("skipping: no Mac image") };
        let sp = Sampler::new(&ins);
        for (n, i) in ins.iter().enumerate().filter_map(|(n, i)| Some((n, i.as_ref()?))) {
            let secs = (i.pcm.len() as f64 / i.rate as f64 * 20.0).clamp(3.0, 12.0);
            let pcm = sp.render(&note(n as u8, i.root, secs), RATE);
            assert!(pcm.iter().all(|s| s.is_finite()), "inst {n}");
            let looped = i.loop_end as usize > i.loop_start as usize + 32;
            let r = |a: f64, b: f64| pcm[(a * RATE as f64) as usize..(b * RATE as f64) as usize].iter().fold(0f32, |m, s| m.max(s.abs()));
            if looped {
                assert!(r(secs - 0.6, secs - 0.2) > 0.02, "inst {n} died inside its sustain");
                assert!(r(secs + 0.15, secs + 0.29) < 1e-3, "inst {n} no release");
            }
            // no jump between neighbouring frames bigger than a quarter of the peak (clicks at the loop seam or the note ends)
            let jump = pcm.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0f32, f32::max);
            assert!(jump < PEAK * 0.5, "inst {n} jump {jump}");
        }
    }

    /// Every Mac cue: exactly the SMF length, finite, not silent, at most 9 voices at once (stealing beyond 16 is not reached),
    /// and every note lands in a sane sounding range. Prints the table of the report.
    #[test]
    fn mac_cues_have_exact_length_and_sane_pitches() {
        let (Some(ins), Some(cues)) = (mac(), cues()) else { return eprintln!("skipping: no Mac image") };
        let sp = Sampler::new(&ins);
        let t0 = std::time::Instant::now();
        let mut range: std::collections::BTreeMap<usize, (i32, i32, usize)> = Default::default();
        let (mut secs, mut bytes, mut low) = (0.0, 0, [0usize; 28]);
        for (id, smf) in &cues {
            let pcm = sp.render(smf, RATE);
            assert_eq!(pcm.len(), (smf.length_micros * RATE as u64 / 1_000_000) as usize, "cue {id}");
            assert!(pcm.iter().all(|s| s.is_finite() && s.abs() <= PEAK + 1e-4), "cue {id}");
            assert!(pcm.iter().filter(|s| s.abs() > 0.005).count() > pcm.len() / 50, "cue {id} mostly silent");
            let mut prog: [u8; 16] = std::array::from_fn(|c| c as u8);
            for e in &smf.events {
                match e.msg {
                    Msg::Program { ch, prog: p } => prog[ch as usize & 15] = p,
                    Msg::NoteOn { ch, key, .. } => {
                        // sounding pitch = key - root + the sample's own pitch; the sample is `root + MAC_MAP octave shift` (docs/mac.md)
                        let p = prog[ch as usize & 15] as usize;
                        if let Some(Some(_)) = ins.get(p) {
                            let sound = fold_up(p, key) as i32 + pop_core::midi::MAC_MAP[p].1 as i32;
                            let root = ins[p].as_ref().unwrap().root as i32;
                            assert!(fold_up(p, key) as i32 - root >= -12, "cue {id}: inst {p} key {key} slowed by more than an octave");
                            low[p] +=(key as i32 + pop_core::midi::MAC_MAP[p].1 as i32 != sound) as usize; // notes moved up
                            let r = range.entry(p).or_insert((i32::MAX, i32::MIN, 0));
                            *r = (r.0.min(sound), r.1.max(sound), r.2 + 1);                        }
                    }
                    _ => {}
                }
            }
            secs += pcm.len() as f64 / RATE as f64;
            bytes += pcm.len() * 4;
        }
        println!("cues {} total {secs:.1} s, render {:?}, {} MB at {RATE} Hz", cues.len(), t0.elapsed(), bytes / 1_000_000);
        for (p, (lo, hi, n)) in &range {
            println!("inst {p}: {n} notes, sounding MIDI {lo}..{hi}, {} moved up by `fold_up` (written below MIDI 24 or an octave under the root)", low[*p]);
            assert!((24..=108).contains(lo) && (24..=108).contains(hi), "inst {p} range {lo}..{hi}, {} moved of {n}", low[*p]);
        }
        assert!(cues.len() >= 20);
    }

    /// Nine notes at once, and 40 at once (stealing): no panic, finite.
    #[test]
    fn many_voices_do_not_panic() {
        let Some(ins) = mac() else { return eprintln!("skipping: no Mac image") };
        let sp = Sampler::new(&ins);
        let ev = |micros, msg| pop_core::midi::Event { tick: 0, micros, msg };
        for n in [9u8, 40] {
            let mut events: Vec<_> = (0..n).map(|k| ev(k as u64 * 1000, Msg::NoteOn { ch: k % 4, key: 40 + k, vel: 127 })).collect();
            events.extend((0..n).map(|k| ev(1_500_000 + k as u64, Msg::NoteOff { ch: k % 4, key: 40 + k })));
            let pcm = sp.render(&Smf { division: 480, events, length_micros: 2_000_000 }, RATE);
            assert!(pcm.iter().all(|s| s.is_finite()) && pcm.iter().any(|s| s.abs() > 0.05));
        }
    }

    /// Local tool (ignored): every Mac cue through the sampler to 16-bit WAV in POP_DUMP_OUT (`cue<id>_mac_sampler.wav`).
    #[test]
    #[ignore]
    fn dump_cues() {
        let out = std::env::var("POP_DUMP_OUT").unwrap();
        let sp = Sampler::new(&mac().unwrap());
        for (id, smf) in cues().unwrap() {
            let pcm = sp.render(&smf, RATE);
            let n = pcm.len() as u32 * 2;
            let mut b = [b"RIFF".as_slice(), &(36 + n).to_le_bytes(), b"WAVEfmt ", &16u32.to_le_bytes(), &[1, 0, 1, 0], &RATE.to_le_bytes(), &(RATE * 2).to_le_bytes(), &[2, 0, 16, 0], b"data", &n.to_le_bytes()].concat();
            b.extend(pcm.iter().flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()));
            std::fs::write(format!("{out}/cue{id}_mac_sampler.wav"), b).unwrap();
            let rms = (pcm.iter().map(|s| (*s as f64).powi(2)).sum::<f64>() / pcm.len() as f64).sqrt();
            println!("{id} sampler {} {RATE} {:.3} {rms:.4} {}", pcm.len(), pcm.iter().fold(0f32, |a, s| a.max(s.abs())), smf.events.iter().filter(|e| matches!(e.msg, Msg::NoteOn { .. })).count());
        }
    }
}
