mod common;

use std::io::Read;

use common::{Part, Sim, T220, pit};
use odinrs::pit::{Entry, Pit};
use odinrs::protocol::Session;
use odinrs::transport::Transport;

fn table() -> Vec<u8> {
    pit(&[
        Part(1, "boot", "boot.img", 65536),
        Part(2, "super", "super.img", 0),
        Part(3, "vbmeta", "vbmeta.img", 128),
        Part(4, "userdata", "userdata.img", 0),
    ])
}

fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 31 + i / 251) as u8).collect()
}

fn flash_one(link: &mut dyn Transport, image: &[u8]) -> anyhow::Result<()> {
    let mut s = Session::begin(link)?;
    let p = Pit::parse(&s.read_pit()?)?;
    let boot: Entry = p.by_filename("boot.img")?.unwrap().clone();
    s.announce(image.len() as u64)?;
    s.flash(&boot, &mut &image[..], image.len() as u64, &mut |_| {})?;
    s.end(true)
}

#[test]
fn reads_the_partition_table() {
    let mut sim = Sim::new(table());
    let mut s = Session::begin(&mut sim).unwrap();
    assert_eq!(s.read_pit().unwrap(), table());
    s.end(false).unwrap();
    assert!(sim.ended && !sim.rebooted);
}

#[test]
fn writes_exact_bytes_at_awkward_sizes() {
    const PART: usize = 1 << 20;
    for version in [1, 3] {
        for len in [
            1,
            511,
            PART - 1,
            PART,
            PART + 1,
            30 * PART,
            30 * PART + 1,
            61 * PART + 7,
        ] {
            let image = pattern(len);
            let mut sim = Sim::new(table());
            sim.version = version;
            flash_one(&mut sim, &image).unwrap();
            assert!(sim.flash[&1] == image, "version {version}, {len} bytes");
            assert_eq!(sim.total, len as u64);
            assert!(sim.rebooted);
        }
    }
}

/// Images over 4 GiB were cut short yet reported as written.
#[test]
fn images_over_4_gib_arrive_whole() {
    let size = (4u64 << 30) + (512 << 20) + 5;
    let mut sim = Sim::new(table());
    sim.keep = false;
    let mut s = Session::begin(&mut sim).unwrap();
    let p = Pit::parse(&s.read_pit().unwrap()).unwrap();
    s.announce(size).unwrap();
    let mut seen = 0;
    s.flash(
        p.by_partition("super").unwrap().unwrap(),
        &mut std::io::repeat(7).take(size),
        size,
        &mut |n| {
            assert!(n > seen && n <= size);
            seen = n;
        },
    )
    .unwrap();
    s.end(true).unwrap();
    assert_eq!((sim.total, sim.written[&2], seen), (size, size, size));
}

#[test]
fn device_errors_stop_the_flash() {
    let mut sim = Sim::new(table());
    sim.fail_writes = true;
    let e = format!("{:#}", flash_one(&mut sim, &pattern(5000)).unwrap_err());
    assert!(e.contains("writing boot failed") && e.contains("-4"), "{e}");
    assert!(!sim.rebooted);
}

#[test]
fn short_image_is_an_error() {
    let mut sim = Sim::new(table());
    let mut s = Session::begin(&mut sim).unwrap();
    let p = Pit::parse(&s.read_pit().unwrap()).unwrap();
    s.announce(100).unwrap();
    assert!(
        s.flash(&p.entries[0], &mut &[0u8; 50][..], 100, &mut |_| {})
            .is_err()
    );
}

/// Download Mode ignores a second handshake.
#[test]
fn silent_device_explains_the_way_out() {
    struct Silent;
    impl Transport for Silent {
        fn write(&mut self, _: &[u8], _: std::time::Duration) -> anyhow::Result<()> {
            Ok(())
        }
        fn read(&mut self, _: usize, _: usize, _: std::time::Duration) -> anyhow::Result<Vec<u8>> {
            anyhow::bail!("the device didn't answer in time")
        }
    }
    let e = Session::begin(&mut Silent).err().unwrap();
    assert!(format!("{e:#}").contains("enter Download Mode again"));
}

#[test]
fn damaged_partition_tables_are_rejected() {
    let good = table();
    assert!(Pit::parse(&good[..good.len() - 1]).is_err());
    assert!(Pit::parse(&good[..10]).is_err());
    assert!(Pit::parse(&[0; 200]).is_err());
    let mut huge = good.clone();
    huge[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(Pit::parse(&huge).is_err());
}

/// The same flash through a real serial port (a pseudo-terminal).
#[cfg(unix)]
#[test]
fn works_over_a_serial_port() {
    use odinrs::transport::Serial;
    use serialport::{SerialPort, TTYPort};
    use std::io::Write;
    use std::time::Duration;

    let (mut device, mut host) = TTYPort::pair().unwrap();
    device.set_timeout(Duration::from_secs(20)).unwrap();
    host.set_timeout(Duration::from_millis(100)).unwrap();
    let image = pattern((2 << 20) + 12345);
    let sim = std::thread::spawn(move || {
        let mut sim = Sim::new(table());
        while !sim.rebooted {
            let mut m = vec![0; sim.next_len()];
            device.read_exact(&mut m).unwrap();
            sim.message(&m);
            device.write_all(&sim.take_output()).unwrap();
        }
        (sim, device)
    });
    flash_one(&mut Serial::from_port(Box::new(host)), &image).unwrap();
    assert!(sim.join().unwrap().0.flash[&1] == image);
}

/// Some devices answer only after the USB connection
/// has been cleared or reset, and an early answer can turn up late.
#[test]
fn retries_a_deaf_device() {
    use std::time::Duration;
    struct Deaf {
        sim: Sim,
        wakes_at: u32,
        attempt: u32,
        late: bool,
    }
    impl Transport for Deaf {
        fn write(&mut self, d: &[u8], t: Duration) -> anyhow::Result<()> {
            if self.attempt < self.wakes_at {
                Ok(())
            } else {
                self.sim.write(d, t)
            }
        }
        fn read(&mut self, min: usize, max: usize, t: Duration) -> anyhow::Result<Vec<u8>> {
            if self.late && t < Duration::from_secs(1) {
                self.late = false;
                return Ok(b"LOKE".to_vec());
            }
            self.sim.read(min, max, t)
        }
        fn rearm(&mut self, attempt: u32) -> bool {
            self.attempt = attempt;
            attempt < 4
        }
    }
    for wakes_at in 0..4 {
        let mut d = Deaf {
            sim: Sim::new(table()),
            wakes_at,
            attempt: 0,
            late: wakes_at > 0,
        };
        flash_one(&mut d, &pattern(5000)).unwrap();
        assert!(d.sim.rebooted && !d.late);
    }
    let mut dead = Deaf {
        sim: Sim::new(table()),
        wakes_at: 9,
        attempt: 0,
        late: false,
    };
    assert!(Session::begin(&mut dead).is_err());
}

#[test]
fn asks_the_device_what_it_is() {
    use odinrs::protocol::ask_device;
    use std::cell::RefCell;
    let mut sim = Sim::new(table());
    sim.info = Some(T220);
    let log = RefCell::new(Vec::new());
    let info = ask_device(&mut sim, &|l| log.borrow_mut().push(l)).unwrap();
    assert_eq!(
        (
            info.model.as_deref(),
            info.build.as_deref(),
            info.storage_gb
        ),
        (Some("SM-T220"), Some("T220XXU8EXH2"), Some(32))
    );
    let shown = format!("{info:?} {:?}", log.borrow());
    assert!(!shown.contains("SECRETSERIAL"), "{shown}");
    // Other tools flash straight after asking.
    flash_one(&mut sim, &pattern(5000)).unwrap();

    let e = ask_device(&mut Sim::new(table()), &|_| {}).unwrap_err();
    assert!(format!("{e:#}").contains("without asking"), "{e:#}");
}

#[test]
fn the_log_follows_every_step() {
    use std::cell::RefCell;
    let log = RefCell::new(Vec::new());
    let push = |l| log.borrow_mut().push(l);
    let mut sim = Sim::new(table());
    let mut s = Session::begin_logged(&mut sim, &push).unwrap();
    let p = Pit::parse(&s.read_pit().unwrap()).unwrap();
    let image = pattern(31 << 20);
    s.announce(image.len() as u64).unwrap();
    s.flash(&p.entries[0], &mut &image[..], 31 << 20, &mut |_| {})
        .unwrap();
    s.end(true).unwrap();
    let text = log.borrow().join("\n");
    let mut at = 0;
    for step in [
        "Handshake",
        "protocol 3",
        "Partition table read: 4 entries",
        "Announced 31.0 MiB",
        "Writing boot, 31.0 MiB",
        "boot: 30.0 MiB of 31.0 MiB",
        "boot written in",
        "Session closed",
        "Restarting",
    ] {
        at += text[at..]
            .find(step)
            .unwrap_or_else(|| panic!("{step} missing or out of order in:\n{text}"));
    }
}

/// Reported for the SM-A075F: no handshake once it has said what it is.
#[test]
fn a_device_that_locks_after_answering_is_not_written() {
    let mut sim = Sim::new(table());
    sim.info = Some(T220);
    sim.locks_after_info = true;
    odinrs::protocol::ask_device(&mut sim, &|_| {}).unwrap();
    let e = flash_one(&mut sim, &pattern(5000)).unwrap_err();
    assert!(format!("{e:#}").contains("enter Download Mode again"));
    assert!(sim.written.is_empty());
}

/// Interfaces of a real SM-T220 running a generic system image, which has the
/// same product ID as Download Mode.
#[test]
fn android_is_not_mistaken_for_download_mode() {
    use odinrs::transport::{Mode, mode};
    let adb = (0xff, 0x42, 1);
    let modem = [(2, 2, 1), (10, 0, 0)];
    assert_eq!(mode(0x685d, &[adb]), Some(Mode::Android));
    // File transfer alone: switched on, with USB debugging off.
    assert_eq!(mode(0x6860, &[(6, 1, 1)]), Some(Mode::Android));
    assert!(!odinrs::transport::has_adb(&[(6, 1, 1)]) && odinrs::transport::has_adb(&[adb]));
    assert_eq!(mode(0x685d, &modem), Some(Mode::Download));
    // Stock Android: file transfer, modem and adb together.
    assert_eq!(
        mode(0x6860, &[(6, 1, 1), modem[0], modem[1], adb]),
        Some(Mode::Android)
    );
    assert_eq!(mode(0x685d, &[]), Some(Mode::Download));
    // A Samsung SSD is neither.
    assert_eq!(mode(0x61f5, &[(8, 6, 0x50)]), None);
    #[cfg(not(windows))]
    assert_eq!(mode(0x685d, &[(8, 6, 0x50)]), Some(Mode::Android));
}

/// adb also lists devices on the network. Only the one on the cable counts.
#[test]
fn adb_must_see_the_device_on_the_cable() {
    use odinrs::adb::check_ready;
    let list =
        "List of devices attached\nR9TEST\tdevice\n10.0.0.2:5555\tdevice\nOTHER\tunauthorized\n\n";
    assert!(check_ready(list, "R9TEST").is_ok());
    let why = |serial| check_ready(list, serial).unwrap_err().to_string();
    assert!(why("OTHER").contains("trust this computer"));
    assert!(why("R9").contains("can't see the device"));
    assert!(why("ABSENT").contains("USB debugging"));
}
