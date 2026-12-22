//! The interface agents rely on: JSON shape, exit codes, and no unapproved writes.
mod common;

use std::fs;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use common::{Part, pit};
use serde_json::Value;

fn table() -> Vec<u8> {
    pit(&[
        Part(1, "boot", "boot.img", 65536),
        Part(5, "bootloader", "preloader.img", 65536),
    ])
}

fn odinrs(dir: &Path, args: &[&str]) -> (i32, Value, Output) {
    let out = Command::new(env!("CARGO_BIN_EXE_odinrs"))
        .current_dir(dir)
        .arg("--json")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let json = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
    (out.status.code().unwrap(), json, out)
}

fn setup() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    fs::write(d.path().join("device.pit"), table()).unwrap();
    fs::write(d.path().join("boot.img"), vec![7; 3_000_000]).unwrap();
    d
}

const DRY: [&str; 5] = [
    "flash",
    "--partition",
    "boot=boot.img",
    "--dry-run",
    "device.pit",
];

#[test]
fn dry_run_gives_a_plan_id_tied_to_the_content() {
    let d = setup();
    let (code, a, _) = odinrs(d.path(), &DRY);
    assert_eq!(
        (code, &a["ok"], &a["written"]),
        (0, &true.into(), &"nothing".into())
    );
    assert_eq!(a["plan"][0]["partition"], "boot");
    assert_eq!(a["plan_id"], odinrs(d.path(), &DRY).1["plan_id"]);
    let mut changed = vec![7; 3_000_000];
    changed[2_999_999] = 8;
    fs::write(d.path().join("boot.img"), changed).unwrap();
    assert_ne!(a["plan_id"], odinrs(d.path(), &DRY).1["plan_id"]);
}

#[test]
fn never_writes_unattended_without_a_plan_id() {
    let d = setup();
    let (code, v, _) = odinrs(d.path(), &["flash", "--partition", "boot=boot.img"]);
    assert_eq!(
        (code, &v["code"], &v["written"]),
        (4, &"refused".into(), &"nothing".into())
    );
}

#[test]
fn failures_are_distinguishable() {
    let d = setup();
    let run = |args: &[&str]| {
        let (code, v, _) = odinrs(d.path(), args);
        (code, v["code"].as_str().unwrap_or("").to_string())
    };
    let boot = [
        "flash",
        "--partition",
        "bootloader=boot.img",
        "--dry-run",
        "device.pit",
    ];
    assert_eq!(run(&boot), (4, "refused".into()));
    assert_eq!(run(&["pit", "--file", "missing.pit"]), (1, "failed".into()));
    assert_eq!(
        run(&["pit", "--port", "no-such-port", "--save", "new.pit"]),
        (3, "no_connection".into())
    );
    assert!(!d.path().join("new.pit").exists());
    assert_eq!(run(&["nonsense"]).0, 2);
}

#[test]
fn guide_is_built_in() {
    let d = setup();
    assert!(
        odinrs(d.path(), &["agent-guide"]).1["guide"]
            .as_str()
            .unwrap()
            .contains("--confirm")
    );
}

/// The whole program against the simulated device. Linux only: macOS
/// pseudo-terminals reject the serial speed setting.
#[cfg(target_os = "linux")]
#[test]
fn approved_plan_is_written_and_any_other_is_not() {
    use common::Sim;
    use serialport::{SerialPort, TTYPort};
    use std::io::{Read, Write};
    use std::time::Duration;

    let d = setup();
    let id = odinrs(d.path(), &DRY).1["plan_id"]
        .as_str()
        .unwrap()
        .to_string();
    for (confirm, fail_writes, exit, written) in [
        (id.as_str(), false, 0, "all"),
        ("0000", false, 4, "nothing"),
        (id.as_str(), true, 6, "partial"),
    ] {
        let (mut device, host) = TTYPort::pair().unwrap();
        device.set_timeout(Duration::from_secs(20)).unwrap();
        let port = host.name().unwrap();
        drop(host); // it holds a lock that would keep odinrs out
        let sim = std::thread::spawn(move || {
            let mut sim = Sim::new(table());
            sim.fail_writes = fail_writes;
            let mut opened = false;
            loop {
                let mut m = vec![0; sim.next_len()];
                // Reads fail until odinrs has opened its end.
                let start = std::time::Instant::now();
                while let Err(e) = device.read_exact(&mut m) {
                    assert!(!opened && start.elapsed() < Duration::from_secs(20), "{e}");
                    std::thread::sleep(Duration::from_millis(5));
                }
                opened = true;
                sim.message(&m);
                device.write_all(&sim.take_output()).unwrap();
                if sim.rebooted || sim.failed || (sim.ended && sim.total == 0) {
                    return (sim, device);
                }
            }
        });
        let (code, v, out) = odinrs(
            d.path(),
            &[
                "flash",
                "--partition",
                "boot=boot.img",
                "--port",
                &port,
                "--confirm",
                confirm,
            ],
        );
        assert_eq!(
            (code, v["written"].as_str().unwrap()),
            (exit, written),
            "{v}"
        );
        let (sim, _device) = sim.join().unwrap();
        assert_eq!(
            sim.flash.get(&1).map(Vec::len),
            (exit == 0).then_some(3_000_000)
        );
        if exit == 0 {
            assert!(String::from_utf8_lossy(&out.stderr).contains("\"percent\":100"));
        }
    }
}
