mod common;

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use common::{Part, T220, pit, zip};
use lz4_flex::frame::FrameEncoder;
use md5::{Digest, Md5};
use odinrs::firmware::{Checksum, Package, model_in_name};
use odinrs::pit::Pit;
use odinrs::plan::{Request, Slot};

fn lz4(data: &[u8]) -> Vec<u8> {
    let mut e = FrameEncoder::new(Vec::new());
    e.write_all(data).unwrap();
    e.finish().unwrap()
}

fn package(dir: &Path, name: &str, files: &[(&str, Vec<u8>)]) -> PathBuf {
    let mut tar = tar::Builder::new(Vec::new());
    for (n, data) in files {
        let mut h = tar::Header::new_ustar();
        h.set_size(data.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        tar.append_data(&mut h, n, &data[..]).unwrap();
    }
    let mut bytes = tar.into_inner().unwrap();
    if name.ends_with(".md5") {
        let sum: String = Md5::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        bytes.extend(format!("{sum}  {}\n", name.trim_end_matches(".md5")).bytes());
    }
    let path = dir.join(name);
    fs::write(&path, bytes).unwrap();
    path
}

fn table() -> Pit {
    Pit::parse(&pit(&[
        Part(1, "boot", "boot.img", 16),
        Part(2, "super", "super.img.lz4", 0),
        Part(3, "vbmeta", "vbmeta.img", 16),
        Part(4, "userdata", "userdata.img", 0),
        Part(5, "bootloader", "preloader.img", 16),
        Part(6, "cache", "cache.img", 0),
    ]))
    .unwrap()
}

fn plan(r: &Request) -> anyhow::Result<Vec<(String, Vec<u8>)>> {
    r.plan(r.load()?, &table())?
        .into_iter()
        .map(|i| {
            let mut d = Vec::new();
            i.image.reader()?.read_to_end(&mut d)?;
            assert_eq!(d.len() as u64, i.image.size);
            Ok((i.target.partition, d))
        })
        .collect()
}

fn refused(r: &Request, why: &str) {
    let e = format!("{:#}", plan(r).unwrap_err());
    assert!(e.contains(why), "expected {why:?} in {e:?}");
}

#[test]
fn reads_images_straight_from_the_archive() {
    let d = tempfile::tempdir().unwrap();
    let ap = package(
        d.path(),
        "AP_T220XXU8EXH2_x.tar.md5",
        &[
            ("boot.img.lz4", lz4(&[1; 5000])),
            ("super.img.lz4", lz4(&[2; 300_000])),
            ("vbmeta.img", vec![3; 700]),
            ("meta-data/fota.zip", vec![9; 10]),
        ],
    );
    let p = Package::open(&ap).unwrap();
    assert_eq!(
        (p.checksum, p.images.len(), p.skipped.len()),
        (Checksum::Verified, 3, 1)
    );
    let got = plan(&Request {
        packages: vec![(Slot::Ap, ap.into())],
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        got,
        [
            ("boot".into(), vec![1; 5000]),
            ("super".into(), vec![2; 300_000]),
            ("vbmeta".into(), vec![3; 700])
        ]
    );
}

#[test]
fn damage_is_caught_before_flashing() {
    let d = tempfile::tempdir().unwrap();
    let ap = package(d.path(), "AP_x.tar.md5", &[("boot.img", vec![1; 5000])]);
    let mut bytes = fs::read(&ap).unwrap();
    bytes[2000] ^= 1;
    fs::write(&ap, &bytes).unwrap();
    assert!(
        Package::open(&ap)
            .unwrap_err()
            .to_string()
            .contains("damaged")
    );
    // Cut short: the checksum line is gone.
    fs::write(&ap, &bytes[..4096]).unwrap();
    assert!(
        Package::open(&ap)
            .unwrap_err()
            .to_string()
            .contains("incomplete")
    );
    // No checksum to compare, but the LZ4 data itself is broken.
    let mut bad = lz4(&(0..60_000u32)
        .flat_map(|i| i.to_le_bytes())
        .collect::<Vec<_>>());
    bad.truncate(bad.len() / 2);
    let tar = package(d.path(), "AP_y.tar", &[("boot.img.lz4", bad)]);
    assert!(Package::open(&tar).is_err());
}

#[test]
fn only_picks_one_partition() {
    let d = tempfile::tempdir().unwrap();
    let ap = package(
        d.path(),
        "AP_x.tar",
        &[
            ("boot.img", vec![1; 100]),
            ("userdata.img", vec![2; 100]),
            ("unknown.img", vec![3; 100]),
        ],
    );
    let mut r = Request {
        packages: vec![(Slot::Ap, ap.into())],
        only: vec!["BOOT".into()],
        ..Default::default()
    };
    assert_eq!(plan(&r).unwrap(), [("boot".into(), vec![1; 100])]);
    r.only = vec!["vbmeta".into()];
    refused(&r, "nothing for vbmeta");
    r.only = vec!["typo".into()];
    refused(&r, "no partition called typo");
    r.only.clear();
    refused(&r, "erases your data");
    r.allow_wipe = true;
    refused(&r, "no partition on this device matches unknown.img");
}

#[test]
fn risky_writes_need_permission() {
    let d = tempfile::tempdir().unwrap();
    let bl = package(d.path(), "BL_x.tar", &[("preloader.img", vec![1; 100])]);
    let mut r = Request {
        packages: vec![(Slot::Bl, bl.into())],
        ..Default::default()
    };
    refused(&r, "--allow-bootloader");
    r.allow_bootloader = true;
    assert_eq!(plan(&r).unwrap().len(), 1);

    let csc = package(
        d.path(),
        "CSC_OXM_x.tar",
        &[("cache.img", vec![1; 100]), ("T220.pit", vec![0; 50])],
    );
    let mut r = Request {
        packages: vec![(Slot::Csc, csc.into())],
        ..Default::default()
    };
    refused(&r, "HOME_CSC");
    r.allow_wipe = true;
    assert_eq!(plan(&r).unwrap().len(), 1, "the .pit must never be flashed");

    let raw = d.path().join("lk.img");
    fs::write(&raw, [1; 100]).unwrap();
    refused(
        &Request {
            direct: vec![("bootloader".into(), raw)],
            ..Default::default()
        },
        "--allow-bootloader",
    );
}

#[test]
fn oversized_images_are_refused() {
    let d = tempfile::tempdir().unwrap();
    let raw = d.path().join("boot.img");
    let r = Request {
        direct: vec![("boot".into(), raw.clone())],
        ..Default::default()
    };
    fs::write(&raw, vec![1; 16 * 512]).unwrap();
    assert_eq!(plan(&r).unwrap().len(), 1);
    fs::write(&raw, vec![1; 16 * 512 + 1]).unwrap();
    refused(&r, "holds only 8192");
    // A small sparse image that would expand past the end of the partition.
    let mut sparse = vec![0u8; 100];
    sparse[..4].copy_from_slice(&0xed26_ff3au32.to_le_bytes());
    sparse[12..16].copy_from_slice(&4096u32.to_le_bytes());
    sparse[16..20].copy_from_slice(&3u32.to_le_bytes());
    fs::write(&raw, sparse).unwrap();
    refused(&r, "needs 12288 bytes");
}

#[test]
fn later_package_replaces_earlier_image() {
    let d = tempfile::tempdir().unwrap();
    let ap = package(d.path(), "AP_x.tar", &[("vbmeta.img", vec![2; 100])]);
    let bl = package(d.path(), "BL_x.tar", &[("vbmeta.img", vec![1; 100])]);
    let r = Request {
        packages: vec![(Slot::Ap, ap.into()), (Slot::Bl, bl.into())],
        allow_bootloader: true,
        ..Default::default()
    };
    assert_eq!(plan(&r).unwrap(), [("vbmeta".into(), vec![2; 100])]);
    let twice = package(
        d.path(),
        "AP_z.tar",
        &[("boot.img", vec![1; 9]), ("boot.img.lz4", lz4(&[2; 9]))],
    );
    refused(
        &Request {
            packages: vec![(Slot::Ap, twice.into())],
            ..Default::default()
        },
        "both boot.img and boot.img",
    );
}

#[test]
fn wrong_model_is_refused() {
    for (name, model) in [
        (
            "AP_T220XXU8EXH2_T220XXU8EXH2_MQB1_REV00.tar.md5",
            Some("T220"),
        ),
        ("HOME_CSC_OXM_T220OXM8EXH2_MQB1.tar.md5", Some("T220")),
        (
            "CSC_ODM_M346BODMCEZD8_MQB108736164_REV00.tar.md5",
            Some("M346"),
        ),
        ("boot.tar", None),
    ] {
        assert_eq!(model_in_name(Path::new(name)).as_deref(), model, "{name}");
    }
    let d = tempfile::tempdir().unwrap();
    let ap = package(d.path(), "AP_T220XXU8EXH2.tar", &[("boot.img", vec![1; 9])]);
    let csc = package(
        d.path(),
        "HOME_CSC_OXM_T225OXM8EXH2.tar",
        &[("cache.img", vec![1; 9])],
    );
    let mut r = Request {
        packages: vec![(Slot::Ap, ap.into())],
        model: Some("SM-T220".into()),
        ..Default::default()
    };
    assert!(plan(&r).is_ok());
    r.model = Some("SM-T225".into());
    refused(&r, "firmware is for T220");
    r.model = None;
    r.packages.push((Slot::Csc, csc.into()));
    refused(&r, "different models");
}

/// Sizes of 8 GiB and more use a different tar encoding.
#[cfg(unix)]
#[test]
fn reads_archives_with_images_over_8_gib() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("AP_big.tar");
    let size = (9u64 << 30) + 77;
    let mut h = tar::Header::new_gnu();
    h.set_path("super.img").unwrap();
    h.set_size(size);
    h.set_mode(0o644);
    h.set_cksum();
    let mut f = fs::File::create(&path).unwrap();
    f.write_all(h.as_bytes()).unwrap();
    // Sparse: takes no real disk space.
    f.set_len(512 + size.next_multiple_of(512) + 1024).unwrap();
    let p = Package::open(&path).unwrap();
    assert_eq!((p.images.len(), p.images[0].size), (1, size));
}

/// Bytes that look like line ends must not shorten the archive.
#[test]
fn last_image_full_of_newlines_survives() {
    let d = tempfile::tempdir().unwrap();
    let ap = package(
        d.path(),
        "BL_x.tar.md5",
        &[
            ("boot.img", vec![1; 100]),
            ("vbmeta.img", vec![b'\n'; 3235]),
        ],
    );
    let p = Package::open(&ap).unwrap();
    assert_eq!((p.checksum, p.images[1].size), (Checksum::Verified, 3235));
}

#[test]
fn factory_data_needs_its_own_permission() {
    let d = tempfile::tempdir().unwrap();
    let raw = d.path().join("efs.img");
    fs::write(&raw, [1; 100]).unwrap();
    let pit = Pit::parse(&pit(&[Part(1, "efs", "efs.img", 0)])).unwrap();
    let mut r = Request {
        direct: vec![("efs".into(), raw)],
        allow_wipe: true,
        ..Default::default()
    };
    let e = r.plan(r.load().unwrap(), &pit).unwrap_err().to_string();
    assert!(e.contains("--allow-device-data"), "{e}");
    r.allow_device_data = true;
    assert_eq!(r.plan(r.load().unwrap(), &pit).unwrap().len(), 1);
}

/// Names from the partition table of a real SM-T220.
#[test]
fn risky_partitions_of_a_real_tablet_are_known() {
    use odinrs::plan::{is_bootloader, is_device_data};
    for name in [
        "bootloader",
        "pgpt",
        "sgpt",
        "spmfw",
        "scp1",
        "sspm_1",
        "grd_fw",
        "tee1",
        "tzar",
        "gz1",
        "lk",
        "efuse",
    ] {
        assert!(is_bootloader(name), "{name}");
    }
    for name in [
        "efs",
        "sec_efs",
        "nvram",
        "nvdata",
        "nvcfg",
        "protect1",
        "protect2",
        "proinfo",
        "persist",
        "persistent",
        "seccfg",
        "keydata",
        "frp",
    ] {
        assert!(is_device_data(name), "{name}");
    }
    for name in [
        "boot", "recovery", "super", "vbmeta", "dtbo", "prism", "optics", "cache", "omr", "md1img",
    ] {
        assert!(!is_bootloader(name) && !is_device_data(name), "{name}");
    }
}

fn unpack(path: &Path, skip: &[Slot]) -> anyhow::Result<odinrs::archive::Unpacked> {
    odinrs::archive::unpack(path, skip, &mut |_, done, total| {
        assert!(done <= total);
        true
    })
}

#[test]
fn a_firmware_zip_is_used_as_it_is() {
    let d = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let make = |name: &str, image: &str, byte: u8| {
        let p = package(files.path(), name, &[(image, lz4(&vec![byte; 5000]))]);
        fs::read(p).unwrap()
    };
    let path = d.path().join("SM-T220.zip");
    zip(
        &path,
        &[
            ("readme.txt", b"hello".to_vec(), true),
            (
                "fw/AP_T220XXU8EXH2.tar.md5",
                make("AP_T220XXU8EXH2.tar.md5", "boot.img.lz4", 1),
                true,
            ),
            (
                "CSC_OXM_T220OXM8EXH2.tar.md5",
                make("CSC_OXM_T220OXM8EXH2.tar.md5", "cache.img.lz4", 9),
                true,
            ),
            (
                "HOME_CSC_OXM_T220OXM8EXH2.tar.md5",
                make("HOME_CSC_OXM_T220OXM8EXH2.tar.md5", "cache.img.lz4", 2),
                false,
            ),
        ],
    );
    let u = unpack(&path, &[]).unwrap();
    assert!(u.notes[0].contains("HOME_CSC was chosen"));
    // Nothing is left lying around, even while the files are in use.
    #[cfg(unix)]
    assert_eq!(fs::read_dir(d.path()).unwrap().count(), 1);
    let got = plan(&Request {
        packages: u.packages,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        got,
        [
            ("boot".into(), vec![1; 5000]),
            ("cache".into(), vec![2; 5000])
        ]
    );
    let only_ap = unpack(&path, &[Slot::Csc]).unwrap();
    assert_eq!((only_ap.packages.len(), only_ap.notes.len()), (1, 0));

    // Damage inside the zip is caught, and so are zips without firmware.
    let mut bytes = fs::read(&path).unwrap();
    let at = bytes.windows(3).position(|w| w == b"AP_").unwrap() + 60;
    bytes[at] ^= 0xff;
    let bad = d.path().join("bad.zip");
    fs::write(&bad, bytes).unwrap();
    assert!(unpack(&bad, &[]).is_err());
    zip(&bad, &[("a.txt", vec![1], false)]);
    let e = unpack(&bad, &[]).unwrap_err().to_string();
    assert!(e.contains("no firmware in it"), "{e}");
    fs::write(&bad, b"PK\x03\x04 and the rest").unwrap();
    assert!(format!("{:#}", unpack(&bad, &[]).unwrap_err()).contains("incomplete"));
}

#[test]
fn build_names_are_understood() {
    use odinrs::device::{Build, same_model};
    for (text, model, version) in [
        ("T220XXU8EXH2", "T220", '8'),
        ("T220OXM8EXH2", "T220", '8'),
        ("F968BXXS7BZH3", "F968B", '7'),
        ("S931U1UES2BYF1", "S931U1", '2'),
        ("M346BODMCEZD8", "M346B", 'C'),
    ] {
        let b = Build::parse(text).unwrap();
        assert_eq!((b.model.as_str(), b.version), (model, version), "{text}");
    }
    for text in [
        "MQB82274412",
        "I9300XXEMK4",
        "REV00",
        "",
        "T220",
        "ΑΒΓ220XXU8EXH2",
    ] {
        assert_eq!(Build::parse(text), None, "{text}");
    }
    let v = |t| Build::parse(t).unwrap();
    assert!(v("T220XXU9EXH2").is_older_than(&v("T220XXUAEXH2")));
    assert!(!v("T220XXU8EXH2").is_older_than(&v("T220XXU8AXH2")));
    assert!(same_model("SM-S931U1", "S931U") && !same_model("SM-G965F", "SM-G965U"));
}

#[test]
fn the_device_itself_is_checked() {
    use odinrs::device::DeviceInfo;
    let d = tempfile::tempdir().unwrap();
    let request = |name: &str| Request {
        packages: vec![(
            Slot::Ap,
            package(d.path(), name, &[("boot.img", vec![1; 9])]).into(),
        )],
        ..Default::default()
    };
    let t220 = DeviceInfo::parse(T220.as_bytes()).unwrap();
    let is = |model: &str| DeviceInfo {
        model: Some(model.into()),
        ..Default::default()
    };
    let same = request("AP_T220XXU8EXH2.tar");
    assert_eq!(same.check_device(&t220).unwrap(), Vec::<String>::new());
    assert!(same.check_device(&is("SM-T225")).is_err());
    assert!(same.check_device(&DeviceInfo::default()).is_err());
    // The letter after the number matters.
    let g965f = request("AP_G965FXXU8EXH2.tar");
    assert!(g965f.check_device(&is("SM-G965F")).is_ok());
    assert!(g965f.check_device(&is("SM-G965U")).is_err());
    let older = request("AP_T220XXU7DWH1.tar");
    assert!(older.check_device(&t220).unwrap()[0].starts_with("this is a downgrade"));
    let unnamed = request("AP_custom.tar");
    assert!(unnamed.check_device(&t220).unwrap()[0].contains("don't say"));

    // The same warning from a build typed in by hand.
    let mut r = request("AP_T220XXU7DWH1.tar");
    r.current_build = Some("T220XXU8EXH2".into());
    assert!(
        r.load()
            .unwrap()
            .notes
            .iter()
            .any(|n| n.contains("bootloader version 7"))
    );
    // As Android's settings show it.
    r.current_build = Some("UP1A.231005.007.T220XXU8EXH2".into());
    assert!(r.load().is_ok());
    r.current_build = Some("T225XXU8EXH2".into());
    refused(&r, "but the firmware is for T220");
    r.current_build = Some("8".into());
    refused(&r, "isn't a build number");
}
