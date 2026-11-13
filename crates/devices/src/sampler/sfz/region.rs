//! What an SFZ file says, as the ARIA engine holds it: regions with every opcode resolved
//! through `<global>`, `<master>` and `<group>`, curves, and the `<control>` settings.
//! Defaults are ARIA's own, read from a live Sforzando region.

pub(crate) use super::fx::EffectDef;
use std::path::PathBuf;

/// −ln(10^4.5): the shape of ARIA's decays and releases, an exponential that lands 90 dB down.
pub(crate) const SHAPE: f32 = -10.361_633;
/// Most SFZ 2 LFOs, flex envelopes and links a region keeps, and most points an envelope has (a
/// flex envelope's, or the amplitude envelope's five stages).
pub(crate) const MAX_POINTS: usize = 16;
pub(crate) const MAX_LFOS: usize = 8;
pub(crate) const MAX_EGS: usize = 8;
pub(crate) const MAX_LINKS: usize = 32;

/// A parsed instrument.
#[derive(Debug, Default)]
pub(crate) struct Program {
    pub regions: Vec<Region>,
    /// Distinct sample files; regions index into it.
    pub files: Vec<SampleFile>,
    /// Curves by index: the seven built-ins, then the file's `<curve>` headers.
    pub curves: Vec<Curve>,
    /// Controllers the file names or sets, lowest first: the device's parameters.
    pub controls: Vec<Control>,
    /// The file uses CC 7 / CC 10 itself, so the player's own volume / pan stay out of it.
    pub uses_cc7: bool,
    pub uses_cc10: bool,
    /// Lowest and highest key-switch key, and the one that is on at load.
    pub sw_range: Option<(u8, u8)>,
    pub sw_default: Option<u8>,
    /// `hint_ram_based`: samples load whole instead of streaming.
    pub ram_based: bool,
    /// `sustain_cc`, `sostenuto_cc` and their thresholds (0..1).
    pub sustain_cc: u8,
    pub sostenuto_cc: u8,
    pub sustain_lo: f32,
    pub sostenuto_lo: f32,
    /// `<effect>` sections, in the order they run.
    pub effects: Vec<EffectDef>,
}

#[derive(Debug, Clone)]
pub(crate) struct SampleFile {
    pub path: PathBuf,
    /// Latest frame a region starts at.
    pub max_offset: u64,
    /// A region may loop it: it loads whole.
    pub loops: bool,
}

/// A controller as a parameter: its number, `label_ccN` and `set_ccN` (0..1; `set`: the file
/// gives it).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Control {
    pub cc: u8,
    pub label: String,
    pub default: f32,
    pub set: bool,
}

/// 128 points mapping a controller's travel to a modulation amount.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Curve(pub Vec<f32>);

impl Curve {
    /// The curve at `x` (0..1), between its points.
    pub(crate) fn at(&self, x: f32) -> f32 {
        let p = x.clamp(0.0, 1.0) * 127.0;
        let i = (p as usize).min(126);
        let (a, b) = (self.0.get(i).copied().unwrap_or(0.0), self.0.get(i + 1).copied().unwrap_or(0.0));
        a + (b - a) * (p - i as f32)
    }

    /// ARIA's built-in curves 0..6: x, 2x−1, 1−x, 1−2x, x², √x, √(1−x). The two bipolar ones
    /// are zero at both 63 and 64, so a controller has a middle.
    pub(crate) fn builtins() -> Vec<Curve> {
        let make = |f: fn(f32) -> f32| Curve((0..128).map(|i| f(i as f32 / 127.0)).collect());
        let centred = |f: fn(f32) -> f32| {
            let mut c = make(f);
            c.0.iter_mut().skip(63).take(2).for_each(|v| *v = 0.0);
            c
        };
        vec![
            make(|x| x),
            centred(|x| 2.0 * x - 1.0),
            make(|x| 1.0 - x),
            centred(|x| 1.0 - 2.0 * x),
            make(|x| x * x),
            make(|x| x.sqrt()),
            make(|x| (1.0 - x).sqrt()),
        ]
    }
}

/// What a controller (or an extended controller: random, aftertouch...) modulates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Target {
    /// dB, added.
    Volume,
    /// 0..1, multiplied.
    Amplitude,
    /// −100..100, added.
    Pan,
    /// −1..1 scale, multiplied like amplitude.
    Width,
    /// Cents, added.
    Tune,
    /// Cents, added, per filter.
    Cutoff(u8),
    /// dB, added.
    Resonance(u8),
    /// Seconds, added, at the note-on.
    Delay,
    /// Frames, added, at the note-on.
    Offset,
    /// 0..1, added, at the note-on.
    VelTrack,
    /// An envelope's stage time (seconds) or sustain (percent), added at the note-on.
    Eg(EgKind, Stage),
    /// An LFO's depth (its own unit) or rate (Hz), added.
    LfoDepth(EgKind),
    LfoFreq(EgKind),
    /// One of the region's SFZ 2 LFOs ([`Region::lfos`]): its rate (added), or at the note-on
    /// its delay, fade-in, phase or wave.
    LfoN(u8, LfoParam),
    /// One of its flex envelopes ([`Region::egs`]): a point's level or time, at the note-on.
    EgN(u8, EgParam),
    /// The depth of one of its links ([`Region::links`]): added, multiplied for amplitude.
    Link(u8),
    /// An equalizer band's gain (dB) or frequency (Hz), added at the note-on.
    EqGain(u8),
    EqFreq(u8),
    /// Bit reduction and decimation, 0..1, added (their opcodes' own values count for nothing).
    Bitred,
    Decim,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum LfoParam {
    Freq,
    Delay,
    Fade,
    Phase,
    Wave,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum EgParam {
    Level(u8),
    Time(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum EgKind {
    Amp,
    Fil,
    Pitch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Stage {
    Delay,
    Start,
    Attack,
    Hold,
    Decay,
    Sustain,
    Release,
    Depth,
}

/// One controller's hold on a target: `depth` at full travel, through `curve`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Mod {
    pub target: Target,
    /// Controller number; 128 and up are ARIA's extended controllers.
    pub cc: u16,
    pub depth: f32,
    pub curve: u16,
    /// Milliseconds a change takes to arrive (a straight ramp).
    pub smooth: f32,
    /// The depth moves in steps of this size.
    pub step: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trigger {
    Attack,
    Release,
    ReleaseKey,
    /// Only when no other key is down.
    First,
    /// Only when another key is down.
    Legato,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoopMode {
    /// Unset: loops when the file has loop points, as ARIA does.
    Auto,
    NoLoop,
    OneShot,
    Continuous,
    Sustain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OffMode {
    /// Fades in `off_time`.
    Fast,
    /// The region's own release.
    Normal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PanLaw {
    /// Equal power: cos / sin.
    Mma,
    /// Full level in the middle, the far side falling.
    Balance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    /// No `sample`: not a region.
    None,
    File(u32),
    Sine,
    Noise,
    /// ARIA's band-limited oscillators.
    Saw,
    Square,
    Triangle,
    /// `*silence`: sounds nothing, but still turns groups off.
    Silence,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FilterType {
    Lpf1,
    Hpf1,
    Lpf(u8),
    Hpf(u8),
    Bpf,
    Brf,
    Apf,
    Peq,
    Lsh,
    Hsh,
    /// `spl_2p`, `comb`, `pink`: ARIA has not implemented them and plays a constant-skirt
    /// band-pass, `resonance` its bandwidth in octaves.
    Skirt,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Filter {
    pub kind: FilterType,
    /// Hz; `None`: the filter is off.
    pub cutoff: Option<f32>,
    /// dB (octaves for `peq`, slope for shelves).
    pub resonance: f32,
    pub gain: f32,
    /// Cents per key and per full velocity.
    pub keytrack: f32,
    pub keycenter: u8,
    pub veltrack: f32,
    pub random: f32,
}

impl Default for Filter {
    fn default() -> Self {
        Filter {
            kind: FilterType::Lpf(1),
            cutoff: None,
            // ARIA's default is 1 dB, not the 0 of the SFZ specification.
            resonance: 1.0,
            gain: 0.0,
            keytrack: 0.0,
            keycenter: 60,
            veltrack: 0.0,
            random: 0.0,
        }
    }
}

/// A DAHDSR as the file gives it. Times in seconds, levels in percent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Eg {
    pub delay: f32,
    pub start: f32,
    pub attack: f32,
    pub hold: f32,
    pub decay: f32,
    pub sustain: f32,
    pub release: f32,
    /// Cents (pitch, filter); unused by the amplitude envelope.
    pub depth: f32,
    /// What full velocity adds to each stage.
    pub vel2delay: f32,
    pub vel2attack: f32,
    pub vel2hold: f32,
    pub vel2decay: f32,
    pub vel2sustain: f32,
    pub vel2release: f32,
    pub vel2depth: f32,
    pub attack_shape: f32,
    pub decay_shape: f32,
    pub release_shape: f32,
    /// The file sets something: pitch and filter envelopes exist only then.
    pub used: bool,
}

impl Eg {
    pub(crate) const AMP: Eg = Eg {
        delay: 0.0,
        start: 0.0,
        attack: 0.0,
        hold: 0.0,
        decay: 0.004,
        sustain: 100.0,
        release: 0.03,
        depth: 0.0,
        vel2delay: 0.0,
        vel2attack: 0.0,
        vel2hold: 0.0,
        vel2decay: 0.0,
        vel2sustain: 0.0,
        vel2release: 0.0,
        vel2depth: 0.0,
        attack_shape: 0.0,
        decay_shape: SHAPE,
        release_shape: SHAPE,
        used: false,
    };
}

/// An SFZ 1 LFO: a sine after `delay`, fading in over `fade`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Lfo {
    pub delay: f32,
    pub fade: f32,
    pub freq: f32,
    /// dB (amplitude), cents (pitch, filter).
    pub depth: f32,
}

/// One wave of an SFZ 2 LFO: ARIA's wave number, at `ratio` times the LFO's rate, scaled and
/// offset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LfoWave {
    pub wave: i32,
    pub ratio: f32,
    pub scale: f32,
    pub offset: f32,
}

/// An SFZ 2 LFO (`lfoN_*`): the sum of up to eight waves, after `delay`, fading in over `fade`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LfoN {
    /// The N of `lfoN_`.
    pub n: u16,
    pub waves: [LfoWave; 8],
    /// Waves in use.
    pub count: u8,
    pub freq: f32,
    pub delay: f32,
    pub fade: f32,
    /// 0..1 of a period.
    pub phase: f32,
}

impl LfoN {
    pub(crate) fn new(n: u16) -> LfoN {
        // ARIA's default wave is the triangle.
        let wave = LfoWave { wave: 0, ratio: 1.0, scale: 1.0, offset: 0.0 };
        LfoN { n, waves: [wave; 8], count: 1, freq: 0.0, delay: 0.0, fade: 0.0, phase: 0.0 }
    }
}

/// A point of a flex envelope: the level it reaches, in `time` seconds, along `shape`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct EgPoint {
    pub level: f32,
    pub time: f32,
    pub shape: f32,
}

/// A flex envelope (`egN_*`): points, held at `sustain` until the note is let go.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EgN {
    /// The N of `egN_`.
    pub n: u16,
    pub points: Vec<EgPoint>,
    pub sustain: u8,
    /// `egN_dynamic`: the segment playing follows its time's controllers.
    pub dynamic: bool,
    /// `egN_ampeg`: it is the amplitude envelope.
    pub ampeg: bool,
}

/// Where a link's modulation comes from: one of the region's SFZ 2 LFOs or flex envelopes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Gen {
    Lfo(u8),
    Eg(u8),
}

/// An LFO's or flex envelope's hold on a target (`lfoN_pitch`, `egN_cutoff`...): `depth` in
/// the target's unit at the generator's full value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Link {
    pub from: Gen,
    pub target: Target,
    pub depth: f32,
}

/// An equalizer band.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Eq {
    pub freq: f32,
    /// Octaves.
    pub bw: f32,
    pub gain: f32,
    pub vel2gain: f32,
    pub vel2freq: f32,
}

/// A crossfade: nothing below `lo`, everything from `hi` up (fade in), or the reverse.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Fade {
    pub lo: f32,
    pub hi: f32,
}

#[derive(Debug, Clone)]
pub(crate) struct Region {
    pub source: Source,
    pub keys: (u8, u8),
    /// Velocities, controller and aftertouch ranges are 0..1 (value / 127), as ARIA stores them.
    pub vels: (f32, f32),
    pub bend: (f32, f32),
    pub chanaft: (f32, f32),
    pub rand: (f32, f32),
    pub bpm: (f32, f32),
    /// (controller, lowest, highest): plays only while the controller is in range.
    pub ccs: Vec<(u16, f32, f32)>,
    /// (controller, lowest, highest): starts when the controller moves into the range.
    pub on_ccs: Vec<(u16, f32, f32)>,
    pub trigger: Trigger,
    pub sw_last: Option<(u8, u8)>,
    pub sw_down: Option<u8>,
    pub sw_up: Option<u8>,
    pub sw_previous: Option<u8>,
    pub seq_length: u32,
    pub seq_position: u32,
    /// `sw_vel=previous`: it plays at the previous note's velocity.
    pub sw_vel_previous: bool,

    pub group: u32,
    pub off_by: Option<u32>,
    pub off_mode: OffMode,
    pub off_time: f32,
    pub off_shape: f32,
    pub polyphony: Option<u32>,
    pub note_polyphony: Option<u32>,
    pub note_selfmask: bool,
    pub rt_dead: bool,
    pub rt_decay: f32,

    pub delay: f32,
    pub delay_random: f32,
    pub delay_beats: f32,
    /// Frames, or with `offset_percent` percent of the file.
    pub offset: f64,
    pub offset_percent: bool,
    pub offset_random: u64,
    pub end: Option<i64>,
    /// Plays this many times over (0: unset).
    pub count: u32,
    pub loop_mode: LoopMode,
    pub loop_start: Option<u64>,
    pub loop_end: Option<u64>,
    /// Seconds.
    pub loop_crossfade: f32,
    pub reverse: bool,

    pub transpose: f32,
    /// Cents: `tune` plus `group_tune`, `master_tune` and `global_tune`.
    pub tune: f32,
    pub tune_levels: [f32; 3],
    pub keycenter: Option<u8>,
    pub keytrack: f32,
    pub pitch_veltrack: f32,
    pub pitch_random: f32,
    pub bend_up: f32,
    pub bend_down: f32,
    pub bend_step: f32,

    /// dB: the region's own, then group, master, global.
    pub volume: f32,
    pub volume_levels: [f32; 3],
    /// 0..1: the region's own, then group, master, global.
    pub amplitude: f32,
    pub amplitude_levels: [f32; 3],
    /// −100..100: the region's own, then group, master, global.
    pub pan: f32,
    pub pan_levels: [f32; 3],
    pub pan_law: PanLaw,
    pub pan_keytrack: f32,
    pub pan_keycenter: u8,
    pub pan_veltrack: f32,
    /// −1..1 (and beyond).
    pub width: f32,
    pub amp_keytrack: f32,
    pub amp_keycenter: u8,
    /// −1..1.
    pub amp_veltrack: f32,
    /// `amp_velcurve_N` points (velocity, gain), sorted.
    pub velcurve: Vec<(u8, f32)>,
    pub amp_random: f32,
    pub xfin_key: Option<Fade>,
    pub xfout_key: Option<Fade>,
    pub xfin_vel: Option<Fade>,
    pub xfout_vel: Option<Fade>,
    pub xfin_cc: Vec<(u16, Fade)>,
    pub xfout_cc: Vec<(u16, Fade)>,
    /// Power (equal power) or gain (linear) crossfades.
    pub xf_key_power: bool,
    pub xf_vel_power: bool,
    pub xf_cc_power: bool,

    pub filters: [Filter; 2],
    /// `bitred` or `decim` is named: frames are cut to 16 bits or fewer, and held.
    pub crush: bool,
    pub ampeg: Eg,
    /// `ampeg_dynamic`: the release time follows its controllers while it runs.
    pub ampeg_dynamic: bool,
    pub fileg: Eg,
    pub pitcheg: Eg,
    pub amplfo: Lfo,
    pub fillfo: Lfo,
    pub pitchlfo: Lfo,
    pub eqs: [Eq; 3],
    pub mods: Vec<Mod>,
    pub lfos: Vec<LfoN>,
    pub egs: Vec<EgN>,
    pub links: Vec<Link>,
}

impl Default for Region {
    fn default() -> Self {
        let eq = |freq| Eq { freq, bw: 1.0, gain: 0.0, vel2gain: 0.0, vel2freq: 0.0 };
        Region {
            source: Source::None,
            keys: (0, 127),
            vels: (1.0 / 127.0, 1.0),
            bend: (-1.0, 1.0),
            chanaft: (0.0, 1.0),
            rand: (0.0, 1.0),
            bpm: (0.0, 1.0e9),
            ccs: Vec::new(),
            on_ccs: Vec::new(),
            trigger: Trigger::Attack,
            sw_last: None,
            sw_down: None,
            sw_up: None,
            sw_previous: None,
            seq_length: 1,
            seq_position: 1,
            sw_vel_previous: false,
            group: 0,
            off_by: None,
            off_mode: OffMode::Fast,
            off_time: 0.006,
            off_shape: SHAPE,
            polyphony: None,
            note_polyphony: None,
            note_selfmask: true,
            rt_dead: false,
            rt_decay: 0.0,
            delay: 0.0,
            delay_random: 0.0,
            delay_beats: 0.0,
            offset: 0.0,
            offset_percent: false,
            offset_random: 0,
            end: None,
            count: 0,
            loop_mode: LoopMode::Auto,
            loop_start: None,
            loop_end: None,
            loop_crossfade: 0.0,
            reverse: false,
            transpose: 0.0,
            tune: 0.0,
            tune_levels: [0.0; 3],
            keycenter: None,
            keytrack: 100.0,
            pitch_veltrack: 0.0,
            pitch_random: 0.0,
            bend_up: 200.0,
            bend_down: -200.0,
            bend_step: 1.0,
            volume: 0.0,
            volume_levels: [0.0; 3],
            amplitude: 1.0,
            amplitude_levels: [1.0; 3],
            pan: 0.0,
            pan_levels: [0.0; 3],
            pan_law: PanLaw::Mma,
            pan_keytrack: 0.0,
            pan_keycenter: 60,
            pan_veltrack: 0.0,
            width: 1.0,
            amp_keytrack: 0.0,
            amp_keycenter: 60,
            amp_veltrack: 1.0,
            velcurve: Vec::new(),
            amp_random: 0.0,
            xfin_key: None,
            xfout_key: None,
            xfin_vel: None,
            xfout_vel: None,
            xfin_cc: Vec::new(),
            xfout_cc: Vec::new(),
            xf_key_power: true,
            xf_vel_power: true,
            xf_cc_power: true,
            filters: [Filter::default(); 2],
            crush: false,
            ampeg: Eg::AMP,
            ampeg_dynamic: false,
            // The filter and pitch envelopes default like the amplitude one (a 30 ms release).
            fileg: Eg::AMP,
            pitcheg: Eg::AMP,
            amplfo: Lfo::default(),
            fillfo: Lfo::default(),
            pitchlfo: Lfo::default(),
            eqs: [eq(50.0), eq(500.0), eq(5000.0)],
            mods: Vec::new(),
            lfos: Vec::new(),
            egs: Vec::new(),
            links: Vec::new(),
        }
    }
}

impl Region {
    /// Edits the modulation of `target` by controller `cc`, adding it when new.
    pub(crate) fn modulate(&mut self, target: Target, cc: u16, edit: impl FnOnce(&mut Mod)) {
        if let Some(m) = self.mods.iter_mut().find(|m| m.target == target && m.cc == cc) {
            return edit(m);
        }
        let mut m = Mod { target, cc, depth: 0.0, curve: 0, smooth: 0.0, step: 0.0 };
        edit(&mut m);
        self.mods.push(m);
    }
}
