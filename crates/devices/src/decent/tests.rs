//! Expected values come from the Decent Sampler plug-in, rendering the same presets
//! (docs/decent-sampler.md).

use super::disk::{HEAD, RING};
use super::{ID_PREFIX, create, entries, id_for, resolve, samples, set_roots};
use soundcraft_dsp::Plugin;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Output of a full-scale mono sample in the middle: Decent Sampler's level times the pan law.
const CENTER: f32 = 0.5 * 1.539_927 * std::f32::consts::FRAC_1_SQRT_2;

pub(crate) fn wav(path: &Path, channels: u16, bits: u16, frames: &[f32], looped: Option<(u32, u32)>) {
    let mut data = Vec::new();
    for v in frames {
        for _ in 0..channels {
            match bits {
                16 => data.extend(((v * 32767.0) as i16).to_le_bytes()),
                24 => data.extend(&((v * 8_388_607.0) as i32).to_le_bytes()[..3]),
                _ => data.extend(v.to_le_bytes()),
            }
        }
    }
    let fmt_tag: u16 = if bits == 32 { 3 } else { 1 };
    let block = channels * bits / 8;
    let mut body = b"WAVEfmt ".to_vec();
    body.extend(16u32.to_le_bytes());
    body.extend(fmt_tag.to_le_bytes());
    body.extend(channels.to_le_bytes());
    body.extend(48_000u32.to_le_bytes());
    body.extend((48_000 * u32::from(block)).to_le_bytes());
    body.extend(block.to_le_bytes());
    body.extend(bits.to_le_bytes());
    body.extend(b"data");
    body.extend((data.len() as u32).to_le_bytes());
    body.extend(&data);
    if let Some((s, e)) = looped {
        let mut smpl = vec![0u32; 9];
        smpl[7] = 1;
        smpl.extend([0, 0, s, e, 0, 0]);
        body.extend(b"smpl");
        body.extend(((smpl.len() * 4) as u32).to_le_bytes());
        body.extend(smpl.iter().flat_map(|x| x.to_le_bytes()));
    }
    let mut out = b"RIFF".to_vec();
    out.extend((body.len() as u32).to_le_bytes());
    out.extend(body);
    std::fs::write(path, out).unwrap();
}

/// A temporary library folder.
struct Lib(PathBuf);

impl Lib {
    fn new(name: &str) -> Lib {
        let dir = std::env::temp_dir().join(format!("backline-dslib-{name}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Samples")).unwrap();
        Lib(dir)
    }

    /// A constant, short enough to load whole (about a second).
    fn dc(&self, name: &str, value: f32) {
        wav(&self.0.join("Samples").join(name), 1, 32, &vec![value; (HEAD + RING) as usize], None);
    }

    /// Frame `i` holds `i / 1e6`: the output shows where a voice reads.
    fn index(&self, name: &str, frames: u64, looped: Option<(u32, u32)>) {
        let v: Vec<f32> = (0..frames).map(|i| i as f32 / 1.0e6).collect();
        wav(&self.0.join("Samples").join(name), 1, 32, &v, looped);
    }

    /// Writes a preset; returns its (absolute) id.
    fn preset(&self, name: &str, body: &str) -> String {
        let path = self.0.join(format!("{name}.dspreset"));
        std::fs::write(&path, format!("<DecentSampler minVersion=\"1.0.0\">{body}</DecentSampler>")).unwrap();
        format!("{ID_PREFIX}{}", path.display())
    }
}

impl Drop for Lib {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

fn instrument(id: &str) -> Box<dyn Plugin> {
    let mut p = create(id).unwrap();
    p.prepare(48_000.0, 512, 2);
    for _ in 0..5000 {
        if samples(id).loading == 0 {
            return p;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("samples of {id} never loaded");
}

const ON: u8 = 0x90;
const OFF: u8 = 0x80;
const CC: u8 = 0xB0;

/// Renders `secs`; events are (seconds, MIDI message). `pace` gives the disk thread time.
fn render(p: &mut dyn Plugin, events: &[(f32, [u8; 3])], secs: f32, pace: bool) -> [Vec<f32>; 2] {
    let total = (secs * 48_000.0) as usize;
    let mut out = [Vec::with_capacity(total), Vec::with_capacity(total)];
    let mut io = vec![vec![0.0; 512]; 2];
    let mut pos = 0;
    while pos < total {
        for (t, msg) in events {
            let at = (t * 48_000.0).round() as usize;
            if (pos..pos + 512).contains(&at) {
                p.midi(at - pos, *msg);
            }
        }
        p.process(&mut io, 512);
        for (o, c) in out.iter_mut().zip(&io) {
            o.extend_from_slice(c);
        }
        pos += 512;
        if pace {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    out
}

fn at(ch: &[f32], secs: f32) -> f32 {
    ch.get((secs * 48_000.0).round() as usize).copied().unwrap_or(f32::NAN)
}

fn close(a: f32, b: f32, tol: f32) -> bool {
    (a - b).abs() <= tol
}

#[test]
fn levels_match_decent_sampler() {
    let lib = Lib::new("levels");
    lib.dc("dc.wav", 0.5);
    let level = |groups: &str, group: &str, sample: &str, vel: u8| {
        let body = format!(
            r#"<groups {groups}><group {group}><sample path="Samples/dc.wav" rootNote="60" {sample}/></group></groups>"#
        );
        let id = lib.preset(&format!("l{}", body.len() * 131 + usize::from(vel)), &body);
        let mut p = instrument(&id);
        let [l, r] = render(p.as_mut(), &[(0.01, [ON, 60, vel])], 0.1, false);
        (at(&l, 0.05), at(&r, 0.05))
    };
    // Numbers the plug-in printed for the same presets.
    let cases: &[(&str, &str, &str, u8, f32, f32)] = &[
        ("", "", "", 127, 0.272_223, 0.272_223),
        ("", "", "", 64, 0.136_12, 0.136_12),
        ("", "", "", 96, 0.205_243, 0.205_243),
        ("", "", "", 1, 0.002_127, 0.002_127),
        ("", r#"ampVelTrack="0.5""#, "", 32, 0.170_142, 0.170_142),
        (r#"volume="-6dB""#, "", "", 127, 0.136_435, 0.136_435),
        (r#"volume="0.5""#, r#"volume="0.5""#, r#"volume="0.5""#, 127, 0.034_028, 0.034_028),
        ("", r#"modVolume="0.5""#, "", 127, 0.136_112, 0.136_112),
        ("", "", r#"pan="-50""#, 127, 0.355_677, 0.147_326),
        ("", "", r#"pan="100""#, 127, 0.0, 0.384_982),
        (r#"pan="-100""#, r#"pan="100""#, "", 127, 0.0, 0.384_982),
    ];
    for (groups, group, sample, vel, want_l, want_r) in cases {
        let (l, r) = level(groups, group, sample, *vel);
        assert!(
            close(l, *want_l, 2e-5) && close(r, *want_r, 2e-5),
            "{groups} {group} {sample} vel {vel}: {l} {r}, want {want_l} {want_r}"
        );
    }
}

#[test]
fn velocity_layers_round_like_decent_sampler() {
    let lib = Lib::new("layers");
    for k in 1..=4 {
        lib.dc(&format!("k{k}.wav"), 0.01 * k as f32);
    }
    let zones: String = [(1, 31, 1), (32, 63, 2), (64, 95, 3), (96, 127, 4)]
        .iter()
        .map(|(lo, hi, k)| format!(r#"<sample path="Samples/k{k}.wav" rootNote="60" loVel="{lo}" hiVel="{hi}"/>"#))
        .collect();
    let id = lib.preset("layers", &format!(r#"<groups><group ampVelTrack="0" release="0">{zones}</group></groups>"#));
    let mut p = instrument(&id);
    // Decent Sampler matches velocity - 1 (127 stays 127): velocity 1 plays nothing.
    for (vel, layer) in
        [(1u8, 0.0f32), (2, 1.0), (32, 1.0), (33, 2.0), (64, 2.0), (65, 3.0), (96, 3.0), (97, 4.0), (127, 4.0)]
    {
        let [l, _] = render(p.as_mut(), &[(0.0, [ON, 60, vel]), (0.02, [OFF, 60, 0])], 0.05, false);
        assert!(close(at(&l, 0.01) / CENTER / 0.01, layer, 1e-3), "velocity {vel}: {}", at(&l, 0.01) / CENTER / 0.01);
    }
}

#[test]
fn envelopes_follow_decent_samplers_curves() {
    let lib = Lib::new("env");
    lib.dc("dc.wav", 1.0);
    let shape = |group: &str, events: &[(f32, [u8; 3])], times: &[f32]| -> Vec<f32> {
        let id = lib.preset(
            &format!("e{}", group.len() * 7 + times.len()),
            &format!(r#"<groups><group {group}><sample path="Samples/dc.wav" rootNote="60"/></group></groups>"#),
        );
        let mut p = instrument(&id);
        let [l, _] = render(p.as_mut(), events, 1.2, false);
        times.iter().map(|t| at(&l, *t) / CENTER).collect()
    };
    let note = [(0.0, [ON, 60, 127]), (0.1, [OFF, 60, 0])];
    // The plug-in's release curve (1 s, default curve 100), sampled every 0.1.
    let release = shape(r#"release="1""#, &note, &[0.2, 0.3, 0.6, 1.0]);
    for (got, want) in release.iter().zip([0.644_339, 0.419_156, 0.121_260, 0.013_174]) {
        assert!(close(*got, want, 0.002), "release: {release:?}");
    }
    let linear = shape(r#"release="1" releaseCurve="0""#, &note, &[0.35, 0.6]);
    assert!(close(linear[0], 0.75, 0.002) && close(linear[1], 0.5, 0.002), "{linear:?}");
    let attack = shape(r#"attack="0.5""#, &[(0.0, [ON, 60, 127])], &[0.05, 0.25]);
    assert!(close(attack[0], 1.0 - 0.644_339, 0.003) && close(attack[1], 1.0 - 0.121_260, 0.003), "{attack:?}");
    let decay = shape(r#"decay="0.5" sustain="0.5""#, &[(0.0, [ON, 60, 127])], &[0.1, 0.25, 0.8]);
    assert!(close(decay[0], 0.5 + 0.5 * 0.419_156, 0.003) && close(decay[2], 0.5, 1e-4), "{decay:?}");
    let blend = shape(r#"release="1" releaseCurve="50""#, &note, &[0.2]);
    assert!(close(blend[0], 0.5 * 0.9 + 0.5 * 0.644_339, 0.003), "{blend:?}");
}

#[test]
fn round_robin_counts_every_note_on() {
    let lib = Lib::new("rr");
    for k in 1..=4 {
        lib.dc(&format!("k{k}.wav"), 0.01 * k as f32);
    }
    let play = |id: &str, notes: &[u8]| -> Vec<f32> {
        let mut p = instrument(id);
        let mut ev = Vec::new();
        for (i, n) in notes.iter().enumerate() {
            ev.push((0.05 * i as f32, [ON, *n, 127]));
            ev.push((0.05 * i as f32 + 0.02, [OFF, *n, 0]));
        }
        let [l, _] = render(p.as_mut(), &ev, 0.05 * notes.len() as f32, false);
        (0..notes.len()).map(|i| (at(&l, 0.05 * i as f32 + 0.01) / CENTER / 0.01 * 100.0).round() / 100.0).collect()
    };
    let rr: String = (1..=3)
        .map(|k| {
            format!(r#"<sample path="Samples/k{k}.wav" rootNote="60" loNote="60" hiNote="60" seqPosition="{k}"/>"#)
        })
        .collect();
    let other = r#"<group release="0"><sample path="Samples/k4.wav" rootNote="50" loNote="50" hiNote="50"/></group>"#;
    let id =
        lib.preset("rr", &format!(r#"<groups><group seqMode="round_robin" release="0">{rr}</group>{other}</groups>"#));
    // Every note-on advances the one counter, whatever it plays (as the plug-in does).
    assert_eq!(play(&id, &[60, 50, 60, 50, 60, 60, 47, 60]), [1.0, 4.0, 3.0, 4.0, 2.0, 3.0, 0.0, 2.0]);
    // Without seqLength, the length is the highest position in the instrument.
    let b: String = (1..=4)
        .map(|k| {
            format!(r#"<sample path="Samples/k{k}.wav" rootNote="62" loNote="62" hiNote="62" seqPosition="{k}"/>"#)
        })
        .collect();
    let id = lib.preset(
        "rr2",
        &format!(r#"<groups seqMode="round_robin" release="0"><group>{rr}</group><group>{b}</group></groups>"#),
    );
    assert_eq!(play(&id, &[60; 8]), [1.0, 2.0, 3.0, 0.0, 1.0, 2.0, 3.0, 0.0]);
    let id = lib.preset("rr3", &format!(r#"<groups><group seqMode="random" release="0">{rr}</group></groups>"#));
    let r = play(&id, &[60; 20]);
    assert!(r.windows(2).all(|w| w[0] != w[1] && (1.0..=3.0).contains(&w[0])), "{r:?}");
    let id = lib.preset("rr4", &format!(r#"<groups><group release="0">{rr}</group></groups>"#));
    assert_eq!(play(&id, &[60; 2]), [6.0, 6.0]);
}

#[test]
fn loops_and_crossfades_match_decent_sampler() {
    let lib = Lib::new("loops");
    lib.index("idx.wav", 96_000, None);
    lib.index("smpl.wav", 96_000, Some((1000, 1999)));
    let read = |sample: &str| -> Vec<f32> {
        let id = lib.preset(
            &format!("p{}", sample.len()),
            &format!(r#"<groups><group><sample rootNote="60" {sample}/></group></groups>"#),
        );
        let mut p = instrument(&id);
        let [l, _] = render(p.as_mut(), &[(0.0, [ON, 60, 127])], 0.1, false);
        l.iter().map(|x| x / CENTER * 1.0e6).collect()
    };
    let x = read(r#"path="Samples/idx.wav" loopStart="1000" loopEnd="1999""#);
    assert!(close(x[1999], 1999.0, 0.01) && close(x[2000], 1000.0, 0.01) && close(x[3000], 1000.0, 0.01));
    // Loop points in the file loop without loopEnabled; loopEnabled="false" turns them off.
    assert!(close(read(r#"path="Samples/smpl.wav""#)[2001], 1001.0, 0.01));
    assert!(close(read(r#"path="Samples/smpl.wav" loopEnabled="false""#)[2001], 2001.0, 0.01));
    // The plug-in's crossfades over the last 100 frames.
    let x = read(r#"path="Samples/idx.wav" loopStart="1000" loopEnd="1999" loopCrossfade="100""#);
    for (i, want) in [(1900, 1900.0), (1920, 2128.7), (1940, 2097.2), (1960, 1983.2), (1980, 1762.0)] {
        assert!(close(x[i], want, 0.2), "equal power at {i}: {}", x[i]);
    }
    let x = read(
        r#"path="Samples/idx.wav" loopStart="1000" loopEnd="1999" loopCrossfade="100" loopCrossfadeMode="linear""#,
    );
    for (i, want) in [(1920, 1720.0), (1960, 1360.0)] {
        assert!(close(x[i], want, 0.2), "linear at {i}: {}", x[i]);
    }
    // start and end, end inclusive; a semitone up reads 2^(1/12) frames per frame.
    let x = read(r#"path="Samples/idx.wav" start="1000" end="2000""#);
    assert!(close(x[0], 1000.0, 0.01) && close(x[1000], 2000.0, 0.01) && x[1002] == 0.0);
    let x = read(r#"path="Samples/idx.wav" tuning="1""#);
    assert!(close(x[7], 7.0 * 2f32.powf(1.0 / 12.0), 0.01));
}

#[test]
fn long_samples_stream_from_disk() {
    let lib = Lib::new("stream");
    let n = HEAD + 3 * RING;
    // A ramp that repeats, quiet enough to stay under the limiter.
    let v: Vec<f32> = (0..n).map(|i| (i % 4096) as f32 / 16_384.0).collect();
    wav(&lib.0.join("Samples/long.wav"), 2, 24, &v, None);
    let id = lib.preset("stream", r#"<groups><group><sample path="Samples/long.wav" rootNote="60"/></group></groups>"#);
    let mut p = instrument(&id);
    let secs = n as f32 / 48_000.0;
    let [l, _] = render(p.as_mut(), &[(0.0, [ON, 60, 127])], secs + 0.1, true);
    let bad: Vec<(u64, f32)> = (HEAD - 100..n - 10)
        .step_by(97)
        .filter(|i| !close(l[*i as usize], (i % 4096) as f32 / 16_384.0 * CENTER, 1e-4))
        .map(|i| (i, l[i as usize] / CENTER))
        .collect();
    assert!(
        bad.is_empty(),
        "frames past the head did not stream: {} wrong, first {:?}",
        bad.len(),
        &bad[..bad.len().min(8)]
    );
    assert_eq!(l[n as usize + 100], 0.0);
}

#[test]
fn triggers_chokes_and_the_pedal() {
    let lib = Lib::new("triggers");
    for k in 1..=2 {
        lib.dc(&format!("k{k}.wav"), 0.01 * k as f32);
    }
    let level = |body: &str, events: &[(f32, [u8; 3])], times: &[f32]| -> Vec<f32> {
        let id = lib.preset(&format!("t{}", body.len() + events.len()), body);
        let mut p = instrument(&id);
        let [l, _] = render(p.as_mut(), events, 0.5, false);
        times.iter().map(|t| (at(&l, *t) / CENTER / 0.01 * 1000.0).round() / 1000.0).collect()
    };
    let release = r#"<groups><group release="0"><sample path="Samples/k1.wav" rootNote="60"/></group>
        <group trigger="release" release="0"><sample path="Samples/k2.wav" rootNote="60"/></group></groups>"#;
    assert_eq!(level(release, &[(0.0, [ON, 60, 127]), (0.1, [OFF, 60, 0])], &[0.05, 0.15]), [1.0, 2.0]);
    assert_eq!(level(release, &[(0.0, [ON, 60, 64]), (0.1, [OFF, 60, 0])], &[0.15]), [1.0]);
    let legato = r#"<groups><group trigger="first" release="0"><sample path="Samples/k1.wav" rootNote="60"/></group>
        <group trigger="legato" release="0"><sample path="Samples/k2.wav" rootNote="60"/></group></groups>"#;
    assert_eq!(level(legato, &[(0.0, [ON, 60, 127]), (0.1, [ON, 62, 127])], &[0.05, 0.15]), [1.0, 3.0]);
    let choke = r#"<groups><group tags="oh" silencedByTags="ch" release="1"><sample path="Samples/k1.wav" rootNote="60" loNote="60" hiNote="60"/></group>
        <group tags="ch"><sample path="Samples/k2.wav" rootNote="62" loNote="62" hiNote="62"/></group></groups>"#;
    assert_eq!(level(choke, &[(0.0, [ON, 60, 127]), (0.1, [ON, 62, 127])], &[0.05, 0.11]), [1.0, 2.0]);
    let normal = choke.replace(r#"silencedByTags="ch""#, r#"silencedByTags="ch" silencingMode="normal""#);
    let soft = level(&normal, &[(0.0, [ON, 60, 127]), (0.1, [ON, 62, 127])], &[0.11]);
    assert!(soft[0] > 2.5, "a normal choke releases: {soft:?}");
    let pedal = r#"<groups><group release="0"><sample path="Samples/k1.wav" rootNote="60"/></group></groups>"#;
    let held = level(
        pedal,
        &[(0.0, [CC, 64, 127]), (0.05, [ON, 60, 127]), (0.1, [OFF, 60, 0]), (0.3, [CC, 64, 0])],
        &[0.2, 0.35],
    );
    assert_eq!(held, [1.0, 0.0]);
    // Under the pedal, release samples wait for it to lift, as in Decent Sampler.
    let pedal_up = [(0.0, [CC, 64, 127]), (0.05, [ON, 60, 127]), (0.1, [OFF, 60, 0]), (0.3, [CC, 64, 0])];
    assert_eq!(level(release, &pedal_up, &[0.2, 0.35]), [1.0, 2.0]);
    // Playing a held key again releases the earlier note.
    let again = r#"<groups><group release="1"><sample path="Samples/k1.wav" rootNote="60"/></group></groups>"#;
    let twice = level(again, &[(0.0, [ON, 60, 127]), (0.1, [ON, 60, 127])], &[0.05, 0.3]);
    assert!(twice[0] == 1.0 && twice[1] > 1.0 && twice[1] < 2.0, "{twice:?}");
}

#[test]
fn controls_and_midi_drive_bindings() {
    let lib = Lib::new("controls");
    lib.dc("dc.wav", 0.1);
    let id = lib.preset(
        "controls",
        r#"<ui><tab name="main">
            <labeled-knob x="0" y="0" width="40" height="40" label="Level" minValue="0" maxValue="10" value="2.5">
              <binding type="amp" level="instrument" parameter="AMP_VOLUME" translation="linear" translationOutputMin="0" translationOutputMax="2"/>
            </labeled-knob>
            <menu x="0" y="60" width="80" height="20" value="1">
              <option name="Full"><binding type="amp" level="group" position="0" parameter="AMP_VOLUME" translation="fixed_value" translationValue="1"/></option>
              <option name="Quiet"><binding type="amp" level="group" position="0" parameter="AMP_VOLUME" translation="fixed_value" translationValue="0.25"/></option>
            </menu>
          </tab></ui>
          <groups><group><sample path="Samples/dc.wav" rootNote="60"/></group></groups>
          <midi><cc number="1"><binding type="amp" level="tag" identifier="t" parameter="TAG_VOLUME" translation="linear" translationOutputMin="0" translationOutputMax="1"/></cc></midi>"#,
    );
    let info = super::info(&id).unwrap();
    let ids: Vec<&str> = info.params.iter().map(|p| p.id).collect();
    assert_eq!(ids, ["level", "control_2"]);
    assert_eq!(info.params[1].choices, ["Full", "Quiet"]);
    let mut p = instrument(&id);
    let level = |p: &mut Box<dyn Plugin>| {
        // Volumes glide for 10 ms or so.
        let [l, _] = render(p.as_mut(), &[(0.0, [ON, 60, 127]), (0.2, [OFF, 60, 0])], 0.8, false);
        at(&l, 0.15) / (0.1 * CENTER)
    };
    // Control values do not apply until set, as in Decent Sampler.
    assert!(close(level(&mut p), 1.0, 1e-4));
    assert!(p.set_param("level", 10.0));
    assert!(close(level(&mut p), 2.0, 1e-3));
    assert!(p.set_param("control_2", 1.0));
    assert!(close(level(&mut p), 0.5, 1e-3));
    assert_eq!(p.param("control_2"), Some(1.0));
    assert!(!p.set_param("nope", 1.0));
}

#[test]
fn hostile_input_stays_finite() {
    let lib = Lib::new("hostile");
    lib.dc("dc.wav", 1.0);
    let id = lib.preset(
        "hostile",
        r#"<ui><tab><control minValue="0" maxValue="1"><binding type="amp" level="instrument" parameter="AMP_VOLUME"/></control></tab></ui>
           <groups><group attack="1e9" tuning="1e9" pan="nan"><sample path="Samples/dc.wav" rootNote="-5" loopStart="99999999" loopEnd="3" loopCrossfade="99999999" start="5" end="2"/>
           <sample path="Samples/dc.wav" rootNote="60" end="10" loopStart="0" loopEnd="10"/><sample path="Samples/missing.wav"/></group></groups>"#,
    );
    let mut p = instrument(&id);
    for prm in p.info().params {
        for v in [f32::NAN, f32::INFINITY, -1.0e9, 1.0e9] {
            p.set_param(prm.id, v);
        }
    }
    let mut ev = Vec::new();
    for i in 0..200u32 {
        let b = (i * 37 % 256) as u8;
        ev.push((i as f32 * 0.001, [b | 0x80, b.wrapping_mul(3), b.wrapping_mul(7)]));
    }
    let [l, r] = render(p.as_mut(), &ev, 0.3, false);
    assert!(l.iter().chain(&r).all(|x| x.is_finite() && x.abs() < 100.0));
    assert_eq!(samples(&id).failed.len(), 1);
}

#[test]
fn ids_are_relative_to_the_roots() {
    let lib = Lib::new("ids");
    std::fs::create_dir_all(lib.0.join("Piano 1.5/Samples")).unwrap();
    std::fs::write(lib.0.join("Piano 1.5/Grand.dspreset"), "<DecentSampler><groups/></DecentSampler>").unwrap();
    set_roots(vec![lib.0.clone()]);
    let id = id_for(&lib.0.join("Piano 1.5/Grand.dspreset"), std::slice::from_ref(&lib.0));
    assert_eq!(id, "ds:Piano 1.5/Grand.dspreset");
    assert_eq!(resolve(&id), Some(lib.0.join("Piano 1.5/Grand.dspreset")));
    // Letter case is forgiven, so presets made on other systems still resolve.
    assert!(resolve("ds:piano 1.5/grand.dspreset").is_some());
    assert!(resolve("ds:../etc/passwd.dspreset").is_none());
    let e = entries().into_iter().find(|e| e.id == id).unwrap();
    assert_eq!((e.name.as_str(), e.vendor.as_str(), e.format), ("Grand", "Piano 1.5", "Decent Sampler"));
    assert_eq!(crate::kind(&id), Some(crate::Kind::Instrument));
    assert!(crate::kind("ds:Nope/Missing.dspreset").is_none());
    let _: PathBuf = lib.0.clone();
}

#[test]
fn effects_sit_where_decent_sampler_puts_them() {
    let lib = Lib::new("effects");
    lib.dc("dc.wav", 0.1);
    let level = |body: &str| {
        let id = lib.preset(&format!("e{}", body.len()), body);
        let mut p = instrument(&id);
        let [l, _] = render(p.as_mut(), &[(0.0, [ON, 60, 127])], 0.3, false);
        at(&l, 0.2) / (0.1 * CENTER)
    };
    let dc = r#"<sample path="Samples/dc.wav" rootNote="60"/>"#;
    let shaper = r#"<effects><effect type="wave_shaper" drive="4" outputLevel="1"/></effects>"#;
    // Effects see each voice at half level; a shaper's bend shows which volumes come first.
    let u = 0.05 * std::f32::consts::FRAC_1_SQRT_2;
    let full = (4.0 * u).tanh() / u;
    let halved_before = (2.0 * u).tanh() / u;
    assert!(close(level(&format!("<groups><group>{dc}</group></groups>{shaper}")), full, 1e-3));
    // `<groups>` volume acts after the instrument's effects, a group's before them...
    let after = level(&format!(r#"<groups volume="0.5"><group>{dc}</group></groups>{shaper}"#));
    assert!(close(after, 0.5 * full, 1e-3), "{after}");
    let before = level(&format!(r#"<groups><group volume="0.5">{dc}</group></groups>{shaper}"#));
    assert!(close(before, halved_before, 1e-3), "{before}");
    // ...and after its own.
    let own = level(&format!(r#"<groups><group volume="0.5">{dc}{shaper}</group></groups>"#));
    assert!(close(own, 0.5 * full, 1e-3), "{own}");
}

#[test]
fn controls_drive_effects() {
    let lib = Lib::new("fxcontrols");
    lib.dc("dc.wav", 0.1);
    let id = lib.preset(
        "fx",
        r#"<ui><tab name="main"><button x="0" y="0" width="20" height="20" value="1">
              <state name="Off"><binding type="effect" level="instrument" effectIndex="0" parameter="ENABLED" value="false"/></state>
              <state name="On"><binding type="effect" level="instrument" effectIndex="0" parameter="ENABLED" value="true"/></state>
            </button></tab></ui>
          <groups><group><sample path="Samples/dc.wav" rootNote="60"/></group></groups>
          <effects><effect type="gain" level="-20"/></effects>"#,
    );
    let mut p = instrument(&id);
    let level = |p: &mut Box<dyn Plugin>| {
        let [l, _] = render(p.as_mut(), &[(0.0, [ON, 60, 127]), (0.2, [OFF, 60, 0])], 0.8, false);
        at(&l, 0.1) / (0.1 * CENTER)
    };
    let before = level(&mut p);
    assert!(close(before, 0.1, 1e-3), "{before}");
    assert!(p.set_param("control_1", 0.0));
    let off = level(&mut p);
    assert!(close(off, 1.0, 1e-3), "{off}");
}

#[test]
fn plucked_strings_ring_like_decent_samplers() {
    let lib = Lib::new("pluck");
    // Pluck type 0 excites with a triangle only: no noise, so the output is exact.
    let id = lib.preset(
        "p",
        r#"<groups><group attack="0" sustain="1" release="1"><oscillator waveform="pluck1" pluckType="0" damping="0"/></group></groups>"#,
    );
    let mut p = instrument(&id);
    let [l, _] = render(p.as_mut(), &[(0.0, [ON, 45, 127])], 1.0, false);
    // Silent until the burst comes round the string: a period at 110 Hz, as in the plug-in.
    let onset = l.iter().position(|x| x.abs() > 1e-9).unwrap_or(0);
    assert!((435..=436).contains(&onset), "{onset}");
    // Each period keeps 0.9995 · 0.93^0.375 of the fundamental (measured: 0.97267).
    let per = 48_000.0 / 110.0;
    let rms = |k: f32| {
        let s = &l[onset + (k * per) as usize..onset + ((k + 1.0) * per) as usize];
        (s.iter().map(|x| x * x).sum::<f32>() / s.len() as f32).sqrt()
    };
    let g = (rms(41.0) / rms(21.0)).powf(1.0 / 20.0);
    assert!(close(g, 0.972_67, 1e-3), "{g}");
}

#[test]
fn impulse_responses_convolve_without_latency() {
    let lib = Lib::new("conv");
    let mut imp = vec![0.0; 24_000];
    imp[0] = 1.0;
    wav(&lib.0.join("Samples/imp.wav"), 1, 32, &imp, None);
    // A tap past the first partition too.
    let mut ir = vec![0.0; 3000];
    ir[0] = 0.8;
    ir[2500] = -0.4;
    wav(&lib.0.join("Samples/ir.wav"), 1, 32, &ir, None);
    let id = lib.preset(
        "c",
        r#"<groups><group><sample path="Samples/imp.wav" rootNote="60"/></group></groups>
           <effects><effect type="convolution" irFile="Samples/ir.wav" mix="1"/></effects>"#,
    );
    let mut p = instrument(&id);
    // The disk thread builds the engine once the response is in.
    std::thread::sleep(Duration::from_millis(300));
    let [l, _] = render(p.as_mut(), &[(0.0, [ON, 60, 127])], 0.2, false);
    let x = |i: usize| l[i] / CENTER;
    // A quarter of the plain convolution, as in the plug-in.
    assert!(close(x(0), 0.2, 1e-4) && close(x(2500), -0.1, 1e-4), "{} {}", x(0), x(2500));
    assert!(x(1).abs() < 1e-5 && x(1500).abs() < 1e-5 && x(2501).abs() < 1e-5);
}

#[test]
fn the_limiter_and_the_voice_count() {
    let lib = Lib::new("limit");
    lib.dc("loud.wav", 1.0);
    lib.dc("soft.wav", 0.001);
    let id = lib
        .preset("l", r#"<groups><group><sample path="Samples/loud.wav" rootNote="60" volume="8"/></group></groups>"#);
    let mut p = instrument(&id);
    let [l, _] = render(p.as_mut(), &[(0.0, [ON, 60, 127])], 0.5, false);
    // JUCE's limiter: 4:1 over -10 dB, then 3.75 dB of makeup, never past full scale.
    assert!(l.iter().all(|x| x.abs() <= 1.0));
    assert!(close(at(&l, 0.4), 0.842, 2e-3), "{}", at(&l, 0.4));
    // A note past 100 voices cuts the oldest.
    let id = lib.preset("v", r#"<groups><group><sample path="Samples/soft.wav" rootNote="60" loNote="0" hiNote="127" pitchKeyTrack="0"/></group></groups>"#);
    let mut p = instrument(&id);
    let notes: Vec<(f32, [u8; 3])> = (0..101u8).map(|k| (f32::from(k) * 0.001, [ON, k, 127])).collect();
    let [l, _] = render(p.as_mut(), &notes, 0.3, false);
    assert!(close(at(&l, 0.25) / (0.001 * CENTER), 100.0, 0.01), "{}", at(&l, 0.25) / (0.001 * CENTER));
}

fn flac_bytes(frames: &[f32]) -> Vec<u8> {
    use soundcraft_audio_io::{AudioBuffer, BitDepth, EncodeOptions, FileFormat};
    let buf = AudioBuffer { sample_rate: 48_000, channels: vec![frames.to_vec(), frames.iter().map(|x| -x).collect()] };
    let opts = EncodeOptions { format: FileFormat::Flac, bit_depth: BitDepth::Int24, dither: false, bwf: None };
    soundcraft_audio_io::encode(&buf, &opts).unwrap()
}

/// A ramp that repeats: exact in 24 bits, and every frame tells where it is.
fn ramp(n: u64) -> Vec<f32> {
    (0..n).map(|i| (i % 4096) as f32 / 8192.0).collect()
}

fn check_ramp(l: &[f32], r: &[f32], from: u64, to: u64) {
    let bad: Vec<(u64, f32)> = (from..to)
        .step_by(89)
        .filter(|i| {
            let want = (i % 4096) as f32 / 8192.0 * CENTER;
            !close(l[*i as usize], want, 1e-4) || !close(r[*i as usize], -want, 1e-4)
        })
        .map(|i| (i, l[i as usize] / CENTER))
        .collect();
    assert!(bad.is_empty(), "{} frames wrong, first {:?}", bad.len(), &bad[..bad.len().min(6)]);
}

#[test]
fn flac_samples_stream_from_disk() {
    let lib = Lib::new("flac");
    let n = HEAD + 3 * RING;
    std::fs::write(lib.0.join("Samples/long.flac"), flac_bytes(&ramp(n))).unwrap();
    let id = lib.preset("flac", r#"<groups><group><sample path="Samples/long.flac" rootNote="60"/></group></groups>"#);
    let mut p = instrument(&id);
    assert!(samples(&id).failed.is_empty(), "{:?}", samples(&id).failed);
    let secs = n as f32 / 48_000.0;
    // Twice: the second note streams from the start again, through a fresh decoder.
    for _ in 0..2 {
        let [l, r] = render(p.as_mut(), &[(0.0, [ON, 60, 127])], secs + 0.1, true);
        check_ramp(&l, &r, 0, n - 10);
    }
    // A zone that starts past the head streams from there.
    let id = lib.preset(
        "late",
        &format!(
            r#"<groups><group><sample path="Samples/long.flac" rootNote="60" start="{}"/></group></groups>"#,
            HEAD + 1000
        ),
    );
    let mut p = instrument(&id);
    let [l, _] = render(p.as_mut(), &[(0.0, [ON, 60, 127])], 0.5, true);
    let want = ((HEAD + 1000 + 5000) % 4096) as f32 / 8192.0 * CENTER;
    assert!(close(l[5000], want, 1e-4), "{} vs {want}", l[5000]);
}

#[test]
fn libraries_play_from_their_archive() {
    let lib = Lib::new("archive");
    let n = HEAD + 2 * RING;
    let flac = flac_bytes(&ramp(n));
    let dc: Vec<f32> = vec![0.25; 4000];
    let short = std::env::temp_dir().join(format!("backline-ds-short-{}.wav", std::process::id()));
    wav(&short, 1, 16, &dc, Some((1000, 1999)));
    let short_bytes = std::fs::read(&short).unwrap();
    std::fs::remove_file(&short).ok();
    let preset = br#"<DecentSampler><groups>
        <group><sample path="Samples\Long.FLAC" rootNote="60" loNote="60" hiNote="60"/></group>
        <group><sample path="Samples/short.wav" rootNote="62" loNote="62" hiNote="62"/></group>
      </groups></DecentSampler>"#;
    let archive = lib.0.join("Organ.dslibrary");
    super::archive::tests::zip(
        &archive,
        &[
            ("Organ/Organ.dspreset", preset, true),
            ("Organ/Samples/long.flac", &flac, false),
            ("Organ/Samples/short.wav", &short_bytes, true),
        ],
    );
    set_roots(vec![lib.0.clone()]);
    let id = "ds:Organ.dslibrary/Organ/Organ.dspreset";
    let e = entries().into_iter().find(|e| e.id == id).unwrap();
    assert_eq!((e.name.as_str(), e.vendor.as_str()), ("Organ", "Organ"));
    assert_eq!(crate::kind(id), Some(crate::Kind::Instrument));
    let mut p = instrument(id);
    assert!(samples(id).failed.is_empty(), "{:?}", samples(id).failed);
    let secs = n as f32 / 48_000.0;
    // A stored FLAC streams out of the archive, Windows separators and letter case forgiven.
    let [l, r] = render(p.as_mut(), &[(0.0, [ON, 60, 127])], secs, true);
    check_ramp(&l, &r, 0, n - 10);
    // A compressed WAV loads whole and loops on its smpl points.
    let [l, _] = render(p.as_mut(), &[(0.0, [OFF, 60, 0]), (0.0, [ON, 62, 127])], 0.2, false);
    assert!(close(l[3000], 0.25 * CENTER, 1e-3), "{}", l[3000] / CENTER);
}
