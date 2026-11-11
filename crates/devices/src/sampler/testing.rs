//! What every engine's tests need: sample files to play.

use std::path::Path;

/// Writes a 48 kHz WAV: every channel carries `frames`; `looped` adds a `smpl` loop (end inclusive).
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
