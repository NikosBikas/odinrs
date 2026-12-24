//! Firmware downloads are zip files with the BL, AP, CP and CSC packages inside.
//!
//! Packages stored without compression are read in place. Compressed ones are
//! unpacked next to the zip into files without a name: the system frees them
//! when OdinRS exits, even after a crash.

use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use zip::{CompressionMethod, ZipArchive};

use crate::firmware::{Blob, Input};
use crate::plan::{Slot, slot_for};

#[derive(Debug)]
pub struct Unpacked {
    pub packages: Vec<(Slot, Input)>,
    pub notes: Vec<String>,
}

pub fn is_zip(path: &Path) -> bool {
    let mut head = [0; 4];
    File::open(path).is_ok_and(|mut f| f.read_exact(&mut head).is_ok()) && head == *b"PK\x03\x04"
}

/// `skip` lists slots filled from elsewhere. `progress` gets the package being
/// unpacked and the bytes done and in total; it returns false to cancel.
pub fn unpack(
    path: &Path,
    skip: &[Slot],
    progress: &mut dyn FnMut(&str, u64, u64) -> bool,
) -> Result<Unpacked> {
    let shown = path.display();
    let open = || File::open(path).with_context(|| format!("can't open {shown}"));
    let mut zip = ZipArchive::new(BufReader::new(open()?)).with_context(|| {
        format!("{shown} is damaged or incomplete. Download it again, or unpack it yourself")
    })?;

    let mut found: Vec<(Slot, String, usize, u64)> = Vec::new();
    for i in 0..zip.len() {
        let entry = zip.by_index_raw(i)?;
        let full = entry.name()?;
        let name = full.rsplit(['/', '\\']).next().unwrap_or("");
        let lower = name.to_ascii_lowercase();
        if let Some(slot) = slot_for(name)
            && (lower.ends_with(".tar") || lower.ends_with(".tar.md5"))
        {
            found.push((slot, name.to_string(), i, entry.size()));
        }
    }
    ensure!(
        !found.is_empty(),
        "{shown} has no firmware in it: no files starting with BL, AP, CP or CSC"
    );

    let mut notes = Vec::new();
    let is_home = |n: &str| n.to_ascii_uppercase().starts_with("HOME_CSC");
    if found.iter().any(|(_, n, ..)| is_home(n))
        && found
            .iter()
            .any(|(s, n, ..)| *s == Slot::Csc && !is_home(n))
    {
        // Never let a zip decide that data is erased.
        found.retain(|(s, n, ..)| *s != Slot::Csc || is_home(n));
        if !skip.contains(&Slot::Csc) {
            notes.push(
                "the zip has two CSC files. HOME_CSC was chosen because it keeps your data".into(),
            );
        }
    }
    found.retain(|(s, ..)| !skip.contains(s));
    found.sort_by_key(|(s, ..)| *s);
    for pair in found.windows(2) {
        ensure!(
            pair[0].0 != pair[1].0,
            "{shown} has more than one file for the same slot: {} and {}",
            pair[0].1,
            pair[1].1
        );
    }

    let whole = Blob::new(open()?)?;
    let total = found.iter().map(|f| f.3).sum();
    let mut done = 0;
    let mut packages = Vec::new();
    for (slot, name, index, size) in found {
        let mut entry = zip
            .by_index(index)
            .with_context(|| format!("can't read {name} from {shown}"))?;
        let unpacked = match entry.data_start() {
            Some(start) if entry.compression() == CompressionMethod::Stored => {
                done += size;
                whole.part(start, size)
            }
            _ => {
                let dir = path
                    .parent()
                    .filter(|p| !p.as_os_str().is_empty())
                    .unwrap_or(Path::new("."));
                let room = || {
                    format!(
                        "can't unpack {name} next to the zip. It needs {:.1} GB of free space there",
                        total as f64 / 1e9
                    )
                };
                let mut out = tempfile::tempfile_in(dir).with_context(room)?;
                let mut buf = vec![0; 1 << 20];
                loop {
                    if !progress(&name, done, total) {
                        bail!("cancelled");
                    }
                    // The zip's own checksum is verified at the end of the file.
                    let n = entry.read(&mut buf).with_context(|| {
                        format!("{name} is damaged inside the zip. Download it again")
                    })?;
                    if n == 0 {
                        break;
                    }
                    out.write_all(&buf[..n]).with_context(room)?;
                    done += n as u64;
                }
                Blob::new(out)?
            }
        };
        packages.push((
            slot,
            Input {
                path: path.join(&name),
                unpacked: Some(unpacked),
            },
        ));
    }
    Ok(Unpacked { packages, notes })
}
