//! Expected values come from Sforzando 1.982 (Linux), rendering the same instruments
//! (docs/instruments/sfz.md).

use super::parse::parse;
use super::region::*;
use super::{ID_PREFIX, is_locked, locked_message};
use crate::sampler::testing::wav;
use crate::sampler::{create, id_for, samples};
use soundcraft_dsp::Plugin;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A unity mono voice at Sforzando's defaults: its volume at CC 7 = 100, its pan in the middle.
const UNITY: f32 = 0.437_887_5;

/// A temporary library folder with a constant sample (`dc.wav`, 0.5) and a stereo one
/// (`st.wav`: every frame the same in both channels, but `wav` writes it as two).
struct Lib(PathBuf);

impl Lib {
    fn new(name: &str) -> Lib {
        let dir = std::env::temp_dir().join(format!("backline-sfz-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        wav(&dir.join("dc.wav"), 1, 32, &vec![0.5; 96_000], None);
        let ramp: Vec<f32> = (0..4000).map(|i| i as f32 / 4000.0).collect();
        wav(&dir.join("ramp.wav"), 1, 32, &ramp, None);
        Lib(dir)
    }

    /// An instrument playing `sfz`, its samples loaded.
    fn instrument(&self, sfz: &str) -> Box<dyn Plugin> {
        let path = self.0.join("test.sfz");
        std::fs::write(&path, sfz).unwrap();
        // An absolute id: tests run side by side and share the library folders.
        let id = id_for(&path, &[]);
        assert!(id.starts_with(ID_PREFIX));
        let p = create(&id).unwrap();
        for _ in 0..4000 {
            if samples(&id).loading == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(samples(&id).failed, Vec::<String>::new());
        p
    }
}

impl Drop for Lib {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// Renders `blocks` of 512 frames after sending `events` (frame, message) and returns the left
/// and right channels.
fn render(p: &mut Box<dyn Plugin>, events: &[(usize, [u8; 3])], blocks: usize) -> (Vec<f32>, Vec<f32>) {
    p.prepare(48_000.0, 512, 2);
    let mut io = vec![vec![0.0f32; 512]; 2];
    let (mut l, mut r) = (Vec::new(), Vec::new());
    for b in 0..blocks {
        for (at, msg) in events.iter().filter(|e| e.0 / 512 == b) {
            p.midi(at % 512, *msg);
        }
        io.iter_mut().for_each(|c| c.iter_mut().for_each(|x| *x = 0.0));
        p.process(&mut io, 512);
        l.extend_from_slice(&io[0]);
        r.extend_from_slice(&io[1]);
    }
    (l, r)
}

fn near(a: f32, b: f32, tolerance: f32) -> bool {
    (a - b).abs() <= tolerance
}

#[test]
fn levels_match_sforzando() {
    let lib = Lib::new("levels");
    let mut p = lib.instrument(
        "<region> key=60 sample=dc.wav\n<region> key=61 sample=dc.wav volume=-6\n<region> key=62 sample=dc.wav pan=-100\n\
         <region> key=63 sample=dc.wav amp_veltrack=-100\n<region> key=64 sample=dc.wav pan_law=balance pan=-50\n\
         <region> key=65 sample=dc.wav amplitude=50 group_amplitude=50",
    );
    let on = |k: u8, v: u8| [0x90, k, v];
    // Sforzando: 0.21894374 for a 0.5 sample at velocity 127; (v/127)² below.
    let (l, r) = render(&mut p, &[(0, on(60, 127))], 2);
    assert!(near(l[100], 0.5 * UNITY, 1e-6) && near(r[100], 0.5 * UNITY, 1e-6), "{}", l[100]);
    let (l, _) = render(&mut p, &[(0, on(60, 64))], 2);
    assert!(near(l[100], 0.5 * UNITY * 0.253_953, 1e-6));
    let (l, _) = render(&mut p, &[(0, on(61, 127))], 2);
    assert!(near(l[100], 0.5 * UNITY * 0.501_187, 1e-6));
    // Hard left is √2 of the middle; the other side silent.
    let (l, r) = render(&mut p, &[(0, on(62, 127))], 2);
    assert!(near(l[100], 0.5 * UNITY * std::f32::consts::SQRT_2, 1e-6) && r[100].abs() < 1e-7);
    // A negative velocity tracking inverts the polarity: −(1 − (64/127)²).
    let (l, _) = render(&mut p, &[(0, on(63, 64))], 2);
    assert!(near(l[100], -0.5 * UNITY * 0.746_047, 1e-6), "{}", l[100]);
    let (l, r) = render(&mut p, &[(0, on(64, 127))], 2);
    assert!(near(l[100], std::f32::consts::FRAC_1_SQRT_2 * UNITY, 1e-6) && near(r[100], 0.353_553 * UNITY, 1e-6));
    let (l, _) = render(&mut p, &[(0, on(65, 127))], 2);
    assert!(near(l[100], 0.125 * UNITY, 1e-6));
}

#[test]
fn events_land_on_four_frames_and_releases_end_like_sforzando() {
    let lib = Lib::new("timing");
    let mut p = lib.instrument("<region> sample=dc.wav");
    // A note at frame 4803 sounds from 4800, a note-off at 9730 acts at 9728. The default
    // release is 30 ms: 0.992830 per frame, silent 1440 frames later.
    let (l, _) = render(&mut p, &[(4803, [0x90, 60, 127]), (9730, [0x80, 60, 0])], 24);
    assert_eq!(l[4799], 0.0);
    assert!(near(l[4800], 0.5 * UNITY, 1e-6));
    assert!(near(l[9728], 0.5 * UNITY, 1e-6) && near(l[9729] / l[9728], 0.992_830, 2e-6));
    assert!(l[9728 + 1439] > 0.0 && l[9728 + 1440] == 0.0);
}

#[test]
fn controllers_curves_and_crossfades_match_sforzando() {
    let lib = Lib::new("cc");
    let mut p = lib.instrument(
        "<control> set_cc20=32 label_cc20=Tone\n<group> amp_veltrack=0\n\
         <region> key=60 sample=dc.wav amplitude_oncc20=100 amplitude_curvecc20=5\n\
         <region> key=61 sample=dc.wav volume_oncc20=-12\n\
         <region> key=62 sample=dc.wav xfin_lovel=20 xfin_hivel=100\n\
         <region> key=63 sample=dc.wav xfout_locc20=10 xfout_hicc20=110 xf_cccurve=gain\n\
         <region> key=64 sample=dc.wav amplitude_oncc20=100 amplitude_curvecc20=9\n\
         <curve> curve_index=9 v000=0 v064=2 v127=2",
    );
    assert_eq!(p.info().params.iter().map(|x| (x.id, x.name, x.default)).collect::<Vec<_>>(), [("cc20", "Tone", 32.0)]);
    // Curve 5 is √x: √(32/127).
    let (l, _) = render(&mut p, &[(0, [0x90, 60, 100])], 2);
    assert!(near(l[400], 0.5 * UNITY * 0.501_965, 1e-6), "{}", l[400]);
    // −12 dB × 32/127.
    let (l, _) = render(&mut p, &[(0, [0x90, 61, 100])], 2);
    assert!(near(l[400], 0.5 * UNITY * 10f32.powf(-12.0 * 32.0 / 127.0 / 20.0), 1e-6));
    // Velocity 40 is a quarter of the way in: point 32 of the square-root table, 0.50196.
    let (l, _) = render(&mut p, &[(0, [0x90, 62, 40])], 2);
    assert!(near(l[400], 0.5 * UNITY * 0.501_96, 2e-6));
    // Controller fades walk the table upwards: 35 → 1 − 32/127.
    assert!(p.set_param("cc20", 35.0));
    let (l, _) = render(&mut p, &[(0, [0x90, 63, 100])], 2);
    assert!(near(l[400], 0.5 * UNITY * 0.748_03, 2e-6), "{}", l[400]);
    // A file's curve may leave 0..1.
    let (l, _) = render(&mut p, &[(0, [0xB0, 20, 127]), (0, [0x90, 64, 100])], 2);
    assert!(near(l[400], UNITY, 1e-6));
    // A controller's change glides in a straight line across the next segment (256 frames).
    let (l, _) = render(&mut p, &[(0, [0xB0, 20, 0]), (0, [0x90, 61, 100]), (1124, [0xB0, 20, 127])], 4);
    let (a, b) = (0.5 * UNITY, 0.5 * UNITY * 0.251_189);
    assert!(near(l[1124], a, 1e-6) && near(l[1124 + 128], (a + b) / 2.0, 1e-5) && near(l[1124 + 256], b, 1e-6));
}

#[test]
fn files_read_like_aria() {
    let dir = std::env::temp_dir().join(format!("backline-sfz-parse-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    std::fs::write(
        dir.join("maps/a.sfz"),
        "<region> sample=$DIR/a.wav key=c4 // comment\n<region> sample=b c.wav lokey=a0 hikey=A#0 tune=5",
    )
    .unwrap();
    let p = parse(
        "#define $DIR samples\n<control> default_path=lib/ set_cc7=64\n<global> volume=3 ampeg_release=0.5 /* block\n comment */ \
         <master> global_volume=-2 tune=7\n<group> volume=-6 group_volume=1 amplitude_oncc7=50 cutoff=1000 fil_type=hpf_2p\n\
         #include \"maps/a.sfz\"\n<group>\n<region> sample=*sine key=60 volume=1 sw_lokey=24 sw_hikey=25 sw_last=24 loop_mode=one_shot",
        &dir,
    )
    .unwrap();
    assert_eq!(p.regions.len(), 3);
    let r = &p.regions[0];
    assert_eq!(p.files[0].path, dir.join("lib/samples/a.wav"));
    assert_eq!((r.keys, r.keycenter, r.volume, r.volume_levels), ((60, 60), Some(60), -6.0, [1.0, 0.0, -2.0]));
    assert_eq!(
        (r.tune, r.ampeg.release, r.filters[0].kind, r.filters[0].cutoff),
        (7.0, 0.5, FilterType::Hpf(1), Some(1000.0))
    );
    assert_eq!(r.mods, [Mod { target: Target::Amplitude, cc: 7, depth: 0.5, curve: 0, smooth: 0.0, step: 0.0 }]);
    // Values run to the next opcode: file names may hold spaces.
    assert_eq!(p.files[1].path, dir.join("lib/b c.wav"));
    assert_eq!((p.regions[1].keys, p.regions[1].tune), ((21, 22), 5.0));
    // A new <group> under the same <master> starts from the master again.
    let r = &p.regions[2];
    assert_eq!((r.source, r.volume, r.volume_levels, r.mods.len()), (Source::Sine, 1.0, [0.0, 0.0, -2.0], 0));
    assert_eq!((r.sw_last, r.loop_mode, p.sw_range), (Some((24, 24)), LoopMode::OneShot, Some((24, 25))));
    assert!(p.uses_cc7 && !p.uses_cc10);
    assert_eq!(p.controls, [Control { cc: 7, label: "CC 7".into(), default: 64.0 / 127.0, set: true }]);
    std::fs::remove_dir_all(&dir).ok();
    for text in [
        "",
        "<region>",
        "<region> sample=",
        "<curve> v999=3 curve_index=-4 <region> sample=x.wav key=zz lovel=-9 hivel=1e9 end=-1 ampeg_attack=nan cutoff=-5 amplitude_oncc999999=1 eq9_gain=3 =7 ==<<>",
    ] {
        let _ = parse(text, Path::new("/"));
    }
    // An effect's parameters are device parameters; one past CC 127 is not.
    let Ok(p) = parse("<region> sample=a.wav <effect> type=com.mda.RingMod param_offset=126", Path::new("/")) else {
        panic!()
    };
    assert_eq!(p.controls.iter().map(|c| c.cc).collect::<Vec<_>>(), [126, 127]);
}

#[test]
fn encrypted_libraries_are_locked() {
    assert!(is_locked(b"<region> sample=Samples/Piano_C4.audio key=60"));
    assert!(is_locked(b"<group>\n<region> key=60 sample=..\\Samples\\A B.audio lokey=3"));
    assert!(is_locked(&[0x1F, 0x8B, 0x08, 0, 3, 200, 1, 2, 250, 7, 0, 0, 1, 99, 4, 5, 6, 7, 8, 9]));
    assert!(!is_locked(b"// a comment about .audio files\n<region> sample=a.wav key=60"));
    let lib = Lib::new("locked");
    let path = lib.0.join("locked.sfz");
    std::fs::write(&path, "<region> sample=secret.audio").unwrap();
    assert!(crate::sampler::locked(&path));
    let id = id_for(&path, &[]);
    assert_eq!(create(&id).err(), Some(locked_message()));
    assert_eq!(locked_message(), "Only unencrypted libraries can be loaded to the Brontosound sampler");
}

#[test]
fn pitch_and_interpolation_match_sforzando() {
    let lib = Lib::new("pitch");
    let mut imp = vec![0.0f32; 4000];
    imp[1000] = 1.0;
    wav(&lib.0.join("imp.wav"), 1, 32, &imp, None);
    // Two octaves down, an impulse draws the interpolation kernel: Catmull-Rom.
    let mut p = lib.instrument("<region> key=36 pitch_keycenter=60 sample=imp.wav\n<region> key=60 sample=imp.wav");
    let (l, _) = render(&mut p, &[(0, [0x90, 36, 127])], 10);
    let k: Vec<f32> = [3996, 3997, 3998, 4000, 4002, 4005].iter().map(|i| l[*i] / UNITY).collect();
    for (got, want) in k.iter().zip([0.0, 0.226_56, 0.5625, 1.0, 0.5625, -0.070_31]) {
        assert!(near(*got, want, 2e-5), "{k:?}");
    }
    // At its own pitch a sample is copied.
    let (l, _) = render(&mut p, &[(0, [0x90, 60, 127])], 4);
    assert!(near(l[1000], UNITY, 1e-6) && l[999] == 0.0 && l[1001] == 0.0);
}

#[test]
fn mda_plugins_stay_finite() {
    let run = |m: &mut Box<dyn super::mda::Mda>| {
        for block in 0..8 {
            let mut l: Vec<f32> = (0..512).map(|i| ((block * 512 + i) as f32 * 0.07).sin()).collect();
            let mut r = l.iter().map(|x| -x * 0.8).collect::<Vec<_>>();
            m.process(&mut l, &mut r);
            assert!(l.iter().chain(&r).all(|x| x.is_finite()));
        }
    };
    for k in 0..super::mda::NAMES.len() as u8 {
        let Some(mut m) = super::mda::new(k) else { panic!("{k}") };
        let n = m.params();
        for v in [0.0, 1.0] {
            for i in 0..=n {
                let Some(mut m) = super::mda::new(k) else { panic!() };
                m.prepare(48_000.0);
                // One parameter at the edge, then all of them.
                (0..n).filter(|j| i == n || *j == i).for_each(|j| m.set(j, v));
                run(&mut m);
            }
        }
        m.set(n, 1.0);
        m.reset();
        run(&mut m);
    }
}

#[test]
fn saturation_matches_sforzando() {
    let lib = Lib::new("fx");
    let mut p = lib.instrument(
        "<global> amp_veltrack=0\n<region> sample=dc.wav\n<effect>\ntype=com.Plogue.Saturation.Basic\nparam_offset=11",
    );
    // Sforzando (t071 in the notes): a 0.5 DC through the drive at 127 and 64; at 0 it is bypassed.
    let mut at = |drive: u8| render(&mut p, &[(0, [0xB0, 11, drive]), (0, [0x90, 60, 100])], 16).0[6000];
    assert!(near(at(127), 0.583_850_1, 1e-6), "{}", at(127));
    assert!(near(at(64), 0.508_934_8, 1e-6));
    assert!(near(at(0), 0.5 * UNITY, 1e-7));
}

#[test]
fn flex_envelopes_lfos_and_play_modes_match_sforzando() {
    let lib = Lib::new("flex");
    let mut p = lib.instrument(
        "<global> amp_veltrack=0\n\
         <region> key=60 sample=dc.wav eg1_level0=0 eg1_time0=0 eg1_level1=1 eg1_time1=0.1 eg1_level2=0.4 eg1_time2=0.2 eg1_sustain=2 eg1_amplitude=100\n\
         <region> key=61 sample=dc.wav lfo1_wave=3 lfo1_freq=2 lfo1_amplitude=100\n\
         <region> key=62 sample=ramp.wav direction=reverse offset=1000\n\
         <region> key=63 sample=ramp.wav count=3\n\
         <region> key=64 sample=*saw",
    );
    // t082: a flex envelope holds its sustain point.
    let (l, _) = render(&mut p, &[(0, [0x90, 60, 100])], 40);
    assert!(near(l[19_200], 0.4 * 0.5 * UNITY, 1e-6), "{}", l[19_200]);
    // t081: a 50 % pulse LFO is 0 or 1, the first half of its period high.
    let (l, _) = render(&mut p, &[(0, [0x90, 61, 100])], 40);
    assert!(near(l[4000], 0.5 * UNITY, 1e-6) && l[16_000].abs() < 1e-6);
    // t090: reversed, an offset counts from the end; `count` plays the file three times.
    let (l, _) = render(&mut p, &[(0, [0x90, 62, 127])], 2);
    assert!(near(l[0], UNITY * 2999.0 / 4000.0, 1e-6) && near(l[1], UNITY * 2998.0 / 4000.0, 1e-6));
    let (l, _) = render(&mut p, &[(0, [0x90, 63, 127])], 30);
    assert!(near(l[8001], UNITY / 4000.0, 1e-7) && l[12_001] == 0.0);
    // t090: ARIA's band-limited saw at middle C stays within its normalized peak.
    let (l, _) = render(&mut p, &[(0, [0x90, 64, 127])], 8);
    let peak = l.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    assert!(peak > 0.9 * UNITY && peak < 1.0 * UNITY, "{peak}");
}
