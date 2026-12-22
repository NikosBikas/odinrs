//! Samsung firmware packages: `.tar` / `.tar.md5` archives of (often LZ4) images.
//! Images are streamed straight out of the archive; nothing is unpacked to disk.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use lz4_flex::frame::FrameDecoder;
use md5::{Digest, Md5};

const LZ4_MAGIC: [u8; 4] = [0x04, 0x22, 0x4d, 0x18];
const SPARSE_MAGIC: [u8; 4] = [0x3a, 0xff, 0x26, 0xed];

/// One image, ready to be streamed.
#[derive(Debug, Clone)]
pub struct Image {
    /// File name with any `.lz4` suffix removed.
    pub name: String,
    pub source: PathBuf,
    offset: u64,
    stored: u64,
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

fn open_range(path: &Path, offset: u64, len: u64) -> Result<impl Read + Send + use<>> {
    let mut f = File::open(path).with_context(|| format!("can't open {}", path.display()))?;
    f.seek(SeekFrom::Start(offset))?;
    Ok(BufReader::with_capacity(1 << 20, f.take(len)))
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
    fn probe(name: &str, source: &Path, offset: u64, stored: u64) -> Result<Self> {
        let mut head = [0u8; 15];
        let n = read_up_to(&mut open_range(source, offset, stored)?, &mut head)?;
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
            offset,
            stored,
            lz4,
            size: stored,
            written: stored,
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
        Self::probe(&name, path, 0, meta.len())
    }

    /// The image content, decompressed.
    pub fn reader(&self) -> Result<Box<dyn Read + Send>> {
        let raw = open_range(&self.source, self.offset, self.stored)?;
        Ok(if self.lz4 {
            Box::new(FrameDecoder::new(raw))
        } else {
            Box::new(raw)
        })
    }
}

/// `.tar.md5` files end with the output of `md5sum`: "<32 hex>  <name>\n".
fn split_md5(f: &mut File) -> Result<(u64, Option<String>)> {
    let len = f.seek(SeekFrom::End(0))?;
    let tail_len = len.min(1024);
    f.seek(SeekFrom::Start(len - tail_len))?;
    let mut tail = vec![0u8; tail_len as usize];
    f.read_exact(&mut tail)?;
    // The archive before it is padded with zero bytes.
    let start = tail.iter().rposition(|&b| b == 0).map_or(0, |i| i + 1);
    let line = &tail[start..];
    if line.len() > 34 && line[..32].iter().all(u8::is_ascii_hexdigit) && line[32] == b' ' {
        let sum = String::from_utf8_lossy(&line[..32]).to_ascii_lowercase();
        return Ok((len - line.len() as u64, Some(sum)));
    }
    Ok((len, None))
}

fn md5_of(path: &Path, len: u64) -> Result<String> {
    let mut r = open_range(path, 0, len)?;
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

impl Package {
    pub fn open(path: &Path) -> Result<Self> {
        let shown = path.display();
        let mut f = File::open(path).with_context(|| format!("can't open {shown}"))?;
        let (len, sum) = split_md5(&mut f)?;
        let checksum = match sum {
            Some(want) => {
                let got = md5_of(path, len)?;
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

        f.seek(SeekFrom::Start(0))?;
        let mut archive = tar::Archive::new(f.take(len));
        let (mut images, mut skipped) = (Vec::new(), Vec::new());
        for entry in archive.entries()? {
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
                    entry.raw_file_position(),
                    entry.size(),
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
        [b'P', b'K', 3, 4, ..] => "zip",
        [b'7', b'z', 0xbc, 0xaf, ..] => "7z",
        [b'R', b'a', b'r', b'!', ..] => "rar",
        _ => return None,
    };
    Some(format!(
        "this is a {kind} file. Unpack it first, then add the BL, AP, CP and CSC files from inside"
    ))
}
