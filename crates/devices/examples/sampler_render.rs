//! Renders a sampler preset offline, to compare an engine with its reference player.
//!
//! sampler_render PRESET SCRIPT OUT.wav
//!
//! The script is the one the Sforzando harness plays (`sr`, `block`, `len`, `tempo`, then
//! `SECONDS on KEY VEL`, `off KEY`, `cc N V`, `bend V14`, `chanaft V` lines; other lines are
//! skipped). The output is a stereo 32-bit float WAV.

use backline_devices::{Device, sampler};
use soundcraft_dsp::Transport;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let [_, preset, script, out] = args.as_slice() else { return Err("sampler_render PRESET SCRIPT OUT.wav".into()) };
    let preset = PathBuf::from(preset);
    let script = std::fs::read_to_string(script).map_err(|e| e.to_string())?;
    let (mut sr, mut block, mut len, mut tempo) = (48_000.0f32, 512usize, 2.0f32, 0.0f64);
    let mut events: Vec<(f64, [u8; 3])> = Vec::new();
    for line in script.lines() {
        let line = line.split('#').next().unwrap_or_default();
        let w: Vec<&str> = line.split_whitespace().collect();
        let n = |i: usize| w.get(i).and_then(|x| x.parse::<f64>().ok()).unwrap_or(0.0);
        match w.first().copied() {
            Some("sr") => sr = n(1) as f32,
            Some("block") => block = n(1) as usize,
            Some("len") => len = n(1) as f32,
            Some("tempo") => tempo = n(1),
            _ => {
                let (b, c) = (n(2) as u8 & 127, n(3) as u8 & 127);
                let msg = match w.get(1).copied() {
                    Some("on") => [0x90, b, c],
                    Some("off") => [0x80, b, 0],
                    Some("cc") => [0xB0, b, c],
                    Some("bend") => [0xE0, (n(2) as u16 & 127) as u8, ((n(2) as u16 >> 7) & 127) as u8],
                    Some("chanaft") => [0xD0, b, 0],
                    _ => continue,
                };
                events.push((n(0), msg));
            }
        }
    }
    sampler::set_roots(preset.parent().map(PathBuf::from).into_iter().collect());
    let id = sampler::id_of(&preset);
    let Device::Audio(mut device) = backline_devices::create(&id, sr, block, 2)? else {
        return Err("not an instrument".into());
    };
    // Samples load in the background.
    let started = Instant::now();
    while sampler::samples(&id).loading > 0 && started.elapsed() < Duration::from_secs(120) {
        std::thread::sleep(Duration::from_millis(5));
    }
    if let Some(e) = sampler::samples(&id).failed.first() {
        eprintln!("sample failed: {e}");
    }
    let total = (len * sr) as usize;
    let mut io = vec![vec![0.0f32; block]; 2];
    let mut wav: Vec<f32> = Vec::with_capacity(total * 2);
    let mut next = 0;
    let mut pos = 0;
    while pos < total {
        let n = block.min(total - pos);
        while let Some((t, msg)) = events.get(next) {
            let at = (t * f64::from(sr)).round() as usize;
            if at >= pos + n {
                break;
            }
            device.midi(at.saturating_sub(pos), *msg);
            next += 1;
        }
        io.iter_mut().for_each(|c| c.iter_mut().for_each(|x| *x = 0.0));
        if tempo > 0.0 {
            let seconds = pos as f64 / f64::from(sr);
            let quarters = seconds * tempo / 60.0;
            device.set_transport(&Transport {
                playing: true,
                tempo,
                seconds,
                quarters,
                samples: pos as i64,
                ..Transport::default()
            });
        }
        device.process(&mut io, n);
        for f in 0..n {
            wav.extend(io.iter().map(|c| c.get(f).copied().unwrap_or(0.0)));
        }
        pos += n;
        // Let disk streaming keep up, as in real time.
        std::thread::sleep(Duration::from_millis(3));
    }
    let data = (wav.len() * 4) as u32;
    let mut bytes = Vec::with_capacity(44 + wav.len() * 4);
    bytes.extend(b"RIFF");
    bytes.extend((36 + data).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16u32.to_le_bytes());
    bytes.extend(3u16.to_le_bytes());
    bytes.extend(2u16.to_le_bytes());
    bytes.extend((sr as u32).to_le_bytes());
    bytes.extend((sr as u32 * 8).to_le_bytes());
    bytes.extend(8u16.to_le_bytes());
    bytes.extend(32u16.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend(data.to_le_bytes());
    wav.iter().for_each(|x| bytes.extend(x.to_le_bytes()));
    std::fs::write(out, bytes).map_err(|e| e.to_string())
}
