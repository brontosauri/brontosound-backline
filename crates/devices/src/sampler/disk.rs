//! Sample files, for every sampler engine: the first frames of each file live in memory (the
//! *head*), the rest streams from disk while a note plays. WAV, AIFF and FLAC stream; files
//! that loop or are short, and other formats, load whole.
//!
//! One background thread does all file reading. Voices on the audio thread talk to it through
//! atomics only: a voice asks for frames from its [`Slot`], the thread fills the slot's ring. It
//! also runs what engines hand it as [`Tend`] (Decent Sampler's convolution engines).

use super::archive::{self, Opened, Region};
use super::flac::{Flac, is_flac};
use std::collections::HashMap;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};
use std::time::Duration;

/// Frames kept in memory from where a zone starts (Decent Sampler keeps 32768; ARIA's default
/// pre-caching is 32 kB).
pub(crate) const HEAD: u64 = 32_768;
/// Frames in a voice's stream ring.
pub(crate) const RING: u64 = 16_384;
/// Frames read from disk at a time.
const CHUNK: u64 = 4_096;
/// Biggest file decoded whole into memory.
const MAX_WHOLE_BYTES: u64 = 1 << 30;
/// Streamed reads: most files kept open.
const MAX_OPEN: usize = 256;
/// Biggest file read into memory to decode it whole.
const MAX_FILE: u64 = 1 << 30;

/// Uncompressed PCM in a file: what streaming needs to read any frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Pcm {
    offset: u64,
    channels: u16,
    /// Bytes per sample.
    width: u16,
    float: bool,
    big_endian: bool,
}

impl Pcm {
    fn frame_bytes(&self) -> u64 {
        u64::from(self.channels) * u64::from(self.width)
    }

    /// Decodes one sample of `b`; 0 for formats it does not know.
    fn sample(&self, b: &[u8]) -> f32 {
        // Little-endian bytes, zero-padded to 8.
        let n = usize::from(self.width).min(8);
        let mut x = [0u8; 8];
        for (i, v) in b.iter().take(n).enumerate() {
            if let Some(d) = x.get_mut(if self.big_endian { n - 1 - i } else { i }) {
                *d = *v;
            }
        }
        let [a, b, c, d, ..] = x;
        let v = match (self.width, self.float) {
            (1, false) => (f32::from(a) - 128.0) / 128.0,
            (2, false) => f32::from(i16::from_le_bytes([a, b])) / 32_768.0,
            (3, false) => (i32::from_le_bytes([0, a, b, c]) >> 8) as f32 / 8_388_608.0,
            (4, false) => i32::from_le_bytes([a, b, c, d]) as f32 / 2_147_483_648.0,
            (4, true) => f32::from_le_bytes([a, b, c, d]),
            (8, true) => f64::from_le_bytes(x) as f32,
            _ => 0.0,
        };
        if v.is_finite() { v } else { 0.0 }
    }
}

/// What a file holds.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Header {
    pub rate: f32,
    pub channels: usize,
    pub frames: u64,
    /// First loop of a WAV `smpl` chunk, end inclusive.
    pub looped: Option<(u64, u64)>,
    /// `None`: compressed, decoded whole.
    pub pcm: Option<Pcm>,
}

fn u16_le(b: &[u8], at: usize) -> u16 {
    b.get(at..at + 2).map_or(0, |x| u16::from_le_bytes([x[0], x[1]]))
}
fn u32_le(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4).map_or(0, |x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]))
}
fn u16_be(b: &[u8], at: usize) -> u16 {
    b.get(at..at + 2).map_or(0, |x| u16::from_be_bytes([x[0], x[1]]))
}
fn u32_be(b: &[u8], at: usize) -> u32 {
    b.get(at..at + 4).map_or(0, |x| u32::from_be_bytes([x[0], x[1], x[2], x[3]]))
}

/// The 80-bit IEEE extended float AIFF stores its sample rate in.
fn extended(b: &[u8]) -> f64 {
    let exp = i32::from(u16_be(b, 0) & 0x7FFF) - 16_383 - 63;
    let mantissa = b.get(2..10).map_or(0, |x| u64::from_be_bytes([x[0], x[1], x[2], x[3], x[4], x[5], x[6], x[7]]));
    mantissa as f64 * 2f64.powi(exp.clamp(-1000, 1000))
}

fn read_chunk<R: Read>(f: &mut R, len: u64) -> std::io::Result<Vec<u8>> {
    let mut buf = Vec::new();
    f.by_ref().take(len.min(1 << 20)).read_to_end(&mut buf)?;
    Ok(buf)
}

/// Reads the WAV or AIFF header of `f`, `len` bytes long; `Ok(None)` for other formats.
pub(crate) fn header<R: Read + Seek>(f: &mut R, len: u64) -> std::io::Result<Option<Header>> {
    let mut head = [0u8; 12];
    f.seek(SeekFrom::Start(0))?;
    if f.read_exact(&mut head).is_err() {
        return Ok(None);
    }
    let wav = &head[0..4] == b"RIFF" && &head[8..12] == b"WAVE";
    let aiff = &head[0..4] == b"FORM" && (&head[8..12] == b"AIFF" || &head[8..12] == b"AIFC");
    if !wav && !aiff {
        return Ok(None);
    }
    let mut at = 12u64;
    let (mut rate, mut channels, mut bits, mut float, mut big) = (0.0f64, 0u16, 0u16, false, aiff);
    let (mut data, mut frames, mut looped) = (None, 0u64, None);
    let mut supported = true;
    while at + 8 <= len {
        f.seek(SeekFrom::Start(at))?;
        let mut ch = [0u8; 8];
        f.read_exact(&mut ch)?;
        let id = [ch[0], ch[1], ch[2], ch[3]];
        let size = u64::from(if wav { u32_le(&ch, 4) } else { u32_be(&ch, 4) });
        let body = at + 8;
        match &id {
            b"fmt " if wav => {
                let b = read_chunk(f, size)?;
                let mut tag = u16_le(&b, 0);
                if tag == 0xFFFE {
                    tag = u16_le(&b, 24);
                }
                channels = u16_le(&b, 2);
                rate = f64::from(u32_le(&b, 4));
                bits = u16_le(&b, 14);
                float = tag == 3;
                supported = tag == 1 || tag == 3;
            }
            b"data" if wav => {
                data = Some(body);
                frames = size.min(len.saturating_sub(body));
            }
            b"smpl" if wav => {
                let b = read_chunk(f, size)?;
                if u32_le(&b, 28) > 0 {
                    let (s, e) = (u64::from(u32_le(&b, 36 + 8)), u64::from(u32_le(&b, 36 + 12)));
                    if e > s {
                        looped = Some((s, e));
                    }
                }
            }
            b"COMM" if aiff => {
                let b = read_chunk(f, size)?;
                channels = u16_be(&b, 0);
                frames = u64::from(u32_be(&b, 2));
                bits = u16_be(&b, 6);
                rate = b.get(8..18).map_or(0.0, extended);
                if &head[8..12] == b"AIFC" {
                    match b.get(18..22) {
                        Some(b"NONE") | Some(b"twos") => {}
                        Some(b"sowt") => big = false,
                        Some(b"fl32") | Some(b"FL32") => float = true,
                        Some(b"fl64") | Some(b"FL64") => float = true,
                        _ => supported = false,
                    }
                }
            }
            b"SSND" if aiff => {
                let b = read_chunk(f, 8)?;
                data = Some(body + 8 + u64::from(u32_be(&b, 0)));
            }
            _ => {}
        }
        at = body + size + (size & 1);
    }
    let width = bits.div_ceil(8);
    let ok = supported && data.is_some() && channels > 0 && (1..=8).contains(&width) && rate > 0.0;
    if !ok {
        return Ok(None);
    }
    let pcm = Pcm { offset: data.unwrap_or(0), channels, width, float, big_endian: big };
    if wav {
        frames /= pcm.frame_bytes().max(1);
    }
    let fits = pcm.offset + frames * pcm.frame_bytes() <= len;
    if !fits {
        frames = len.saturating_sub(pcm.offset) / pcm.frame_bytes().max(1);
    }
    Ok(Some(Header { rate: rate as f32, channels: usize::from(channels), frames, looped, pcm: Some(pcm) }))
}

/// Reads `n` frames from `from` into planar `out` (at most two channels; mono files fill one).
fn read_frames<R: Read + Seek>(f: &mut R, pcm: &Pcm, from: u64, n: u64, out: &mut [Vec<f32>]) -> std::io::Result<u64> {
    let fb = pcm.frame_bytes();
    f.seek(SeekFrom::Start(pcm.offset + from * fb))?;
    let mut bytes = vec![0u8; (n * fb) as usize];
    let mut got = 0;
    while got < bytes.len() {
        match f.read(bytes.get_mut(got..).unwrap_or_default())? {
            0 => break,
            k => got += k,
        }
    }
    let frames = got as u64 / fb.max(1);
    let w = usize::from(pcm.width);
    for (c, ch) in out.iter_mut().enumerate() {
        let src = c.min(usize::from(pcm.channels) - 1);
        for i in 0..frames as usize {
            let at = i * fb as usize + src * w;
            ch.push(bytes.get(at..at + w).map_or(0.0, |b| pcm.sample(b)));
        }
    }
    Ok(frames)
}

/// How frames past the head are read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Stream {
    Pcm(Pcm),
    Flac,
}

/// A file once its header and head are in memory.
pub(crate) struct Loaded {
    pub rate: f32,
    pub frames: u64,
    pub looped: Option<(u64, u64)>,
    /// Planar, one or two channels: the first `head_len` frames (all of them when `stream` is
    /// `None`).
    pub head: Vec<Vec<f32>>,
    /// Streams the frames past the head; `None`: the head is the whole file.
    pub stream: Option<Stream>,
}

impl Loaded {
    pub(crate) fn head_len(&self) -> u64 {
        self.head.iter().map(Vec::len).min().unwrap_or(0) as u64
    }
}

/// One sample file, shared by every instrument that plays it. Its path may run through an
/// archive.
pub(crate) struct SampleFile {
    pub path: PathBuf,
    /// Frames to keep in memory, unless it loads whole.
    head: u64,
    /// Load it whole: it loops.
    whole: bool,
    /// Load it whole if it has loop points.
    whole_if_looped: bool,
    pub data: OnceLock<Result<Loaded, String>>,
}

impl SampleFile {
    fn load(&self) -> Result<Loaded, String> {
        let name =
            self.path.file_name().map_or_else(|| self.path.display().to_string(), |n| n.to_string_lossy().into_owned());
        self.read().map_err(|e| format!("{name}: {e}"))
    }

    fn read(&self) -> Result<Loaded, String> {
        let err = |e: std::io::Error| e.to_string();
        match archive::open(&self.path)? {
            Opened::Region(mut r) => {
                let len = r.len();
                if let Some(h) = header(&mut r, len).map_err(err)? {
                    return self.pcm(&mut r, h);
                }
                let mut magic = [0u8; 4];
                r.seek(SeekFrom::Start(0)).map_err(err)?;
                r.read_exact(&mut magic).map_err(err)?;
                r.seek(SeekFrom::Start(0)).map_err(err)?;
                if is_flac(&magic) {
                    return self.flac(Flac::open(r)?);
                }
                if len > MAX_FILE {
                    return Err("too large".into());
                }
                let mut bytes = Vec::new();
                r.read_to_end(&mut bytes).map_err(err)?;
                decode_whole(&bytes, &self.path)
            }
            Opened::Bytes(bytes) => {
                let mut c = Cursor::new(&bytes[..]);
                match header(&mut c, bytes.len() as u64).map_err(err)? {
                    Some(h) => Ok(Loaded { stream: None, ..self.pcm_whole(&mut c, h)? }),
                    None => decode_whole(&bytes, &self.path),
                }
            }
        }
    }

    /// Whether to load all of a file of `frames` with loop points `looped`.
    fn loads_whole(&self, frames: u64, looped: bool) -> bool {
        self.whole || (self.whole_if_looped && looped) || frames <= self.head + RING
    }

    fn pcm<R: Read + Seek>(&self, r: &mut R, h: Header) -> Result<Loaded, String> {
        let Some(pcm) = h.pcm else { return Err("unsupported format".into()) };
        if self.loads_whole(h.frames, h.looped.is_some()) {
            return self.pcm_whole(r, h);
        }
        let n = self.head.min(h.frames);
        let mut head = vec![Vec::with_capacity(n as usize); h.channels.clamp(1, 2)];
        read_frames(r, &pcm, 0, n, &mut head).map_err(|e| e.to_string())?;
        Ok(Loaded { rate: h.rate, frames: h.frames, looped: h.looped, head, stream: Some(Stream::Pcm(pcm)) })
    }

    fn pcm_whole<R: Read + Seek>(&self, r: &mut R, h: Header) -> Result<Loaded, String> {
        let Some(pcm) = h.pcm else { return Err("unsupported format".into()) };
        if h.frames * pcm.frame_bytes() > MAX_WHOLE_BYTES {
            return Err("too large".into());
        }
        let mut head = vec![Vec::with_capacity(h.frames as usize); h.channels.clamp(1, 2)];
        read_frames(r, &pcm, 0, h.frames, &mut head).map_err(|e| e.to_string())?;
        let frames = head.first().map_or(0, Vec::len) as u64;
        Ok(Loaded { rate: h.rate, frames, looped: h.looped, head, stream: None })
    }

    fn flac(&self, mut f: Flac) -> Result<Loaded, String> {
        let whole = self.loads_whole(f.frames, false);
        let n = if whole { f.frames } else { self.head.min(f.frames) };
        if n.saturating_mul(f.channels() as u64 * 4) > MAX_WHOLE_BYTES {
            return Err("too large".into());
        }
        let mut head = vec![Vec::with_capacity(n as usize); f.channels()];
        let got = f.read(n as usize, &mut head)? as u64;
        let frames = if whole || got < n { got } else { f.frames };
        let stream = (!whole && got == n).then_some(Stream::Flac);
        Ok(Loaded { rate: f.rate, frames, looped: None, head, stream })
    }
}

/// Formats the disk thread can't stream (MP3, Ogg, unusual WAVs...), decoded whole by Soundcraft.
fn decode_whole(bytes: &[u8], path: &Path) -> Result<Loaded, String> {
    let ext = path.extension().and_then(|e| e.to_str());
    let (_, buf) = soundcraft_audio_io::decode(bytes, ext).map_err(|e| e.to_string())?;
    let mut head = buf.channels;
    head.truncate(2);
    let frames = head.iter().map(Vec::len).min().unwrap_or(0) as u64;
    if head.is_empty() || frames == 0 {
        return Err("no audio".into());
    }
    Ok(Loaded { rate: buf.sample_rate.max(1) as f32, frames, looped: None, head, stream: None })
}

/// A voice's stream: the disk thread fills `ring` with frames from `from` on.
pub(crate) struct Slot {
    /// `generation << 32 | file index`; generation 0 is idle. Written by the voice.
    req: AtomicU64,
    /// First frame to stream, written before `req`.
    from: AtomicU64,
    /// Generation whose frames are in the ring.
    ready: AtomicU32,
    /// Frames `from..write` are in the ring.
    write: AtomicU64,
    /// The voice no longer needs frames before this.
    read: AtomicU64,
    /// Two channels interleaved, `f32` bits: frame `n` is at `(n % RING) * 2`.
    ring: Box<[AtomicU32]>,
}

impl Slot {
    fn new() -> Slot {
        Slot {
            req: AtomicU64::new(0),
            from: AtomicU64::new(0),
            ready: AtomicU32::new(0),
            write: AtomicU64::new(0),
            read: AtomicU64::new(0),
            ring: (0..RING * 2).map(|_| AtomicU32::new(0)).collect(),
        }
    }

    /// Asks for `file` from frame `from` on; returns the request's generation.
    pub(crate) fn request(&self, file: u32, from: u64) -> u32 {
        let generation = ((self.req.load(Ordering::Relaxed) >> 32) as u32).wrapping_add(1).max(1);
        self.from.store(from, Ordering::Relaxed);
        self.read.store(from, Ordering::Relaxed);
        self.req.store(u64::from(generation) << 32 | u64::from(file), Ordering::Release);
        generation
    }

    /// Stops streaming. Keeps the generation, so the next request can't be mistaken for an
    /// old one.
    pub(crate) fn stop(&self) {
        let generation = self.req.load(Ordering::Relaxed) & 0xFFFF_FFFF_0000_0000;
        self.req.store(generation | u64::from(u32::MAX), Ordering::Release);
    }

    /// Frames below this are readable for generation `generation` (0 when not ready yet).
    pub(crate) fn available(&self, generation: u32) -> u64 {
        if self.ready.load(Ordering::Acquire) != generation {
            return 0;
        }
        self.write.load(Ordering::Acquire)
    }

    /// Frame `n` (must be below [`Slot::available`]).
    pub(crate) fn frame(&self, n: u64) -> (f32, f32) {
        let i = (n % RING) as usize * 2;
        let get = |i: usize| self.ring.get(i).map_or(0.0, |x| f32::from_bits(x.load(Ordering::Relaxed)));
        (get(i), get(i + 1))
    }

    /// The voice is done with frames before `n`. While it still plays from memory the stream
    /// stays where it starts, so the ring fills ahead.
    pub(crate) fn release_before(&self, n: u64) {
        self.read.store(n.max(self.from.load(Ordering::Relaxed)), Ordering::Release);
    }
}

/// Work an engine wants done on the disk thread. Returns whether it did something.
pub(crate) trait Tend: Send + Sync {
    fn tend(&self, files: &[Arc<SampleFile>]) -> bool;
}

/// An instrument's files, one stream slot per voice, and what the disk thread tends for it.
pub(crate) struct Pool {
    /// Unique for the life of the program: names the pool's decoders on the disk thread.
    id: u64,
    pub files: Vec<Arc<SampleFile>>,
    pub slots: Vec<Slot>,
    pub tended: Vec<Arc<dyn Tend>>,
}

impl Pool {
    pub(crate) fn new(files: Vec<Arc<SampleFile>>, voices: usize, tended: Vec<Arc<dyn Tend>>) -> Arc<Pool> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let streams = files.iter().any(|f| !f.whole);
        let slots = if streams { (0..voices).map(|_| Slot::new()).collect() } else { Vec::new() };
        let pool = Arc::new(Pool { id: NEXT.fetch_add(1, Ordering::Relaxed), files, slots, tended });
        let d = disk();
        lock(&d.pools).push(Arc::downgrade(&pool));
        for f in &pool.files {
            if f.data.get().is_none() {
                d.send(Arc::clone(f));
            }
        }
        pool
    }
}

struct Disk {
    pools: Mutex<Vec<Weak<Pool>>>,
    files: Mutex<HashMap<PathBuf, Weak<SampleFile>>>,
    jobs: Mutex<Option<Sender<Arc<SampleFile>>>>,
}

impl Disk {
    fn send(&self, f: Arc<SampleFile>) {
        let mut jobs = lock(&self.jobs);
        if jobs.is_none() {
            let (tx, rx) = channel();
            match std::thread::Builder::new().name("sampler-disk".into()).spawn(move || run(rx)) {
                Ok(_) => *jobs = Some(tx),
                Err(e) => log::warn!("sampler: no disk thread: {e}"),
            }
        }
        match jobs.as_ref() {
            Some(tx) => _ = tx.send(f),
            None => _ = f.data.set(Err("cannot read files here".into())),
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn disk() -> &'static Disk {
    static D: OnceLock<Disk> = OnceLock::new();
    D.get_or_init(|| Disk { pools: Mutex::new(Vec::new()), files: Mutex::new(HashMap::new()), jobs: Mutex::new(None) })
}

/// The shared file for `path`, loading (in the background) at least `head` frames, whole when
/// `whole`, or whole when it has loop points with `whole_if_looped`.
pub(crate) fn file(path: &Path, head: u64, whole: bool, whole_if_looped: bool) -> Arc<SampleFile> {
    let mut files = lock(&disk().files);
    files.retain(|_, f| f.strong_count() > 0);
    if let Some(f) = files.get(path).and_then(Weak::upgrade)
        && f.head >= head
        && (f.whole || !whole)
        && (f.whole || f.whole_if_looped || !whole_if_looped)
    {
        return f;
    }
    let f = Arc::new(SampleFile { path: path.to_path_buf(), head, whole, whole_if_looped, data: OnceLock::new() });
    files.insert(path.to_path_buf(), Arc::downgrade(&f));
    f
}

/// How the shared file at `path` loaded; `None` while loading or when no instrument uses it.
pub(crate) fn state(path: &Path) -> Option<Result<(), String>> {
    let f = lock(&disk().files).get(path).and_then(Weak::upgrade)?;
    f.data.get().map(|r| r.as_ref().map(|_| ()).map_err(Clone::clone))
}

/// What the disk thread keeps between passes: files open for PCM reads, one FLAC decoder per
/// streaming voice (by pool, slot and generation), and the frames just read.
struct Readers {
    open: HashMap<PathBuf, Region>,
    flac: HashMap<(u64, usize), (u32, Flac)>,
    buf: Vec<Vec<f32>>,
}

/// The disk thread: keeps every stream fed, loads files in between.
fn run(jobs: Receiver<Arc<SampleFile>>) {
    let buf = (0..2).map(|_| Vec::with_capacity(CHUNK as usize)).collect();
    let mut readers = Readers { open: HashMap::new(), flac: HashMap::new(), buf };
    loop {
        let pools: Vec<Arc<Pool>> = {
            let mut p = lock(&disk().pools);
            p.retain(|w| w.strong_count() > 0);
            p.iter().filter_map(Weak::upgrade).collect()
        };
        let mut busy = false;
        for pool in &pools {
            for (i, slot) in pool.slots.iter().enumerate() {
                busy |= feed(slot, (pool.id, i), pool, &mut readers);
            }
            for t in &pool.tended {
                busy |= t.tend(&pool.files);
            }
        }
        readers.flac.retain(|(id, _), _| pools.iter().any(|p| p.id == *id));
        drop(pools);
        let job = if busy {
            jobs.try_recv().map_err(|e| match e {
                std::sync::mpsc::TryRecvError::Empty => RecvTimeoutError::Timeout,
                std::sync::mpsc::TryRecvError::Disconnected => RecvTimeoutError::Disconnected,
            })
        } else {
            jobs.recv_timeout(Duration::from_millis(2))
        };
        match job {
            Ok(f) => {
                if f.data.get().is_none() {
                    let r = f.load();
                    if let Err(e) = &r {
                        log::warn!("sampler: {e}");
                    }
                    let _ = f.data.set(r);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// Reads `n` frames of `file` from `from` into `readers.buf`, with whichever reader its format
/// needs.
fn read_stream(
    file: &SampleFile,
    stream: Stream,
    (key, generation): ((u64, usize), u32),
    from: u64,
    n: u64,
    readers: &mut Readers,
) -> Result<u64, String> {
    match stream {
        Stream::Pcm(pcm) => {
            if !readers.open.contains_key(&file.path) {
                if readers.open.len() >= MAX_OPEN {
                    readers.open.clear();
                }
                if let Opened::Region(r) = archive::open(&file.path)? {
                    readers.open.insert(file.path.clone(), r);
                }
            }
            let r = readers.open.get_mut(&file.path).ok_or("not readable")?;
            read_frames(r, &pcm, from, n, &mut readers.buf).map_err(|e| e.to_string())
        }
        Stream::Flac => {
            if readers.flac.get(&key).is_none_or(|(g, _)| *g != generation) {
                let Opened::Region(r) = archive::open(&file.path)? else { return Err("not readable".into()) };
                let mut f = Flac::open(r)?;
                f.seek(from)?;
                readers.flac.insert(key, (generation, f));
            }
            let (_, f) = readers.flac.get_mut(&key).ok_or("not readable")?;
            f.read(n as usize, &mut readers.buf).map(|g| g as u64)
        }
    }
}

/// Fills one slot's ring as far as it goes. True when it read something.
fn feed(slot: &Slot, key: (u64, usize), pool: &Pool, readers: &mut Readers) -> bool {
    let req = slot.req.load(Ordering::Acquire);
    let generation = (req >> 32) as u32;
    let file = pool.files.get((req & 0xFFFF_FFFF) as usize).filter(|_| generation != 0);
    let Some((file, Ok(loaded))) = file.and_then(|f| Some((f, f.data.get()?))) else {
        readers.flac.remove(&key);
        return false;
    };
    let Some(stream) = loaded.stream else { return false };
    if slot.ready.load(Ordering::Relaxed) != generation {
        let from = slot.from.load(Ordering::Relaxed);
        slot.write.store(from, Ordering::Relaxed);
        slot.ready.store(generation, Ordering::Release);
    }
    let mut did = false;
    loop {
        let write = slot.write.load(Ordering::Relaxed);
        let read = slot.read.load(Ordering::Acquire);
        let room = RING.saturating_sub(write.saturating_sub(read));
        let n = CHUNK.min(loaded.frames.saturating_sub(write)).min(room);
        if n == 0 || (room < CHUNK && write + room < loaded.frames) {
            return did;
        }
        readers.buf.iter_mut().for_each(Vec::clear);
        let got = match read_stream(file, stream, (key, generation), write, n, readers) {
            Ok(g) if g > 0 => g,
            Ok(_) => return did,
            Err(e) => {
                log::warn!("sampler: {}: {e}", file.path.display());
                return did;
            }
        };
        if slot.req.load(Ordering::Acquire) != req {
            return true;
        }
        let buf = &readers.buf;
        for i in 0..got {
            let at = ((write + i) % RING) as usize * 2;
            let l = buf.first().and_then(|c| c.get(i as usize)).copied().unwrap_or(0.0);
            let r = buf.get(1).and_then(|c| c.get(i as usize)).copied().unwrap_or(l);
            if let (Some(a), Some(b)) = (slot.ring.get(at), slot.ring.get(at + 1)) {
                a.store(l.to_bits(), Ordering::Relaxed);
                b.store(r.to_bits(), Ordering::Relaxed);
            }
        }
        slot.write.store(write + got, Ordering::Release);
        did = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sampler::testing::wav;

    #[test]
    fn reads_wav_headers_and_frames() {
        let dir = std::env::temp_dir().join(format!("backline-ds-disk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let frames: Vec<f32> = (0..1000).map(|i| i as f32 / 1000.0).collect();
        for bits in [16, 24, 32] {
            let p = dir.join(format!("t{bits}.wav"));
            wav(&p, 2, bits, &frames, Some((10, 20)));
            let mut f = std::fs::File::open(&p).unwrap();
            let len = f.metadata().unwrap().len();
            let h = header(&mut f, len).unwrap().unwrap();
            assert_eq!((h.channels, h.frames, h.looped, h.rate), (2, 1000, Some((10, 20)), 48_000.0));
            let pcm = h.pcm.unwrap();
            let mut out = vec![Vec::new(), Vec::new()];
            assert_eq!(read_frames(&mut f, &pcm, 500, 10, &mut out).unwrap(), 10);
            assert!((out[1][0] - 0.5).abs() < 1e-3, "{bits}: {}", out[1][0]);
        }
        let junk = dir.join("junk.wav");
        std::fs::write(&junk, b"RIFF\xff\xff\xff\xffWAVEfmt \xff\xff\xff\xff").unwrap();
        assert!(header(&mut std::fs::File::open(&junk).unwrap(), 24).unwrap().is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn streams_past_the_head() {
        let dir = std::env::temp_dir().join(format!("backline-ds-stream-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let n = HEAD + RING * 3;
        let frames: Vec<f32> = (0..n).map(|i| (i % 1000) as f32 / 1000.0).collect();
        let p = dir.join("long.wav");
        wav(&p, 1, 32, &frames, None);
        let f = file(&p, HEAD, false, false);
        let pool = Pool::new(vec![f], 1, Vec::new());
        let slot = pool.slots.first().unwrap();
        let wait = |cond: &dyn Fn() -> bool| {
            for _ in 0..2000 {
                if cond() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            panic!("timed out");
        };
        wait(&|| pool.files[0].data.get().is_some());
        let loaded = pool.files[0].data.get().unwrap().as_ref().unwrap();
        assert_eq!(loaded.head_len(), HEAD);
        assert!(loaded.stream.is_some());
        let generation = slot.request(0, HEAD);
        wait(&|| slot.available(generation) >= HEAD + RING / 2);
        let (l, r) = slot.frame(HEAD + 123);
        let want = ((HEAD + 123) % 1000) as f32 / 1000.0;
        assert_eq!((l, r), (want, want));
        // It never runs more than a ring ahead of the reader.
        assert!(slot.available(generation) <= HEAD + RING);
        slot.release_before(HEAD + RING);
        wait(&|| slot.available(generation) > HEAD + RING + CHUNK);
        slot.stop();
        std::fs::remove_dir_all(&dir).ok();
    }
}
