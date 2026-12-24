//! Copies partitions from a device running Android to this computer.
//!
//! Download Mode can only write, so this needs Android, adb and root. It only
//! reads from the device. Each copy is kept once its checksum matches.

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use md5::{Digest, Md5};

use crate::plan::{is_bootloader, is_device_data};

/// How to run commands on the device.
pub trait Shell {
    fn text(&self, command: &str) -> Result<String>;
    /// The command's raw output, as it arrives.
    fn stream(&self, command: &str) -> Result<Box<dyn Read>>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    pub partition: String,
    /// Bytes over the whole backup.
    pub done: u64,
    pub total: u64,
}

#[derive(Debug)]
pub struct Backup {
    pub folder: PathBuf,
    pub saved: Vec<(String, u64)>,
    /// Partitions that couldn't be copied reliably, with the reason.
    pub failed: Vec<(String, String)>,
}

/// Large, and part of every firmware package.
const IN_FIRMWARE: [&str; 5] = ["super", "system", "prism", "omr", "optics"];
/// Encrypted with keys that never leave the device, or only temporary.
const USELESS: [&str; 2] = ["userdata", "cache"];

/// Partitions that belong together when choosing what to save or restore.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Start,
    System,
    Other,
    Device,
    Bootloader,
}

impl Group {
    pub const ALL: [Self; 5] = [
        Self::Start,
        Self::System,
        Self::Other,
        Self::Device,
        Self::Bootloader,
    ];

    pub fn of(partition: &str) -> Self {
        const START: [&str; 8] = [
            "boot",
            "init_boot",
            "vendor_boot",
            "recovery",
            "dtbo",
            "vbmeta",
            "vbmeta_system",
            "vbmeta_vendor",
        ];
        if is_bootloader(partition) {
            Self::Bootloader
        } else if is_device_data(partition) {
            Self::Device
        } else if is_one_of(partition, &IN_FIRMWARE) {
            Self::System
        } else if is_one_of(partition, &START) {
            Self::Start
        } else {
            Self::Other
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Start => "Boot and recovery",
            Self::System => "Android system",
            Self::Other => "Modem and other",
            Self::Device => "Device data",
            Self::Bootloader => "Bootloader",
        }
    }

    /// Restored unless the person chooses otherwise: enough to get a device
    /// going again, without touching what can't be repaired.
    pub fn usual(self) -> bool {
        matches!(self, Self::Start | Self::System)
    }
}

fn is_one_of(partition: &str, list: &[&str]) -> bool {
    let bare = partition
        .strip_suffix("_a")
        .or(partition.strip_suffix("_b"))
        .unwrap_or(partition);
    list.contains(&bare)
}

/// One verified copy in a backup folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub partition: String,
    pub path: PathBuf,
    pub bytes: u64,
    pub md5: String,
}

impl Saved {
    /// The eMMC start-up areas aren't partitions, so Download Mode has no name
    /// for them.
    pub fn restorable(&self) -> bool {
        !self.partition.starts_with("preloader")
    }
}

/// Lists what a backup folder holds. The checksums are compared when flashing.
pub fn open(folder: &Path) -> Result<Vec<Saved>> {
    let sums = std::fs::read_to_string(folder.join("checksums.md5"))
        .context("this isn't an OdinRS backup. Choose the folder that has checksums.md5 inside")?;
    let mut saved = Vec::new();
    for line in sums.lines().filter(|l| !l.trim().is_empty()) {
        let (md5, partition) = line
            .split_once("  ")
            .and_then(|(sum, file)| Some((sum, file.strip_suffix(".img")?)))
            .filter(|(sum, name)| {
                sum.len() == 32 && sum.bytes().all(|b| b.is_ascii_hexdigit()) && safe_name(name)
            })
            .context("the backup's checksums.md5 is damaged")?;
        let path = folder.join(format!("{partition}.img"));
        let bytes = std::fs::metadata(&path)
            .with_context(|| format!("the backup is incomplete: {partition}.img is missing"))?
            .len();
        saved.push(Saved {
            partition: partition.into(),
            path,
            bytes,
            md5: md5.to_ascii_lowercase(),
        });
    }
    ensure!(!saved.is_empty(), "this backup is empty");
    Ok(saved)
}

pub fn check(path: &Path, md5: &str) -> Result<()> {
    let mut file = File::open(path).with_context(|| format!("can't open {}", path.display()))?;
    let mut hash = Md5::new();
    let mut buf = vec![0; 1 << 20];
    loop {
        let n = file.read(&mut buf).context("can't read the backup")?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    ensure!(
        hex(hash) == md5,
        "{} has changed since the backup was made, so it wasn't used",
        path.file_name().unwrap_or_default().to_string_lossy()
    );
    Ok(())
}

fn safe_name(name: &str) -> bool {
    let safe = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    !name.is_empty() && name.chars().all(safe)
}

/// The root prefixes of Magisk, of AOSP test builds, and of adb run as root.
fn as_root(shell: &dyn Shell) -> Result<impl Fn(&str) -> String + use<>> {
    for (before, after) in [("", ""), ("su -c '", "'"), ("su 0 sh -c '", "'")] {
        let wrap = move |c: &str| format!("{before}{c}{after}");
        if shell
            .text(&wrap("id"))
            .is_ok_and(|id| id.contains("uid=0("))
        {
            return Ok(wrap);
        }
    }
    bail!(
        "a backup needs root, and the device didn't allow it. With Magisk, allow Shell under Superuser, then try again"
    )
}

const FOLDERS: &str = "/dev/block/by-name /dev/block/bootdevice/by-name /dev/block/platform/*/by-name /dev/block/platform/*/*/by-name";

/// Name and size of every partition, from lines of "name size".
fn parse_list(text: &str) -> Vec<(String, u64)> {
    text.lines()
        .filter_map(|l| {
            let (name, size) = l.trim().split_once(' ')?;
            let whole_disk =
                name.starts_with("mmcblk") || (name.len() == 3 && name.starts_with("sd"));
            let size: u64 = size.trim().parse().ok()?;
            (safe_name(name) && !whole_disk && size > 0).then(|| (name.to_string(), size))
        })
        .collect()
}

fn hex(hash: Md5) -> String {
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Every partition worth saving, with its size.
pub fn list(shell: &dyn Shell) -> Result<Vec<(String, u64)>> {
    let (_, mut every) = find(shell, &as_root(shell)?)?;
    every.retain(|(n, _)| !is_one_of(n, &USELESS));
    Ok(every)
}

type Found = (String, Vec<(String, u64)>);

/// The folder with the partitions, and what is in it.
fn find(shell: &dyn Shell, root: &impl Fn(&str) -> String) -> Result<Found> {
    let dir = shell.text(&root(&format!("ls -d {FOLDERS} 2>/dev/null | head -n 1")))?;
    let dir = dir.trim().to_string();
    ensure!(
        dir.starts_with("/dev/block/") && !dir.contains(char::is_whitespace),
        "the device doesn't list its partitions by name"
    );
    let list = shell.text(&root(&format!(
        "for p in {dir}/*; do echo ${{p##*/}} $(blockdev --getsize64 $p); done"
    )))?;
    Ok((dir, parse_list(&list)))
}

/// `only` picks partitions by name. Otherwise everything is copied that a
/// firmware package can't bring back; `all` adds the large ones that it can.
/// `progress` returns false to stop.
pub fn run(
    shell: &dyn Shell,
    folder: &Path,
    only: &[String],
    all: bool,
    progress: &mut dyn FnMut(&Progress) -> bool,
) -> Result<Backup> {
    let root = as_root(shell)?;
    let (dir, every) = find(shell, &root)?;
    for name in only {
        ensure!(
            every.iter().any(|(n, _)| n == name),
            "this device has no partition called {name}"
        );
    }
    let chosen: Vec<_> = every
        .into_iter()
        .filter(|(n, _)| {
            if only.is_empty() {
                !is_one_of(n, &USELESS) && (all || !is_one_of(n, &IN_FIRMWARE))
            } else {
                only.contains(n)
            }
        })
        .collect();
    ensure!(!chosen.is_empty(), "there is nothing to back up");

    make_private(folder)?;
    let total = chosen.iter().map(|(_, s)| s).sum();
    let mut backup = Backup {
        folder: folder.to_path_buf(),
        saved: Vec::new(),
        failed: Vec::new(),
    };
    let mut sums = String::new();
    let mut before = 0;
    for (name, size) in chosen {
        let mut why = String::new();
        // Android may write to a partition while it is read, so try again.
        for _ in 0..3 {
            let part = folder.join(format!("{name}.part"));
            let got = copy(shell, &root, &dir, &name, size, &part, &mut |n| {
                progress(&Progress {
                    partition: name.clone(),
                    done: before + n,
                    total,
                })
            });
            match got {
                Ok(Some(sum)) => {
                    std::fs::rename(&part, folder.join(format!("{name}.img")))?;
                    sums.push_str(&format!("{sum}  {name}.img\n"));
                    // After each one, so what is finished can be restored even if
                    // the computer stops here.
                    std::fs::write(folder.join("checksums.md5"), &sums)
                        .context("can't save the checksums")?;
                    backup.saved.push((name.clone(), size));
                    why.clear();
                    break;
                }
                Ok(None) => why = "it kept changing while it was read".into(),
                Err(e) => {
                    let _ = std::fs::remove_file(&part);
                    // Without room or without the person's consent, stop altogether.
                    if e.is::<Stop>() || e.root_cause().is::<std::io::Error>() {
                        return Err(e);
                    }
                    why = format!("{e:#}");
                }
            }
            let _ = std::fs::remove_file(&part);
        }
        if !why.is_empty() {
            backup.failed.push((name, why));
        }
        before += size;
    }
    ensure!(
        !backup.saved.is_empty(),
        "no partition could be copied: {}",
        backup.failed[0].1
    );
    Ok(backup)
}

#[derive(Debug)]
struct Stop;

impl std::fmt::Display for Stop {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("stopped. The partitions copied so far were kept")
    }
}
impl std::error::Error for Stop {}

/// The checksum, or None when the copy differs from the device.
fn copy(
    shell: &dyn Shell,
    root: &impl Fn(&str) -> String,
    dir: &str,
    name: &str,
    size: u64,
    to: &Path,
    progress: &mut dyn FnMut(u64) -> bool,
) -> Result<Option<String>> {
    let mut out = File::create(to).with_context(|| format!("can't create {}", to.display()))?;
    let mut data = shell.stream(&root(&format!("cat {dir}/{name}")))?;
    let mut hash = Md5::new();
    let mut buf = vec![0; 1 << 20];
    let mut done = 0;
    loop {
        if !progress(done.min(size)) {
            return Err(Stop.into());
        }
        let n = data
            .read(&mut buf)
            .map_err(|e| anyhow::anyhow!("reading it stopped: {e}"))?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        out.write_all(&buf[..n])
            .context("can't write the backup. Is there enough free space?")?;
        done += n as u64;
    }
    drop(data);
    ensure!(
        done == size,
        "only {done} of {size} bytes arrived. The device may have been unplugged"
    );
    out.sync_all().context("can't write the backup")?;
    let there = shell.text(&root(&format!("md5sum {dir}/{name}")))?;
    let here = hex(hash);
    Ok((there.split_whitespace().next() == Some(here.as_str())).then_some(here))
}

/// It holds the IMEI, so on Unix only this user may open it.
fn make_private(folder: &Path) -> Result<()> {
    #[cfg(not(unix))]
    let builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        let mut b = std::fs::DirBuilder::new();
        std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
        b
    };
    if let Some(parent) = folder.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("can't create {}", parent.display()))?;
    }
    builder
        .create(folder)
        .with_context(|| format!("can't create a new folder at {}", folder.display()))
}
