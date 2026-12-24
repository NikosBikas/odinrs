//! Samsung firmware packages: `.tar` / `.tar.md5` archives of (often LZ4) images.
//! Images are streamed straight out of the archive; nothing is unpacked to disk.

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail, ensure};
use lz4_flex::frame::FrameDecoder;
use md5::{Digest, Md5};

const LZ4_MAGIC: [u8; 4] = [0x04, 0x22, 0x4d, 0x18];
const SPARSE_MAGIC: [u8; 4] = [0x3a, 0xff, 0x26, 0xed];

/// Part of an open file. Keeps working after the file itself is unlinked, which
/// is how packages unpacked from a zip clean up after themselves.
#[derive(Debug, Clone)]
pub struct Blob {
    file: Arc<File>,
    offset: u64,
    len: u64,
}

struct BlobReader(Blob);

impl Read for BlobReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let b = &mut self.0;
        let want = b.len.min(buf.len() as u64) as usize;
        if want == 0 {
            return Ok(0);
        }
        // Reads at a position, so several readers can share one file.
        #[cfg(unix)]
        let n = std::os::unix::fs::FileExt::read_at(&*b.file, &mut buf[..want], b.offset)?;
        #[cfg(windows)]
        let n = std::os::windows::fs::FileExt::seek_read(&*b.file, &mut buf[..want], b.offset)?;
        b.offset += n as u64;
        b.len -= n as u64;
        Ok(n)
    }
}

impl Blob {
    pub fn new(file: File) -> std::io::Result<Self> {
        let len = file.metadata()?.len();
        Ok(Self {
            file: Arc::new(file),
            offset: 0,
            len,
        })
    }

    pub fn part(&self, offset: u64, len: u64) -> Self {
        let offset = offset.min(self.len);
        Self {
            file: self.file.clone(),
            offset: self.offset + offset,
            len: len.min(self.len - offset),
        }
    }

    pub fn reader(&self) -> impl Read + Send + use<> {
        BufReader::with_capacity(1 << 20, BlobReader(self.clone()))
    }
}

/// A firmware file: on disk, or taken out of a zip.
#[derive(Debug, Clone)]
pub struct Input {
    /// For a file from a zip, the zip's path followed by the file's name.
    pub path: PathBuf,
    pub unpacked: Option<Blob>,
}

impl From<PathBuf> for Input {
    fn from(path: PathBuf) -> Self {
        Self {
            path,
            unpacked: None,
        }
    }
}

impl Input {
    pub fn name(&self) -> String {
        self.path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }

    fn open(&self) -> Result<Blob> {
        if let Some(b) = &self.unpacked {
            return Ok(b.clone());
        }
        File::open(&self.path)
            .and_then(Blob::new)
            .with_context(|| format!("can't open {}", self.path.display()))
    }
}

/// One image, ready to be streamed.
#[derive(Debug, Clone)]
pub struct Image {
    /// File name with any `.lz4` suffix removed.
    pub name: String,
    pub source: PathBuf,
    data: Blob,
    lz4: bool,
    /// Bytes that will be sent to the device.
    pub size: u64,
    /// Bytes it occupies once written (larger than `size` for sparse images).
    pub written: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Checksum {
    Verified,
    /// The archive carries no checksum to compare with.
    Missing,
}

#[derive(Debug)]
pub struct Package {
    pub checksum: Checksum,
    pub images: Vec<Image>,
    /// Archive members that are never flashed, with the reason.
    pub skipped: Vec<(String, &'static str)>,
}

fn read_up_to(r: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

impl Image {
    fn probe(name: &str, source: &Path, data: Blob) -> Result<Self> {
        let mut head = [0u8; 15];
        let n = read_up_to(&mut data.reader(), &mut head)?;
        let lz4 = n >= 4 && head[..4] == LZ4_MAGIC;
        let named_lz4 = name.to_ascii_lowercase().ends_with(".lz4");
        ensure!(lz4 || !named_lz4, "{name} is named .lz4 but isn't LZ4 data");
        let mut image = Self {
            name: if named_lz4 {
                name[..name.len() - 4].to_string()
            } else {
                name.to_string()
            },
            source: source.to_path_buf(),
            size: data.len,
            written: data.len,
            data,
            lz4,
        };
        if lz4 {
            // Decode once up front: gives the exact size and proves the data is
            // intact before the first byte reaches the device.
            image.size = std::io::copy(&mut image.reader()?, &mut std::io::sink())
                .with_context(|| format!("{name} is damaged and can't be decompressed"))?;
        }
        ensure!(image.size > 0, "{name} is empty");
        image.written = image.size;
        let mut sparse = [0u8; 28];
        if read_up_to(&mut image.reader()?, &mut sparse)? == 28 && sparse[..4] == SPARSE_MAGIC {
            let at = |i: usize| {
                u64::from(u32::from_le_bytes([
                    sparse[i],
                    sparse[i + 1],
                    sparse[i + 2],
                    sparse[i + 3],
                ]))
            };
            image.written = at(12) * at(16);
        }
        Ok(image)
    }

    /// A single image file given on the command line.
    pub fn from_file(path: &Path) -> Result<Self> {
        let meta =
            std::fs::metadata(path).with_context(|| format!("can't open {}", path.display()))?;
        ensure!(meta.is_file(), "{} is not a file", path.display());
        if let Some(why) = not_firmware(path) {
            bail!("{}: {why}", path.display());
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let data = Input::from(path.to_path_buf()).open()?;
        Self::probe(&name, path, data)
    }

    /// The image content, decompressed.
    pub fn reader(&self) -> Result<Box<dyn Read + Send>> {
        let raw = self.data.reader();
        Ok(if self.lz4 {
            Box::new(FrameDecoder::new(raw))
        } else {
            Box::new(raw)
        })
    }
}

/// `.tar.md5` files end with the output of `md5sum`: "<32 hex>  <name>\n".
fn split_md5(data: &Blob) -> Result<(u64, Option<String>)> {
    let len = data.len;
    let tail_len = len.min(1024);
    let mut tail = vec![0u8; tail_len as usize];
    data.part(len - tail_len, tail_len)
        .reader()
        .read_exact(&mut tail)?;
    // The archive before it is padded with zero bytes.
    let start = tail.iter().rposition(|&b| b == 0).map_or(0, |i| i + 1);
    let line = &tail[start..];
    if line.len() > 34 && line[..32].iter().all(u8::is_ascii_hexdigit) && line[32] == b' ' {
        let sum = String::from_utf8_lossy(&line[..32]).to_ascii_lowercase();
        return Ok((len - line.len() as u64, Some(sum)));
    }
    Ok((len, None))
}

fn md5_of(data: &Blob) -> Result<String> {
    let mut r = data.reader();
    let mut hash = Md5::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Lets the archive reader jump over images instead of reading them.
struct TarSource {
    data: BlobReader,
    /// Where the archive starts in its file. Positions are counted from there.
    start: u64,
}

impl Read for TarSource {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.data.read(buf)
    }
}

impl std::io::Seek for TarSource {
    fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
        let std::io::SeekFrom::Current(n) = to else {
            return Err(std::io::ErrorKind::Unsupported.into());
        };
        let b = &mut self.data.0;
        let n = u64::try_from(n)
            .ok()
            .filter(|n| *n <= b.len)
            .ok_or(std::io::ErrorKind::UnexpectedEof)?;
        b.offset += n;
        b.len -= n;
        Ok(b.offset - self.start)
    }
}

impl Package {
    pub fn open(path: &Path) -> Result<Self> {
        Self::read(&path.to_path_buf().into())
    }

    pub fn read(input: &Input) -> Result<Self> {
        let path = input.path.as_path();
        let shown = path.display();
        let data = input.open()?;
        let (len, sum) = split_md5(&data)?;
        let data = data.part(0, len);
        let checksum = match sum {
            Some(want) => {
                let got = md5_of(&data)?;
                ensure!(
                    got == want,
                    "{shown} is damaged: its checksum doesn't match. Download it again."
                );
                Checksum::Verified
            }
            None if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("md5")) =>
            {
                bail!(
                    "{shown} should end with a checksum but doesn't. The download is probably incomplete."
                )
            }
            None => Checksum::Missing,
        };

        let mut archive = tar::Archive::new(TarSource {
            data: BlobReader(data.clone()),
            start: data.offset,
        });
        let (mut images, mut skipped) = (Vec::new(), Vec::new());
        for entry in archive.entries_with_seek()? {
            let entry = entry.with_context(|| format!("{shown} is not a valid tar archive"))?;
            let name = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
            let kind = entry.header().entry_type();
            let lower = name.to_ascii_lowercase();
            if kind.is_dir() {
                continue;
            } else if !kind.is_file() {
                bail!("{shown} contains {name}, which isn't a regular file");
            } else if lower.starts_with("meta-data/") {
                skipped.push((name, "update metadata, not an image"));
            } else if lower.ends_with(".pit") {
                skipped.push((name, "partition table, never written"));
            } else if name.contains('/') {
                bail!("{shown} contains {name}, which is inside a folder");
            } else {
                images.push(Image::probe(
                    &name,
                    path,
                    data.part(entry.raw_file_position(), entry.size()),
                )?);
            }
        }
        ensure!(!images.is_empty(), "{shown} contains no images");
        Ok(Self {
            checksum,
            images,
            skipped,
        })
    }
}

/// "AP_T220XXU8EXH2_....tar.md5" -> "T220". Used to catch mixed-up packages.
pub fn model_in_name(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?.to_ascii_uppercase();
    let rest = ["HOME_CSC_", "BL_", "AP_", "CP_", "CSC_"]
        .iter()
        .find_map(|p| name.strip_prefix(p))?;
    // CSC packages put a region code first: CSC_OXM_T220OXM...
    rest.split('_').find_map(|part| {
        let digits = part
            .get(1..)?
            .chars()
            .take_while(char::is_ascii_digit)
            .count();
        (part.starts_with(|c: char| c.is_ascii_alphabetic()) && digits >= 3)
            .then(|| part[..1 + digits].to_string())
    })
}

/// Downloads people try to flash without unpacking, and folders.
pub fn not_firmware(path: &Path) -> Option<String> {
    if path.is_dir() {
        return Some("this is a folder. Add the files inside it instead".into());
    }
    let mut head = [0; 6];
    File::open(path).ok()?.read_exact(&mut head).ok()?;
    let kind = match head {
        [b'P', b'K', 3, 4, ..] => {
            return Some("this is a zip file. Open it with --zip instead".into());
        }
        [b'7', b'z', 0xbc, 0xaf, ..] => "7z",
        [b'R', b'a', b'r', b'!', ..] => "rar",
        _ => return None,
    };
    Some(format!(
        "this is a {kind} file. Unpack it first, then add the BL, AP, CP and CSC files from inside"
    ))
}
