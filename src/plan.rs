//! Decide what goes where, and refuse anything risky that wasn't asked for.

use std::collections::BTreeSet;
use std::io::Read;
use std::path::PathBuf;

use anyhow::{Result, anyhow, bail, ensure};
use md5::{Digest, Md5};

use crate::backup::{self, Saved};
use crate::device::{Build, DeviceInfo, same_model};
use crate::firmware::{Checksum, Image, Input, Package, model_in_name};
use crate::pit::{Entry, Pit};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Slot {
    Bl,
    Ap,
    Cp,
    Csc,
    UserData,
    /// `--partition NAME=FILE`
    Direct,
}

/// "HOME_CSC_..." belongs in the CSC slot, and so on.
pub fn slot_for(name: &str) -> Option<Slot> {
    let name = name.to_ascii_uppercase();
    [
        ("BL_", Slot::Bl),
        ("AP_", Slot::Ap),
        ("CP_", Slot::Cp),
        ("CSC_", Slot::Csc),
        ("HOME_CSC_", Slot::Csc),
        ("USERDATA_", Slot::UserData),
    ]
    .into_iter()
    .find_map(|(p, s)| name.starts_with(p).then_some(s))
}

#[derive(Debug)]
pub struct Item {
    pub slot: Slot,
    pub image: Image,
    pub target: Entry,
}

#[derive(Debug, Default)]
pub struct Request {
    pub packages: Vec<(Slot, Input)>,
    pub direct: Vec<(String, PathBuf)>,
    /// Checksums that files in `direct` must have, by partition.
    pub checksums: Vec<(String, String)>,
    /// Flash only these partitions out of the packages.
    pub only: Vec<String>,
    /// Take exactly this one image, by file name.
    pub pick: Option<String>,
    /// Leave these images out.
    pub skip: Vec<(Slot, String)>,
    pub model: Option<String>,
    /// The build installed now, to warn about going back to an older one.
    pub current_build: Option<String>,
    /// Ask the device for its model and build before connecting.
    pub ask_device: bool,
    pub allow_bootloader: bool,
    pub allow_wipe: bool,
    /// Partitions such as efs, which no firmware package can restore.
    pub allow_device_data: bool,
}

/// Everything read from disk and checked, before a device is involved.
#[derive(Debug)]
pub struct Loaded {
    images: Vec<(Slot, Option<String>, Image)>,
    pub notes: Vec<String>,
}

/// How a downgrade note begins, so it can be shown as a warning.
pub const DOWNGRADE: &str = "this is a downgrade";

impl Request {
    /// Write these copies from a backup, once their checksums are confirmed.
    pub fn restore<'a>(&mut self, saved: impl IntoIterator<Item = &'a Saved>) {
        for s in saved {
            self.direct.push((s.partition.clone(), s.path.clone()));
            self.checksums.push((s.partition.clone(), s.md5.clone()));
        }
    }

    pub fn load(&self) -> Result<Loaded> {
        ensure!(
            !self.packages.is_empty() || !self.direct.is_empty(),
            "nothing to flash: give a package or --partition"
        );
        ensure!(
            self.only.is_empty() || !self.packages.is_empty(),
            "--only needs a firmware package to pick from"
        );
        let mut notes = Vec::new();

        let models: BTreeSet<String> = self
            .packages
            .iter()
            .filter_map(|(_, p)| model_in_name(&p.path))
            .collect();
        ensure!(
            models.len() <= 1,
            "the packages are for different models: {}",
            models.into_iter().collect::<Vec<_>>().join(", ")
        );
        if let Some(want) = &self.model {
            let want = want.to_ascii_uppercase();
            let want = want.trim_start_matches("SM-");
            match models.first() {
                Some(have) => ensure!(
                    want.starts_with(have.as_str()),
                    "the firmware is for {have}, not {want}"
                ),
                None => notes.push(format!(
                    "can't tell from the file names whether this is for {want}"
                )),
            }
        }

        if let Some(text) = &self.current_build {
            let now = Build::parse(text).ok_or_else(|| {
                anyhow!(
                    "{text} isn't a build number. Copy it exactly as Android's settings show it"
                )
            })?;
            ensure!(
                models
                    .first()
                    .is_none_or(|m| now.model.starts_with(m.as_str())),
                "the installed build {text} is for {}, but the firmware is for {}",
                now.model,
                models.first().map_or("", String::as_str)
            );
            notes.extend(self.downgrade(&now));
        }

        let mut packages = self.packages.clone();
        packages.sort_by_key(|(slot, _)| *slot);
        let mut images = Vec::new();
        for (slot, input) in &packages {
            let name = input.name();
            let wipes = *slot == Slot::Csc && !name.to_ascii_uppercase().starts_with("HOME_CSC");
            ensure!(
                !wipes || self.allow_wipe || !self.only.is_empty() || self.pick.is_some(),
                "{} is a plain CSC package, which normally erases all data. Use HOME_CSC to keep it, or add --allow-wipe.",
                name
            );
            let package = Package::read(input)?;
            if package.checksum == Checksum::Missing {
                notes.push(format!(
                    "{name} has no checksum, so damage can't be ruled out"
                ));
            }
            notes.extend(
                package
                    .skipped
                    .into_iter()
                    .map(|(n, why)| format!("skipping {n}: {why}")),
            );
            images.extend(
                package
                    .images
                    .into_iter()
                    .filter(|i| self.pick.as_ref().is_none_or(|p| *p == i.name))
                    .filter(|i| !self.skip.iter().any(|(s, n)| s == slot && *n == i.name))
                    .map(|i| (*slot, None, i)),
            );
        }
        for (partition, path) in &self.direct {
            if let Some((_, md5)) = self.checksums.iter().find(|(p, _)| p == partition) {
                backup::check(path, md5)?;
            }
            images.push((
                Slot::Direct,
                Some(partition.clone()),
                Image::from_file(path)?,
            ));
        }
        Ok(Loaded { images, notes })
    }

    fn downgrade(&self, now: &Build) -> Option<String> {
        self.packages
            .iter()
            .filter(|(slot, _)| matches!(slot, Slot::Bl | Slot::Ap | Slot::Cp))
            .filter_map(|(_, p)| Some((p.name(), Build::in_name(&p.path)?)))
            .find(|(_, b)| b.is_older_than(now))
            .map(|(name, b)| {
                format!(
                    "{DOWNGRADE}: {name} is for bootloader version {}, but the device has version {}. Samsung devices normally refuse that",
                    b.version, now.version
                )
            })
    }

    /// Compares the files with what the device says it is. Returns notes.
    pub fn check_device(&self, info: &DeviceInfo) -> Result<Vec<String>> {
        let mut notes = Vec::new();
        let model = info.model.as_deref().ok_or_else(|| {
            anyhow!("the device answered but didn't say which model it is. Try without asking it")
        })?;
        if let Some(want) = &self.model {
            ensure!(
                same_model(want, model),
                "the device is a {model}, not a {want}"
            );
        }
        let mut compared = false;
        for (slot, p) in &self.packages {
            // CSC names don't always carry the full model.
            let full = Build::in_name(&p.path)
                .filter(|_| matches!(slot, Slot::Bl | Slot::Ap))
                .map(|b| b.model);
            let Some(have) = full.clone().or_else(|| model_in_name(&p.path)) else {
                continue;
            };
            let bare = model.to_ascii_uppercase();
            let bare = bare.trim_start_matches("SM-");
            let fits = match &full {
                Some(m) => same_model(m, model),
                None => bare.starts_with(have.as_str()),
            };
            ensure!(
                fits,
                "{} is for {have}, but the device is a {model}",
                p.name()
            );
            compared = true;
        }
        if !compared {
            notes.push(format!(
                "the device is a {model}. The file names don't say which model they are for"
            ));
        }
        if let Some(now) = info.build.as_deref().and_then(Build::parse) {
            notes.extend(self.downgrade(&now));
        }
        Ok(notes)
    }

    pub fn plan(&self, loaded: Loaded, pit: &Pit) -> Result<Vec<Item>> {
        for name in &self.only {
            ensure!(
                pit.by_partition(name)?.is_some(),
                "this device has no partition called {name}"
            );
        }
        let mut items: Vec<Item> = Vec::new();
        let mut unknown = Vec::new();
        for (slot, partition, image) in loaded.images {
            let target = match &partition {
                Some(p) => pit.by_partition(p)?,
                None => pit.by_filename(&image.name)?,
            };
            let Some(target) = target.cloned() else {
                if !self.only.is_empty() && partition.is_none() {
                    continue;
                }
                unknown.push(partition.unwrap_or(image.name));
                continue;
            };
            let name = &target.partition;
            if partition.is_none()
                && !self.only.is_empty()
                && !self.only.iter().any(|o| o.eq_ignore_ascii_case(name))
            {
                continue;
            }
            if (slot == Slot::Bl || is_bootloader(name)) && !self.allow_bootloader {
                bail!(
                    "{name} is part of the bootloader. A bad write there can't be repaired over USB. Add --allow-bootloader if you mean it."
                );
            }
            if (slot == Slot::UserData || is_user_data(name)) && !self.allow_wipe {
                bail!("writing {name} erases your data. Add --allow-wipe if you mean it.");
            }
            if is_device_data(name) && !self.allow_device_data {
                bail!(
                    "{name} holds data unique to this device, such as its IMEI or calibration. Without your own backup it can't be restored. Add --allow-device-data if you mean it."
                );
            }
            if let Some(room) = target.capacity() {
                ensure!(
                    image.written <= room,
                    "{} needs {} bytes but {name} holds only {room}",
                    image.name,
                    image.written
                );
            }
            if let Some(old) = items.iter().position(|i| {
                i.target.id == target.id && i.target.binary_type == target.binary_type
            }) {
                // BL and AP often both carry vbmeta.img; as in Odin, the later package wins.
                if items[old].slot == slot {
                    bail!(
                        "both {} and {} would be written to {name}",
                        items[old].image.name,
                        image.name
                    );
                }
                items.remove(old);
            }
            items.push(Item {
                slot,
                image,
                target,
            });
        }
        // Skipping these quietly could leave the device with mismatched parts.
        ensure!(
            unknown.is_empty(),
            "no partition on this device matches {}. Is the firmware for this model?",
            unknown.join(", ")
        );
        for name in &self.only {
            ensure!(
                items
                    .iter()
                    .any(|i| i.target.partition.eq_ignore_ascii_case(name)),
                "the packages contain nothing for {name}"
            );
        }
        ensure!(!items.is_empty(), "nothing to flash");
        Ok(items)
    }
}

pub fn is_bootloader(partition: &str) -> bool {
    const NAMES: [&str; 22] = [
        "bootloader",
        "preloader",
        "sboot",
        "aboot",
        "abl",
        "xbl",
        "lk",
        "tee",
        "tzsw",
        "tz",
        "sbl",
        "pit",
        "gpt",
        "pgpt",
        "sgpt",
        // MediaTek start-up firmware, as named on a real SM-T220.
        "spmfw",
        "scp",
        "sspm_",
        "gz",
        "tzar",
        "grd_fw",
        "efuse",
    ];
    let p = partition.to_ascii_lowercase();
    // Also catches numbered and A/B copies: lk2, tee1, xbl_a.
    let stem = p.trim_end_matches(|c: char| c.is_ascii_digit());
    let stem = stem
        .strip_suffix("_a")
        .or(stem.strip_suffix("_b"))
        .unwrap_or(stem);
    NAMES.contains(&stem)
}

pub fn is_user_data(partition: &str) -> bool {
    partition.eq_ignore_ascii_case("userdata")
}

/// Written at the factory for this one device: IMEI, calibration, serial numbers.
pub fn is_device_data(partition: &str) -> bool {
    [
        "efs",
        "sec_efs",
        "nvram",
        "nvdata",
        "persist",
        "protect1",
        "protect2",
        "protect_f",
        "protect_s",
        "proinfo",
        "nvcfg",
        "seccfg",
        "persistent",
        "keydata",
        "keyrefuge",
        // Holds the keys that Android's own encryption needs.
        "metadata",
        "frp",
    ]
    .iter()
    .any(|n| partition.eq_ignore_ascii_case(n))
}

/// Identifies exactly this plan: same targets, same image contents, same order.
/// Guards against mistakes, not against tampering.
pub fn plan_id(items: &[Item]) -> Result<String> {
    let mut hash = Md5::new();
    let mut buf = vec![0u8; 1 << 20];
    for i in items {
        hash.update(format!("{:?}|{}|", i.target, i.image.size));
        let mut data = i.image.reader()?;
        loop {
            let n = data.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
        }
    }
    Ok(hash
        .finalize()
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect())
}
