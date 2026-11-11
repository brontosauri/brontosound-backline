//! FLAC samples, decoded by Symphonia (Soundcraft's decoder): the head when the file loads,
//! the rest from wherever a voice needs it. A decoder that panics on a damaged file is an
//! error, not a dead disk thread.

use super::archive::Region;
use std::panic::{AssertUnwindSafe, catch_unwind};
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::Timestamp;

/// Most frames a packet may hold (FLAC allows 65535).
const MAX_PACKET: usize = 1 << 16;

fn guard<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| Err("the FLAC decoder failed".into()))
}

pub(crate) struct Flac {
    reader: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track: u32,
    pub rate: f32,
    pub frames: u64,
    /// Decoded frames not handed out yet (planar, one or two channels).
    left: Vec<Vec<f32>>,
    interleaved: Vec<f32>,
}

impl Flac {
    pub(crate) fn open(src: Region) -> Result<Flac, String> {
        guard(|| {
            let mss = MediaSourceStream::new(Box::new(src), MediaSourceStreamOptions::default());
            let mut hint = Hint::new();
            hint.with_extension("flac");
            let reader = symphonia::default::get_probe()
                .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
                .map_err(|e| e.to_string())?;
            let track = reader.tracks().iter().find(|t| t.codec_params.as_ref().and_then(|p| p.audio()).is_some());
            let track = track.ok_or("no audio")?;
            let params = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or("no audio")?.clone();
            let frames = track.num_frames.filter(|n| *n > 0).ok_or("unknown length")?;
            let rate = params.sample_rate.filter(|r| *r > 0).ok_or("no sample rate")? as f32;
            let channels = params.channels.as_ref().map_or(1, |c| c.count()).clamp(1, 2);
            if params.max_frames_per_packet.is_some_and(|n| n > MAX_PACKET as u64) {
                return Err("damaged FLAC".into());
            }
            let decoder = symphonia::default::get_codecs()
                .make_audio_decoder(&params, &AudioDecoderOptions::default())
                .map_err(|e| e.to_string())?;
            Ok(Flac {
                track: track.id,
                reader,
                decoder,
                rate,
                frames,
                left: vec![Vec::new(); channels],
                interleaved: Vec::new(),
            })
        })
    }

    pub(crate) fn channels(&self) -> usize {
        self.left.len()
    }

    /// Decodes the next packet into `left`; false at the end of the file.
    fn decode(&mut self) -> Result<bool, String> {
        loop {
            let packet = match self.reader.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => return Ok(false),
                Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(false),
                Err(e) => return Err(e.to_string()),
            };
            if packet.track_id != self.track {
                continue;
            }
            let decoded = match self.decoder.decode(&packet) {
                Ok(d) => d,
                // A damaged frame: skip it, as Decent Sampler's reader would.
                Err(Error::DecodeError(_)) => continue,
                Err(e) => return Err(e.to_string()),
            };
            let (planes, n) = (decoded.num_planes(), decoded.frames());
            if planes == 0 || n > MAX_PACKET {
                continue;
            }
            self.interleaved.resize(n * planes, 0.0);
            decoded.copy_to_slice_interleaved(&mut self.interleaved[..]);
            for (c, ch) in self.left.iter_mut().enumerate() {
                let src = c.min(planes - 1);
                ch.extend(
                    self.interleaved.iter().skip(src).step_by(planes).map(|x| if x.is_finite() { *x } else { 0.0 }),
                );
            }
            return Ok(true);
        }
    }

    /// Positions it so the next frame read is `frame`.
    pub(crate) fn seek(&mut self, frame: u64) -> Result<(), String> {
        let track = self.track;
        let to = guard(|| {
            let ts = Timestamp::new(i64::try_from(frame).unwrap_or(i64::MAX));
            self.reader.seek(SeekMode::Accurate, SeekTo::Timestamp { ts, track_id: track }).map_err(|e| e.to_string())
        })?;
        self.decoder.reset();
        self.left.iter_mut().for_each(Vec::clear);
        // The seek lands on a frame boundary at or before the one asked for.
        let mut skip = frame.saturating_sub(u64::try_from(to.actual_ts.get()).unwrap_or(0));
        while skip > 0 {
            if !guard(|| self.decode())? {
                break;
            }
            let have = self.left.first().map_or(0, Vec::len) as u64;
            let drop = have.min(skip) as usize;
            self.left.iter_mut().for_each(|c| _ = c.drain(..drop.min(c.len())));
            skip -= drop as u64;
        }
        Ok(())
    }

    /// Appends up to `n` frames to `out` (planar; a mono file fills each channel). Returns how
    /// many it appended; fewer at the end of the file.
    pub(crate) fn read(&mut self, n: usize, out: &mut [Vec<f32>]) -> Result<usize, String> {
        while self.left.first().map_or(0, Vec::len) < n {
            if !guard(|| self.decode())? {
                break;
            }
        }
        let got = self.left.first().map_or(0, Vec::len).min(n);
        for (c, o) in out.iter_mut().enumerate() {
            let src = c.min(self.left.len().saturating_sub(1));
            if let Some(l) = self.left.get(src) {
                o.extend_from_slice(l.get(..got).unwrap_or_default());
            }
        }
        self.left.iter_mut().for_each(|c| _ = c.drain(..got.min(c.len())));
        Ok(got)
    }
}

/// Whether bytes start a FLAC stream.
pub(crate) fn is_flac(magic: &[u8]) -> bool {
    magic.starts_with(b"fLaC")
}
