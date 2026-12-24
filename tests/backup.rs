//! Backups against a pretend device that answers shell commands.
use std::cell::{Cell, RefCell};
use std::fs;
use std::io::Read;

use anyhow::{Result, bail};
use md5::{Digest, Md5};
use odinrs::backup::{Shell, run};

struct Phone {
    root: bool,
    /// How many times efs changes between being read and being checked.
    busy: Cell<u32>,
    /// Loses the end of this partition.
    cut: &'static str,
    asked: RefCell<Vec<String>>,
}

fn phone() -> Phone {
    Phone {
        root: true,
        busy: Cell::new(0),
        cut: "",
        asked: RefCell::default(),
    }
}

const PARTS: [(&str, usize); 6] = [
    ("boot", 3_000_000),
    ("efs", 5000),
    ("super", 9000),
    ("userdata", 9000),
    ("sda", 90),
    ("rsv1", 10),
];

fn content(name: &str) -> Vec<u8> {
    let len = PARTS.iter().find(|p| p.0 == name).unwrap().1;
    // Includes every byte, so changed line ends would show.
    (0..len)
        .map(|i| (i * 7 + i / 256 + name.len()) as u8)
        .collect()
}

impl Phone {
    fn inner<'a>(&self, command: &'a str) -> Result<&'a str> {
        self.asked.borrow_mut().push(command.into());
        match command
            .strip_prefix("su -c '")
            .and_then(|c| c.strip_suffix('\''))
        {
            Some(c) if self.root => Ok(c),
            _ => bail!("not allowed"),
        }
    }
}

impl Shell for Phone {
    fn text(&self, command: &str) -> Result<String> {
        if command == "id" {
            return Ok("uid=2000(shell)".into());
        }
        let c = self.inner(command)?;
        Ok(if c == "id" {
            "uid=0(root)".into()
        } else if c.starts_with("ls -d") {
            "/dev/block/by-name\n".into()
        } else if c.starts_with("for p in") {
            PARTS.iter().map(|(n, s)| format!("{n} {s}\n")).collect()
        } else if let Some(p) = c.strip_prefix("md5sum /dev/block/by-name/") {
            let mut data = content(p);
            if p == "efs" && self.busy.get() > 0 {
                self.busy.set(self.busy.get() - 1);
                data[0] ^= 1;
            }
            let sum: String = Md5::digest(&data)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            format!("{sum}  /dev/block/by-name/{p}\n")
        } else {
            panic!("unexpected command {c}")
        })
    }
    fn stream(&self, command: &str) -> Result<Box<dyn Read>> {
        let name = self
            .inner(command)?
            .strip_prefix("cat /dev/block/by-name/")
            .unwrap();
        let mut data = content(name);
        if name == self.cut {
            data.truncate(data.len() / 2);
        }
        Ok(Box::new(std::io::Cursor::new(data)))
    }
}

#[test]
fn copies_are_exact_and_skip_what_is_no_use() {
    let d = tempfile::tempdir().unwrap();
    let to = d.path().join("new/backup");
    let p = phone();
    p.busy.set(2);
    let mut last = 0;
    let b = run(&p, &to, &[], false, &mut |p| {
        assert!(p.done <= p.total);
        last = p.done;
        true
    })
    .unwrap();
    let names: Vec<_> = b.saved.iter().map(|s| s.0.as_str()).collect();
    assert_eq!((names, b.failed.len()), (vec!["boot", "efs", "rsv1"], 0));
    assert_eq!(last, 3_005_010);
    for name in ["boot", "efs", "rsv1"] {
        assert!(fs::read(to.join(format!("{name}.img"))).unwrap() == content(name));
    }
    assert_eq!(
        fs::read_to_string(to.join("checksums.md5"))
            .unwrap()
            .lines()
            .count(),
        3
    );
    assert_eq!(fs::read_dir(&to).unwrap().count(), 4, "no leftovers");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&to).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }
    // Reading is all it ever does.
    for c in p.asked.borrow().iter() {
        assert!(
            !c.contains("dd ") && !c.contains("of=") && !c.replace("2>/dev/null", "").contains('>'),
            "{c}"
        );
    }
    assert!(
        run(&phone(), &to, &[], false, &mut |_| true).is_err(),
        "never into an old backup"
    );
}

#[test]
fn a_bad_copy_is_reported_and_not_kept() {
    let d = tempfile::tempdir().unwrap();
    let mut p = phone();
    p.busy.set(99);
    p.cut = "boot";
    let to = d.path().join("b");
    let b = run(&p, &to, &[], false, &mut |_| true).unwrap();
    assert_eq!(b.saved.len(), 1);
    assert!(b.failed[0].1.contains("bytes arrived") && b.failed[1].1.contains("kept changing"));
    assert!(!to.join("boot.img").exists() && !to.join("efs.img").exists());
}

#[test]
fn choices_and_refusals() {
    let d = tempfile::tempdir().unwrap();
    let to = |n: &str| d.path().join(n);
    let all = run(&phone(), &to("all"), &[], true, &mut |_| true).unwrap();
    let names: Vec<_> = all.saved.iter().map(|s| s.0.as_str()).collect();
    assert_eq!(names, ["boot", "efs", "super", "rsv1"]);
    let one = run(&phone(), &to("one"), &["efs".into()], false, &mut |_| true).unwrap();
    assert_eq!(one.saved, [("efs".to_string(), 5000)]);
    let mut no_root = phone();
    no_root.root = false;
    let e = run(&no_root, &to("x"), &[], false, &mut |_| true).unwrap_err();
    assert!(e.to_string().contains("needs root") && !to("x").exists());
    assert!(run(&phone(), &to("x"), &["typo".into()], false, &mut |_| true).is_err());
    let e = run(&phone(), &to("y"), &[], false, &mut |p| {
        p.partition == "boot"
    })
    .unwrap_err();
    assert!(e.to_string().contains("stopped"));
    // What was finished can still be restored.
    let kept = odinrs::backup::open(&to("y")).unwrap();
    assert_eq!(kept[0].partition, "boot");
    assert!(to("y").join("boot.img").exists() && !to("y").join("efs.part").exists());
}

#[test]
fn a_backup_opens_again_and_damage_is_noticed() {
    use odinrs::backup::{Group, check, list, open};
    let d = tempfile::tempdir().unwrap();
    let to = d.path().join("b");
    run(&phone(), &to, &[], true, &mut |_| true).unwrap();
    let saved = open(&to).unwrap();
    let names: Vec<_> = saved.iter().map(|s| s.partition.as_str()).collect();
    assert_eq!(names, ["boot", "efs", "super", "rsv1"]);
    for s in &saved {
        check(&s.path, &s.md5).unwrap();
    }
    fs::write(to.join("efs.img"), [1; 5000]).unwrap();
    assert!(check(&saved[1].path, &saved[1].md5).is_err());
    fs::remove_file(to.join("boot.img")).unwrap();
    assert!(
        open(&to)
            .unwrap_err()
            .to_string()
            .contains("boot.img is missing")
    );
    // A checksum file can't point outside its folder.
    let evil = format!("{}  ../secret.img\n", "a".repeat(32));
    fs::write(to.join("checksums.md5"), evil).unwrap();
    assert!(open(&to).is_err() && open(d.path()).is_err());

    let listed: Vec<_> = list(&phone()).unwrap().into_iter().map(|p| p.0).collect();
    assert_eq!(listed, ["boot", "efs", "super", "rsv1"]);
    for (name, group) in [
        ("boot", Group::Start),
        ("super", Group::System),
        ("metadata", Group::Device),
        ("efs", Group::Device),
        ("lk", Group::Bootloader),
        ("md1img", Group::Other),
    ] {
        assert_eq!(Group::of(name), group, "{name}");
    }
}
