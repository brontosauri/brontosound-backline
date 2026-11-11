//! Library archives (Decent Sampler's `.dslibrary`): zip files of presets and samples, read in place. A path inside one
//! reads like a folder (`Lib.dslibrary/Samples/a.flac`); stored entries are read straight from
//! the archive, so their samples stream like any file; compressed entries are inflated.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::SystemTime;

/// Biggest entry inflated into memory, and biggest central directory read.
const MAX_INFLATE: u64 = 1 << 30;
const MAX_DIRECTORY: u64 = 64 << 20;

/// A seekable window on a file: the whole file, or one stored entry of an archive.
pub(crate) struct Region {
    file: File,
    base: u64,
    len: u64,
    pos: u64,
}

impl Region {
    fn new(mut file: File, base: u64, len: u64) -> std::io::Result<Region> {
        file.seek(SeekFrom::Start(base))?;
        Ok(Region { file, base, len, pos: 0 })
    }

    pub(crate) fn len(&self) -> u64 {
        self.len
    }
}

impl Read for Region {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let left = usize::try_from(self.len.saturating_sub(self.pos)).unwrap_or(usize::MAX);
        let n = buf.len().min(left);
        let got = self.file.read(buf.get_mut(..n).unwrap_or_default())?;
        self.pos += got as u64;
        Ok(got)
    }
}

impl Seek for Region {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let at = match to {
            SeekFrom::Start(n) => i128::from(n),
            SeekFrom::End(d) => i128::from(self.len) + i128::from(d),
            SeekFrom::Current(d) => i128::from(self.pos) + i128::from(d),
        };
        if at < 0 {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "seek before start"));
        }
        self.pos = u64::try_from(at).unwrap_or(u64::MAX).min(self.len);
        self.file.seek(SeekFrom::Start(self.base + self.pos))?;
        Ok(self.pos)
    }
}

impl symphonia::core::io::MediaSource for Region {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        Some(self.len)
    }
}

/// A sample's bytes: readable in place, or inflated.
pub(crate) enum Opened {
    Region(Region),
    Bytes(Vec<u8>),
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    /// Offset of the entry's local header.
    header: u64,
    compressed: u64,
    size: u64,
    deflated: bool,
}

/// An archive's directory.
pub(crate) struct Archive {
    /// By name as stored, and by lower-case name.
    entries: HashMap<String, Entry>,
    lower: HashMap<String, String>,
}

impl Archive {
    fn find(&self, name: &str) -> Option<Entry> {
        let name = name.trim_start_matches('/');
        self.entries
            .get(name)
            .or_else(|| self.lower.get(&name.to_lowercase()).and_then(|n| self.entries.get(n)))
            .copied()
    }

    /// Entry names ending in `suffix` (any case).
    pub(crate) fn names_ending(&self, suffix: &str) -> Vec<String> {
        let mut out: Vec<String> = self
            .entries
            .keys()
            .filter(|n| n.to_lowercase().ends_with(suffix) && !n.starts_with("__MACOSX") && !n.contains("/."))
            .cloned()
            .collect();
        out.sort();
        out
    }
}

pub(crate) fn is_archive(name: &str) -> bool {
    name.to_lowercase().ends_with(".dslibrary")
}

/// The archive a path goes through, and the entry it names inside it.
pub(crate) fn split(path: &Path) -> Option<(PathBuf, String)> {
    let mut archive = PathBuf::new();
    let mut parts = path.components();
    while let Some(c) = parts.next() {
        archive.push(c);
        if let Component::Normal(name) = c
            && is_archive(&name.to_string_lossy())
            && archive.is_file()
        {
            let rest: Vec<String> = parts.map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
            return Some((archive, rest.join("/")));
        }
    }
    None
}

fn le16(b: &[u8], at: usize) -> u64 {
    b.get(at..at + 2).map_or(0, |x| u64::from(u16::from_le_bytes([x[0], x[1]])))
}
fn le32(b: &[u8], at: usize) -> u64 {
    b.get(at..at + 4).map_or(0, |x| u64::from(u32::from_le_bytes([x[0], x[1], x[2], x[3]])))
}
fn le64(b: &[u8], at: usize) -> u64 {
    b.get(at..at + 8).map_or(0, |x| u64::from_le_bytes([x[0], x[1], x[2], x[3], x[4], x[5], x[6], x[7]]))
}

fn read_at(f: &mut File, at: u64, len: u64) -> std::io::Result<Vec<u8>> {
    f.seek(SeekFrom::Start(at))?;
    let mut buf = Vec::new();
    f.by_ref().take(len).read_to_end(&mut buf)?;
    Ok(buf)
}

/// Reads an archive's central directory (zip and zip64).
fn read_index(path: &Path) -> Result<Archive, String> {
    let mut f = File::open(path).map_err(|e| e.to_string())?;
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    let tail_len = len.min(65_557);
    let tail = read_at(&mut f, len - tail_len, tail_len).map_err(|e| e.to_string())?;
    let eocd = (0..tail.len().saturating_sub(21))
        .rev()
        .find(|i| tail.get(*i..*i + 4) == Some(b"PK\x05\x06"))
        .ok_or("not a zip archive")?;
    let (mut count, mut size, mut offset) = (le16(&tail, eocd + 10), le32(&tail, eocd + 12), le32(&tail, eocd + 16));
    if (count == 0xFFFF || size == 0xFFFF_FFFF || offset == 0xFFFF_FFFF)
        && eocd >= 20
        && tail.get(eocd - 20..eocd - 16) == Some(b"PK\x06\x07")
    {
        let at = le64(&tail, eocd - 20 + 8);
        let z = read_at(&mut f, at, 56).map_err(|e| e.to_string())?;
        if z.get(0..4) == Some(b"PK\x06\x06") {
            (count, size, offset) = (le64(&z, 32), le64(&z, 40), le64(&z, 48));
        }
    }
    if size > MAX_DIRECTORY || offset.saturating_add(size) > len {
        return Err("damaged zip directory".into());
    }
    let dir = read_at(&mut f, offset, size).map_err(|e| e.to_string())?;
    let mut entries = HashMap::new();
    let mut at = 0usize;
    for _ in 0..count.min(1 << 20) {
        if dir.get(at..at + 4) != Some(b"PK\x01\x02") {
            break;
        }
        let flags = le16(&dir, at + 8);
        let method = le16(&dir, at + 10);
        let (mut compressed, mut size, mut header) = (le32(&dir, at + 20), le32(&dir, at + 24), le32(&dir, at + 42));
        let (name_len, extra_len, comment_len) =
            (le16(&dir, at + 28) as usize, le16(&dir, at + 30) as usize, le16(&dir, at + 32) as usize);
        let name = dir.get(at + 46..at + 46 + name_len).map(String::from_utf8_lossy).unwrap_or_default().into_owned();
        // Zip64 sizes and offset, for the fields that overflowed.
        let extra = dir.get(at + 46 + name_len..at + 46 + name_len + extra_len).unwrap_or_default();
        let mut e = 0;
        while e + 4 <= extra.len() {
            let (id, n) = (le16(extra, e), le16(extra, e + 2) as usize);
            if id == 1 {
                let mut k = e + 4;
                for field in [&mut size, &mut compressed, &mut header] {
                    if *field == 0xFFFF_FFFF {
                        *field = le64(extra, k);
                        k += 8;
                    }
                }
            }
            e += 4 + n;
        }
        at += 46 + name_len + extra_len + comment_len;
        let encrypted = flags & 1 != 0;
        if !name.ends_with('/') && !encrypted && (method == 0 || method == 8) {
            entries.insert(name, Entry { header, compressed, size, deflated: method == 8 });
        }
    }
    let lower = entries.keys().map(|n| (n.to_lowercase(), n.clone())).collect();
    Ok(Archive { entries, lower })
}

/// The directory of the archive at `path`, read again when the file changed.
pub(crate) fn index(path: &Path) -> Result<Arc<Archive>, String> {
    type Cache = Mutex<HashMap<PathBuf, (Option<SystemTime>, Arc<Archive>)>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let time = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    let cache = CACHE.get_or_init(Mutex::default);
    if let Some((t, a)) = cache.lock().unwrap_or_else(PoisonError::into_inner).get(path)
        && *t == time
    {
        return Ok(Arc::clone(a));
    }
    let a = Arc::new(read_index(path).map_err(|e| format!("{}: {e}", path.display()))?);
    cache.lock().unwrap_or_else(PoisonError::into_inner).insert(path.to_path_buf(), (time, Arc::clone(&a)));
    Ok(a)
}

/// Opens a file, or an entry of an archive on the way to it.
pub(crate) fn open(path: &Path) -> Result<Opened, String> {
    if let Ok(f) = File::open(path) {
        let len = f.metadata().map_err(|e| e.to_string())?.len();
        return Region::new(f, 0, len).map(Opened::Region).map_err(|e| e.to_string());
    }
    let (archive, name) = split(path).ok_or("not found")?;
    let entry = index(&archive)?.find(&name).ok_or("not found")?;
    let mut f = File::open(&archive).map_err(|e| e.to_string())?;
    let local = read_at(&mut f, entry.header, 30).map_err(|e| e.to_string())?;
    if local.get(0..4) != Some(b"PK\x03\x04") {
        return Err("damaged archive".into());
    }
    let data = entry.header + 30 + le16(&local, 26) + le16(&local, 28);
    if !entry.deflated {
        return Region::new(f, data, entry.size).map(Opened::Region).map_err(|e| e.to_string());
    }
    if entry.size > MAX_INFLATE {
        return Err("too large".into());
    }
    let packed = read_at(&mut f, data, entry.compressed).map_err(|e| e.to_string())?;
    miniz_oxide::inflate::decompress_to_vec_with_limit(&packed, entry.size as usize)
        .map(Opened::Bytes)
        .map_err(|_| "damaged archive entry".into())
}

/// A whole file or archive entry (presets).
pub(crate) fn read(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    match open(path)? {
        Opened::Bytes(b) => Ok(b),
        Opened::Region(mut r) => {
            if r.len() > limit {
                return Err("too large".into());
            }
            let mut b = Vec::new();
            r.read_to_end(&mut b).map_err(|e| e.to_string())?;
            Ok(b)
        }
    }
}

/// Whether a path names a file, or an entry of an archive.
pub(crate) fn exists(path: &Path) -> bool {
    path.is_file() || split(path).is_some_and(|(a, name)| index(&a).is_ok_and(|x| x.find(&name).is_some()))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A zip of `(name, data, deflate)`.
    pub(crate) fn zip(path: &Path, files: &[(&str, &[u8], bool)]) {
        let mut out = Vec::new();
        let mut dir = Vec::new();
        for (name, data, deflate) in files {
            let body = if *deflate { miniz_oxide::deflate::compress_to_vec(data, 6) } else { data.to_vec() };
            let header = out.len() as u32;
            let method: u16 = if *deflate { 8 } else { 0 };
            let mut local = b"PK\x03\x04".to_vec();
            local.extend([20, 0, 0, 0]);
            local.extend(method.to_le_bytes());
            local.extend([0; 8]);
            local.extend((body.len() as u32).to_le_bytes());
            local.extend((data.len() as u32).to_le_bytes());
            local.extend((name.len() as u16).to_le_bytes());
            local.extend(0u16.to_le_bytes());
            local.extend(name.as_bytes());
            out.extend(local);
            out.extend(&body);
            let mut c = b"PK\x01\x02".to_vec();
            c.extend([20, 0, 20, 0, 0, 0]);
            c.extend(method.to_le_bytes());
            c.extend([0; 8]);
            c.extend((body.len() as u32).to_le_bytes());
            c.extend((data.len() as u32).to_le_bytes());
            c.extend((name.len() as u16).to_le_bytes());
            c.extend([0; 12]);
            c.extend(header.to_le_bytes());
            c.extend(name.as_bytes());
            dir.extend(c);
        }
        let offset = out.len() as u32;
        out.extend(&dir);
        out.extend(b"PK\x05\x06");
        out.extend([0; 4]);
        out.extend((files.len() as u16).to_le_bytes());
        out.extend((files.len() as u16).to_le_bytes());
        out.extend((dir.len() as u32).to_le_bytes());
        out.extend(offset.to_le_bytes());
        out.extend([0, 0]);
        std::fs::write(path, out).unwrap();
    }

    #[test]
    fn reads_stored_and_deflated_entries() {
        let dir = std::env::temp_dir().join(format!("backline-ds-zip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let lib = dir.join("Lib.dslibrary");
        let big: Vec<u8> = (0..5000u32).flat_map(|i| (i % 7).to_le_bytes()).collect();
        zip(&lib, &[("Piano/Piano.dspreset", b"<DecentSampler/>", true), ("Piano/Samples/A.wav", &big, false)]);
        assert_eq!(split(&lib.join("Piano/Samples/A.wav")), Some((lib.clone(), "Piano/Samples/A.wav".into())));
        assert_eq!(read(&lib.join("Piano/Piano.dspreset"), 1 << 20).unwrap(), b"<DecentSampler/>");
        // Stored entries are windows on the archive: seekable, bounded.
        let Ok(Opened::Region(mut r)) = open(&lib.join("piano/samples/a.wav")) else { panic!("not a region") };
        assert_eq!(r.len(), big.len() as u64);
        r.seek(SeekFrom::Start(400)).unwrap();
        let mut b = Vec::new();
        r.read_to_end(&mut b).unwrap();
        assert_eq!(b, big[400..]);
        assert!(exists(&lib.join("Piano/Piano.dspreset")) && !exists(&lib.join("Piano/Nope.dspreset")));
        assert_eq!(index(&lib).unwrap().names_ending(".dspreset"), ["Piano/Piano.dspreset"]);
        std::fs::write(dir.join("junk.dslibrary"), b"PK\x05\x06 not really").unwrap();
        assert!(index(&dir.join("junk.dslibrary")).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}
