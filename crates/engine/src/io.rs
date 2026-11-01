//! Audio devices (cpal) and MIDI ports (midir).
//!
//! On desktop the audio stream lives on its own thread, so [`crate::Engine`] stays `Send`.
//! When no device opens, that thread runs the engine on a timer instead, so the transport,
//! MIDI and surfaces still work.

use crate::process::Process;
use backline_model::AudioSettings;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct AudioStatus {
    pub host: String,
    pub device: String,
    pub sample_rate: u32,
    pub outputs: usize,
    pub inputs: usize,
    /// Why audio is not running (the engine then runs on a silent clock).
    pub error: Option<String>,
}

/// Audio systems and their output and input device names.
pub fn audio_devices() -> Vec<(String, Vec<String>, Vec<String>)> {
    cpal::available_hosts()
        .into_iter()
        .filter_map(|id| {
            let host = cpal::host_from_id(id).ok()?;
            let outs = host.output_devices().map(|ds| ds.filter_map(|d| name(&d)).collect()).unwrap_or_default();
            let ins = host.input_devices().map(|ds| ds.filter_map(|d| name(&d)).collect()).unwrap_or_default();
            Some((id.name().to_string(), outs, ins))
        })
        .collect()
}

fn name(d: &cpal::Device) -> Option<String> {
    d.description().ok().map(|desc| desc.name().to_owned())
}

fn host(cfg: &AudioSettings) -> cpal::Host {
    cfg.host
        .as_deref()
        .and_then(|want| cpal::available_hosts().into_iter().find(|id| id.name().eq_ignore_ascii_case(want)))
        .and_then(|id| cpal::host_from_id(id).ok())
        .unwrap_or_else(cpal::default_host)
}

fn device(host: &cpal::Host, want: Option<&str>, output: bool) -> Option<cpal::Device> {
    if let Some(want) = want {
        let found = if output { host.output_devices().ok() } else { host.input_devices().ok() }
            .and_then(|mut ds| ds.find(|d| name(d).as_deref() == Some(want)));
        if found.is_some() {
            return found;
        }
        log::warn!("audio device `{want}` not found; using the default");
    }
    if output { host.default_output_device() } else { host.default_input_device() }
}

type Shared = Arc<Mutex<Process>>;

/// Keeps the audio running until dropped.
pub(crate) struct AudioHandle {
    #[cfg(not(target_arch = "wasm32"))]
    stop: Option<(std::sync::mpsc::Sender<()>, std::thread::JoinHandle<()>)>,
    #[cfg(target_arch = "wasm32")]
    _streams: Vec<cpal::Stream>,
}

impl Drop for AudioHandle {
    fn drop(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some((stop, thread)) = self.stop.take() {
            let _ = stop.send(());
            let _ = thread.join();
        }
    }
}

/// Opens the output (and, with `want_input`, the input) device and runs `process` on it.
/// `None` runs without a device.
pub(crate) fn start(cfg: Option<&AudioSettings>, process: Process, want_input: bool) -> (AudioHandle, AudioStatus) {
    let process = Arc::new(Mutex::new(process));
    let off = || (Vec::new(), AudioStatus { error: Some("audio is off".into()), ..Default::default() });
    #[cfg(not(target_arch = "wasm32"))]
    {
        let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
        let (status_tx, status_rx) = std::sync::mpsc::channel();
        let cfg = cfg.cloned();
        let spawned = std::thread::Builder::new().name("audio".into()).spawn(move || {
            let opened = match &cfg {
                Some(cfg) => open(cfg, &process, want_input),
                None => off(),
            };
            let failed = opened.1.error.is_some() && opened.0.is_empty();
            let _ = status_tx.send(opened.1);
            if failed {
                clock(&process, &stop_rx);
            } else {
                let _ = stop_rx.recv();
            }
            drop(opened.0);
        });
        match spawned {
            Ok(thread) => {
                let status = status_rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap_or_else(|_| {
                    AudioStatus { error: Some("audio device did not answer".into()), ..Default::default() }
                });
                (AudioHandle { stop: Some((stop_tx, thread)) }, status)
            }
            Err(e) => (AudioHandle { stop: None }, AudioStatus { error: Some(e.to_string()), ..Default::default() }),
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        let (streams, status) = match cfg {
            Some(cfg) => open(cfg, &process, want_input),
            None => off(),
        };
        (AudioHandle { _streams: streams }, status)
    }
}

/// No device: render blocks in real time and throw them away.
#[cfg(not(target_arch = "wasm32"))]
fn clock(process: &Shared, stop: &std::sync::mpsc::Receiver<()>) {
    const FRAMES: usize = 512;
    let mut buf = vec![0.0f32; FRAMES * 2];
    if let Ok(mut p) = process.lock() {
        p.configure(48_000.0, 2, None);
    }
    let period = std::time::Duration::from_secs_f64(FRAMES as f64 / 48_000.0);
    while stop.recv_timeout(period).is_err_and(|e| e == std::sync::mpsc::RecvTimeoutError::Timeout) {
        if let Ok(mut p) = process.lock() {
            p.render(&mut buf, 2);
        }
    }
}

fn open(cfg: &AudioSettings, process: &Shared, want_input: bool) -> (Vec<cpal::Stream>, AudioStatus) {
    let host = host(cfg);
    let mut status = AudioStatus { host: host.id().name().to_string(), ..Default::default() };
    let Some(out_dev) = device(&host, cfg.output.as_deref(), true) else {
        status.error = Some("no audio output device".into());
        return (Vec::new(), status);
    };
    status.device = name(&out_dev).unwrap_or_default();
    let supported = match out_dev.default_output_config() {
        Ok(c) => c,
        Err(e) => {
            status.error = Some(e.to_string());
            return (Vec::new(), status);
        }
    };
    let mut config = supported.config();
    if let Some(sr) = cfg.sample_rate {
        config.sample_rate = sr;
    }
    if let Some(b) = cfg.buffer {
        config.buffer_size = cpal::BufferSize::Fixed(b);
    }
    let sr = config.sample_rate;
    let channels = usize::from(config.channels);
    let mut streams = Vec::new();

    // Input first, so the output callback finds samples waiting.
    let mut input = None;
    if want_input && let Some(in_dev) = device(&host, cfg.input.as_deref(), false) {
        match open_input(&in_dev, sr) {
            Ok((stream, rx, n)) => {
                streams.push(stream);
                input = Some((rx, n));
                status.inputs = n;
            }
            Err(e) => log::warn!("audio input: {e}"),
        }
    }
    if let Ok(mut p) = process.lock() {
        p.configure(f64::from(sr), channels, input);
    }
    let built = match supported.sample_format() {
        cpal::SampleFormat::I16 => output::<i16>(&out_dev, &config, process),
        cpal::SampleFormat::I32 => output::<i32>(&out_dev, &config, process),
        cpal::SampleFormat::U16 => output::<u16>(&out_dev, &config, process),
        _ => output::<f32>(&out_dev, &config, process),
    };
    match built.and_then(|s| s.play().map(|()| s).map_err(|e| e.to_string())) {
        Ok(s) => {
            streams.push(s);
            status.sample_rate = sr;
            status.outputs = channels;
        }
        Err(e) => {
            status.error = Some(e);
            streams.clear();
        }
    }
    (streams, status)
}

fn output<T: cpal::SizedSample + cpal::FromSample<f32>>(
    dev: &cpal::Device,
    config: &cpal::StreamConfig,
    process: &Shared,
) -> Result<cpal::Stream, String> {
    let channels = usize::from(config.channels);
    let process = Arc::clone(process);
    let mut scratch = vec![0.0f32; 16_384 * channels.max(1)];
    dev.build_output_stream(
        *config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            for out in data.chunks_mut(scratch.len()) {
                let Some(s) = scratch.get_mut(..out.len()) else { return };
                match process.try_lock() {
                    Ok(mut p) => p.render(s, channels),
                    Err(_) => s.iter_mut().for_each(|x| *x = 0.0),
                }
                for (o, x) in out.iter_mut().zip(s.iter()) {
                    *o = T::from_sample(*x);
                }
            }
        },
        |e| log::warn!("audio output: {e}"),
        None,
    )
    .map_err(|e| e.to_string())
}

fn open_input(dev: &cpal::Device, sr: u32) -> Result<(cpal::Stream, rtrb::Consumer<f32>, usize), String> {
    let supported = dev.default_input_config().map_err(|e| e.to_string())?;
    let mut config = supported.config();
    config.sample_rate = sr;
    let n = usize::from(config.channels);
    let (mut tx, rx) = rtrb::RingBuffer::new(sr as usize * n);
    let stream = dev
        .build_input_stream(
            config,
            move |data: &[f32], _: &cpal::InputCallbackInfo| {
                for s in data {
                    if tx.push(*s).is_err() {
                        break;
                    }
                }
            },
            |e| log::warn!("audio input: {e}"),
            None,
        )
        .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok((stream, rx, n))
}

/// MIDI ports. Indices are stable for the life of the engine (a port that comes back keeps its
/// index), so routing tables stay valid across reconnects.
#[derive(Default)]
pub(crate) struct Midi {
    pub(crate) inputs: Vec<Port<In>>,
    pub(crate) outputs: Arc<Mutex<Vec<Port<Out>>>>,
}

pub(crate) struct Port<C> {
    pub(crate) name: String,
    pub(crate) conn: Option<C>,
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) type In = midir::MidiInputConnection<()>;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) type Out = midir::MidiOutputConnection;
#[cfg(target_arch = "wasm32")]
pub(crate) type In = ();
#[cfg(target_arch = "wasm32")]
pub(crate) type Out = ();

impl Midi {
    /// Connects new ports, drops vanished ones. `true` when anything changed.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn refresh(&mut self, tx: &std::sync::mpsc::SyncSender<(usize, [u8; 3])>) -> bool {
        let client = backline_model::brand::NAME;
        let mut changed = false;
        let Ok(probe) = midir::MidiInput::new(client) else { return false };
        let names: Vec<String> = probe.ports().iter().filter_map(|p| probe.port_name(p).ok()).collect();
        for port in &mut self.inputs {
            if port.conn.is_some() && !names.contains(&port.name) {
                port.conn = None;
                changed = true;
            }
        }
        for n in names.iter().filter(|n| !n.contains(client)) {
            let idx = match self.inputs.iter().position(|p| &p.name == n) {
                Some(i) if self.inputs.get(i).is_some_and(|p| p.conn.is_some()) => continue,
                Some(i) => i,
                None => {
                    self.inputs.push(Port { name: n.clone(), conn: None });
                    self.inputs.len() - 1
                }
            };
            let Ok(input) = midir::MidiInput::new(client) else { continue };
            let Some(p) = input.ports().into_iter().find(|p| input.port_name(p).ok().as_ref() == Some(n)) else {
                continue;
            };
            let tx = tx.clone();
            let conn = input.connect(
                &p,
                "in",
                move |_, bytes, _| {
                    if let [status, rest @ ..] = bytes
                        && *status < 0xF0
                    {
                        let msg = [*status, rest.first().copied().unwrap_or(0), rest.get(1).copied().unwrap_or(0)];
                        let _ = tx.try_send((idx, msg));
                    }
                },
                (),
            );
            match conn {
                Ok(c) => {
                    if let Some(port) = self.inputs.get_mut(idx) {
                        port.conn = Some(c);
                        changed = true;
                    }
                }
                Err(e) => log::warn!("MIDI input `{n}`: {e}"),
            }
        }
        changed |= self.refresh_outputs(client);
        changed
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn refresh_outputs(&mut self, client: &str) -> bool {
        let Ok(probe) = midir::MidiOutput::new(client) else { return false };
        let names: Vec<String> = probe.ports().iter().filter_map(|p| probe.port_name(p).ok()).collect();
        let Ok(mut outs) = self.outputs.lock() else { return false };
        let mut changed = false;
        for port in outs.iter_mut() {
            if port.conn.is_some() && !names.contains(&port.name) {
                port.conn = None;
                changed = true;
            }
        }
        for n in names.iter().filter(|n| !n.contains(client)) {
            if outs.iter().any(|p| &p.name == n && p.conn.is_some()) {
                continue;
            }
            let Ok(out) = midir::MidiOutput::new(client) else { continue };
            let Some(p) = out.ports().into_iter().find(|p| out.port_name(p).ok().as_ref() == Some(n)) else { continue };
            if let Ok(c) = out.connect(&p, "out") {
                match outs.iter_mut().find(|x| &x.name == n) {
                    Some(port) => port.conn = Some(c),
                    None => outs.push(Port { name: n.clone(), conn: Some(c) }),
                }
                changed = true;
            }
        }
        changed
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn refresh(&mut self, _tx: &std::sync::mpsc::SyncSender<(usize, [u8; 3])>) -> bool {
        false
    }

    /// Drops every input connection (they hold the old engine's sender).
    pub(crate) fn disconnect_inputs(&mut self) {
        for p in &mut self.inputs {
            p.conn = None;
        }
    }

    /// Sends MIDI from the audio thread's queue until the queue closes.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn spawn_sender(&self, rx: std::sync::mpsc::Receiver<(usize, [u8; 3])>) {
        let outs = Arc::clone(&self.outputs);
        let _ = std::thread::Builder::new().name("midi-out".into()).spawn(move || {
            while let Ok((port, msg)) = rx.recv() {
                if let Ok(mut outs) = outs.lock()
                    && let Some(conn) = outs.get_mut(port).and_then(|p| p.conn.as_mut())
                {
                    let len = match msg[0] & 0xF0 {
                        0xC0 | 0xD0 => 2,
                        _ => 3,
                    };
                    let _ = conn.send(msg.get(..len).unwrap_or(&msg));
                }
            }
        });
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn spawn_sender(&self, _rx: std::sync::mpsc::Receiver<(usize, [u8; 3])>) {}

    pub(crate) fn output_index(&self, name: &str) -> Option<usize> {
        self.outputs.lock().ok()?.iter().position(|p| p.name.contains(name) && !name.is_empty())
    }
}
