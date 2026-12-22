//! The desktop app, driven through its accessible labels against the simulated
//! device. Set SHOTS=<folder> to also save pictures of every state.
mod common;

use md5::Digest;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{Part, Sim, pit};
use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use odinrs::gui::{App, Devices};
use odinrs::plan::Slot;
use odinrs::transport::Transport;

struct Shared(Arc<Mutex<Sim>>, Duration);

impl Transport for Shared {
    fn write(&mut self, d: &[u8], t: Duration) -> anyhow::Result<()> {
        if d.len() > 2000 {
            std::thread::sleep(self.1);
        }
        self.0.lock().unwrap().write(d, t)
    }
    fn read(&mut self, min: usize, max: usize, t: Duration) -> anyhow::Result<Vec<u8>> {
        self.0.lock().unwrap().read(min, max, t)
    }
}

struct Rig {
    app: Harness<'static, App>,
    sim: Arc<Mutex<Sim>>,
    devices: Arc<Mutex<Devices>>,
    dir: tempfile::TempDir,
}

const MB: usize = 1 << 20;

fn rig(dark: bool, slow: u64) -> Rig {
    let sim = Arc::new(Mutex::new(Sim::new(pit(&[
        Part(1, "boot", "boot.img", 65536),
        Part(2, "super", "super.img", 0),
        Part(3, "vbmeta", "vbmeta.img", 128),
        Part(4, "userdata", "userdata.img", 0),
        Part(5, "bootloader", "preloader.img", 65536),
        Part(6, "recovery", "recovery.img", 0),
        Part(7, "prism", "prism.img", 0),
        Part(8, "omr", "omr.img", 0),
        Part(9, "efs", "efs.img", 0),
    ]))));
    let devices = Arc::new(Mutex::new(Devices {
        count: 1,
        port: Some("/dev/cu.usbmodem1101".into()),
    }));
    let (s, d) = (sim.clone(), devices.clone());
    let mut builder = Harness::builder()
        .with_size(egui::vec2(680.0, 500.0))
        .with_pixels_per_point(2.0)
        .with_theme(if dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        });
    if std::env::var_os("SHOTS").is_some() {
        builder = builder.wgpu();
    }
    let app = builder.build_eframe(move |cc| {
        let link = move || {
            Ok(Box::new(Shared(s.clone(), Duration::from_millis(slow))) as Box<dyn Transport>)
        };
        App::new(&cc.egui_ctx, Arc::new(link), d)
    });
    Rig {
        app,
        sim,
        devices,
        dir: tempfile::tempdir().unwrap(),
    }
}

impl Rig {
    fn has(&self, text: &str) -> bool {
        self.app.query_all_by_label_contains(text).next().is_some()
    }
    fn wait(&mut self, text: &str) {
        let start = Instant::now();
        while !self.has(text) {
            assert!(
                start.elapsed() < Duration::from_secs(15),
                "never saw {text:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
            self.app.step();
        }
        self.app.run_steps(3);
    }
    fn click(&mut self, label: &str) {
        self.app.get_by_label(label).click();
        self.app.run_steps(3);
    }
    fn can_start(&self) -> bool {
        !self
            .app
            .get_by_label("Start")
            .accesskit_node()
            .is_disabled()
    }
    fn package(&self, name: &str, files: &[(&str, usize)]) -> std::path::PathBuf {
        let mut tar = tar::Builder::new(Vec::new());
        for (n, len) in files {
            let mut h = tar::Header::new_ustar();
            h.set_size(*len as u64);
            h.set_mode(0o644);
            h.set_cksum();
            tar.append_data(&mut h, n, &vec![n.len() as u8; *len][..])
                .unwrap();
        }
        let path = self.dir.path().join(name);
        let mut bytes = tar.into_inner().unwrap();
        if let Some(inner) = name.strip_suffix(".md5") {
            let sum = md5::Md5::digest(&bytes);
            let sum: String = sum.iter().map(|b| format!("{b:02x}")).collect();
            bytes.extend(format!("{sum}  {inner}\n").bytes());
        }
        fs::write(&path, bytes).unwrap();
        path
    }
    fn add(&mut self, slot: Slot, path: &Path) {
        let ctx = self.app.ctx.clone();
        self.app.state_mut().choose(&ctx, slot, path.to_path_buf());
        self.wait(if path.extension().is_some_and(|e| e == "md5") {
            "Checksum"
        } else {
            "No checksum"
        });
    }
    fn shot(&mut self, name: &str) {
        let Some(dir) = std::env::var_os("SHOTS") else {
            return;
        };
        // Let the band finish changing colour.
        self.app.event(egui::Event::PointerGone);
        self.app.run_steps(20);
        let image = self.app.render().unwrap();
        image
            .save(Path::new(&dir).join(format!("{name}.png")))
            .unwrap();
    }
}

fn ap(r: &Rig) -> std::path::PathBuf {
    r.package(
        "AP_T220XXU8EXH2_T220XXU8EXH2_MQB82274412_REV00_user_low_ship.tar.md5",
        &[
            ("boot.img", 3 * MB),
            ("super.img", 40 * MB),
            ("vbmeta.img", 4096),
            ("recovery.img", 6 * MB),
            ("prism.img", 5 * MB),
        ],
    )
}

fn whole_flash(dark: bool) {
    let theme = if dark { "dark" } else { "light" };
    let mut r = rig(dark, 12);
    r.devices.lock().unwrap().count = 0;
    r.wait("No device");
    r.shot(&format!("{theme}-1-empty"));
    r.click("Guide");
    r.shot(&format!("{theme}-1-guide"));
    r.click("Guide");
    r.devices.lock().unwrap().count = 1;
    let file = ap(&r);
    r.add(Slot::Ap, &file);
    let csc = r.package(
        "HOME_CSC_OXM_T220OXM8EXH2_MQB82274412_REV00.tar.md5",
        &[("omr.img", 2 * MB)],
    );
    r.add(Slot::Csc, &csc);
    r.wait("Device connected");
    r.wait("You'll review everything");
    r.click("All 5 images");
    r.app.run_steps(30);
    r.shot(&format!("{theme}-2-files"));
    r.click("Start");
    r.wait("This is what will be written");
    r.shot(&format!("{theme}-3-review"));
    r.app.set_size(egui::vec2(560.0, 420.0));
    r.shot(&format!("{theme}-3-review-small"));
    r.app.set_size(egui::vec2(680.0, 500.0));
    r.app.run_steps(3);
    assert!(
        r.sim.lock().unwrap().written.is_empty(),
        "nothing may be written before approval"
    );
    r.click("Write 6 partitions");
    r.wait("Writing super");
    r.app.run_steps(4);
    r.shot(&format!("{theme}-4-writing"));
    r.wait("PASS. All 6 partitions were written");
    r.shot(&format!("{theme}-5-pass"));
    let sim = r.sim.lock().unwrap();
    assert!(sim.rebooted);
    assert_eq!(
        (
            sim.flash[&1].len(),
            sim.flash[&2].len(),
            sim.flash[&8].len()
        ),
        (3 * MB, 40 * MB, 2 * MB)
    );
}

#[test]
fn full_firmware_from_start_to_pass() {
    whole_flash(false);
}

#[test]
fn full_firmware_in_the_dark() {
    whole_flash(true);
}

#[test]
fn going_back_keeps_the_one_connection() {
    let mut r = rig(false, 0);
    let file = ap(&r);
    r.add(Slot::Ap, &file);
    r.click("Start");
    r.wait("This is what will be written");
    r.click("Back");
    // The simulated device panics on a second handshake.
    r.click("Start");
    r.wait("This is what will be written");
    r.click("Write 5 partitions");
    r.wait("PASS");
}

#[test]
fn one_partition_out_of_a_package() {
    let mut r = rig(true, 0);
    r.click("One partition");
    let file = ap(&r);
    let ctx = r.app.ctx.clone();
    r.app.state_mut().choose_single(&ctx, file);
    r.wait("Which one?");
    assert!(!r.can_start());
    r.click("boot.img");
    r.shot("dark-6-one-partition");
    r.click("Start");
    r.wait("Write 1 partition");
    r.click("Write 1 partition");
    r.wait("PASS. 1 partition was written");
    assert_eq!(r.sim.lock().unwrap().written.len(), 1);
}

#[test]
fn risky_files_need_consent_and_changes_withdraw_it() {
    let mut r = rig(false, 0);
    let bl = r.package("BL_T220XXU8EXH2.tar", &[("preloader.img", 100)]);
    r.add(Slot::Bl, &bl);
    let csc = r.package("CSC_OXM_T220OXM8EXH2.tar", &[("omr.img", 100)]);
    r.add(Slot::Csc, &csc);
    r.wait("Tick the bootloader warning");
    assert!(!r.can_start());
    r.click("Write the bootloader. A bad write here can't be repaired over USB.");
    assert!(!r.can_start());
    r.click("Erase everything stored on the device.");
    r.shot("light-7-consent");
    r.app.set_size(egui::vec2(560.0, 420.0));
    r.shot("light-7-consent-small");
    r.app.set_size(egui::vec2(680.0, 500.0));
    r.app.run_steps(3);
    assert!(r.can_start());
    let ap = ap(&r);
    r.add(Slot::Ap, &ap);
    r.app.run_steps(5);
    assert!(!r.can_start(), "a new file must ask again");
}

#[test]
fn a_bad_file_never_reaches_the_device() {
    let mut r = rig(false, 0);
    let path = r.dir.path().join("AP_T220.tar.md5");
    fs::write(&path, vec![1; 4000]).unwrap();
    let ctx = r.app.ctx.clone();
    r.app.state_mut().choose(&ctx, Slot::Ap, path);
    r.wait("Can't be used");
    r.shot("light-8-bad-file");
    assert!(!r.can_start());
}

#[test]
fn failure_midway_says_fail_and_what_to_do() {
    let mut r = rig(false, 0);
    r.sim.lock().unwrap().fail_writes = true;
    let file = ap(&r);
    r.add(Slot::Ap, &file);
    r.click("Start");
    r.wait("This is what will be written");
    r.click("Write 5 partitions");
    r.wait("FAIL. Stopped while writing boot");
    r.wait("What to do now");
    r.shot("light-9-fail");
    assert!(!r.has("PASS"));
    // Still plugged in, but Download Mode has to be entered again.
    r.click("Back to files");
    r.wait("Restart Download Mode.");
    assert!(!r.can_start());
    r.devices.lock().unwrap().count = 0;
    r.wait("The last write was incomplete");
    r.devices.lock().unwrap().count = 1;
    r.app.run_steps(5);
    assert!(r.can_start() && r.has("The last write was incomplete"));
}

#[test]
fn unknown_partition_stops_before_writing() {
    let mut r = rig(true, 0);
    let file = r.package("AP_T225.tar", &[("mystery.img", 100)]);
    r.add(Slot::Ap, &file);
    r.click("Start");
    r.wait("Stopped. Nothing was written");
    r.shot("dark-10-stopped");
    assert!(r.sim.lock().unwrap().written.is_empty());
}

#[test]
fn device_data_has_its_own_warning() {
    let mut r = rig(false, 0);
    let file = r.package("AP_T220.tar", &[("efs.img", 100)]);
    r.add(Slot::Ap, &file);
    r.wait("Tick the device data warning");
    assert!(r.has("IMEI") && !r.has("Erase everything"));
    r.shot("light-11-device-data");
    // The link in the corner leads to the box, and the keyboard can tick it.
    r.click("Tick the device data warning to continue.");
    r.app.key_press(egui::Key::Space);
    r.app.run_steps(5);
    assert!(r.can_start());
    r.click("Start");
    r.wait("This overwrites data unique to this device");
    r.shot("light-12-risky-review");
}

#[test]
fn write_ignores_a_double_click_on_start() {
    let mut r = rig(false, 0);
    let file = ap(&r);
    r.add(Slot::Ap, &file);
    r.app.get_by_label("Start").click();
    let start = Instant::now();
    while !r.has("Write 5 partitions") {
        assert!(start.elapsed() < Duration::from_secs(15));
        std::thread::sleep(Duration::from_millis(5));
        r.app.step();
    }
    let write = r.app.get_by_label("Write 5 partitions");
    assert!(write.accesskit_node().is_disabled());
}

#[test]
fn a_dropped_set_keeps_data_whatever_the_order() {
    for flip in [false, true] {
        let mut r = rig(false, 0);
        let mut files = vec![
            r.package("CSC_OXM_T220.tar", &[("omr.img", 100)]),
            r.package("HOME_CSC_OXM_T220.tar", &[("omr.img", 100)]),
            r.package("AP_T220.tar", &[("boot.img", 100)]),
            r.package("readme.txt", &[]),
        ];
        if flip {
            files.reverse();
        }
        let ctx = r.app.ctx.clone();
        r.app.state_mut().drop_files(&ctx, files);
        r.wait("HOME_CSC was chosen");
        r.wait("You'll review everything");
        assert!(r.has("Not used: readme.txt") && !r.has("Erase everything"));
        if flip {
            r.shot("light-13-drop-note");
        }
    }
}

#[test]
fn zip_files_and_single_images_lead_somewhere() {
    let mut r = rig(false, 0);
    let zip = r.dir.path().join("SM-T220_firmware.zip");
    fs::write(&zip, b"PK\x03\x04 and the rest").unwrap();
    let ctx = r.app.ctx.clone();
    r.app.state_mut().drop_files(&ctx, vec![zip]);
    r.wait("Unpack it first");
    let raw = r.dir.path().join("boot.img");
    fs::write(&raw, [1; 100]).unwrap();
    r.app.state_mut().choose(&ctx, Slot::Ap, raw);
    r.wait("Not checked");
    assert!(!r.can_start());
    r.click("Move to One partition");
    r.wait("Partition to write");
    r.wait("You'll review everything");
    r.shot("light-14-single-image");
    assert!(r.can_start());
}
