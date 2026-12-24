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
        android: 0,
        debugging: false,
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
    r.click("Options");
    r.shot(&format!("{theme}-1-options"));
    r.app.set_size(egui::vec2(560.0, 420.0));
    r.app.run_steps(3);
    r.shot(&format!("{theme}-1-options-small"));
    r.app.set_size(egui::vec2(680.0, 500.0));
    r.app.run_steps(3);
    r.click("Flash");
    r.devices.lock().unwrap().count = 1;
    let file = ap(&r);
    r.add(Slot::Ap, &file);
    let csc = r.package(
        "HOME_CSC_OXM_T220OXM8EXH2_MQB82274412_REV00.tar.md5",
        &[("omr.img", 2 * MB)],
    );
    r.add(Slot::Csc, &csc);
    r.wait("Ready to flash");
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
    r.click("Log");
    assert!(r.has("Writing super, 40.0 MiB") && r.has("Handshake"));
    r.shot(&format!("{theme}-4-log"));
    r.click("Flash");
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
    // The link beside Start brings the warning that is still open into view.
    r.click("Tick the erase warning to continue.");
    r.app.run_steps(20);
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
    r.click("Log");
    assert!(r.has("Handshake") && r.has("FAIL while writing boot"));
    r.shot("light-27-log");
    let problems = |r: &Rig| {
        let all = r.app.query_all_by_label_contains("Problems (");
        all.map(|n| n.rect().center()).next().unwrap()
    };
    let at = problems(&r);
    r.app.get_by_label_contains("Problems (").click();
    r.app.run_steps(3);
    assert!(!r.has("Handshake") && r.has("FAIL while writing boot"));
    assert_eq!(at.y, problems(&r).y);
    assert_eq!(at.y, r.app.get_by_label("Clear log").rect().center().y);
    r.shot("light-27-log-problems");
    r.click("Copy log");
    assert!(r.has("Copied"));
    r.click("Clear log");
    assert!(!r.has("FAIL while writing boot") && r.has("Each step appears here"));
    assert!(!r.has("Clear log") && !r.has("Problems ("));
    r.shot("light-27-log-empty");
    r.click("Flash");
    r.wait("What to do now");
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
    let broken = "Download it again";
    let ctx = r.app.ctx.clone();
    r.app.state_mut().drop_files(&ctx, vec![zip]);
    r.wait(broken);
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

#[test]
fn a_zip_fills_the_slots_and_the_device_is_asked() {
    let mut r = rig(false, 0);
    r.sim.lock().unwrap().info = Some(common::T220);
    let home = r.dir.path().join("home");
    let ctx = r.app.ctx.clone();
    r.app.state_mut().use_home(&ctx, home.clone());
    let read = |p: std::path::PathBuf| fs::read(p).unwrap();
    let zip = r.dir.path().join("SM-T220_firmware.zip");
    common::zip(
        &zip,
        &[
            (
                "AP_T220XXU7DWH1.tar",
                read(r.package("a.tar", &[("boot.img", 100)])),
                true,
            ),
            (
                "CSC_OXM_T220OXM7DWH1.tar",
                read(r.package("c.tar", &[("omr.img", 100)])),
                true,
            ),
            (
                "HOME_CSC_OXM_T220OXM7DWH1.tar",
                read(r.package("h.tar", &[("omr.img", 100)])),
                true,
            ),
        ],
    );
    r.app.state_mut().drop_files(&ctx, vec![zip]);
    r.wait("HOME_CSC was chosen");
    r.wait("You'll review everything");
    assert!(!r.has("Erase everything"));
    r.click("Device");
    r.click("Check the model again in Download Mode");
    r.click("Flash");
    r.click("Start");
    r.wait("This is a downgrade");
    r.shot("light-15-downgrade");
    r.click("Write 2 partitions");
    r.wait("PASS");
    let report = fs::read_dir(home.join("reports")).unwrap().next().unwrap();
    let text = fs::read_to_string(report.unwrap().path()).unwrap();
    assert!(text.contains("PASS") && text.contains("SM-T220") && text.contains("boot written in"));
}

#[test]
fn firmware_for_another_model_never_connects() {
    let mut r = rig(false, 0);
    r.sim.lock().unwrap().info = Some(common::T220);
    let file = r.package("AP_T225XXU8EXH2.tar", &[("boot.img", 100)]);
    r.add(Slot::Ap, &file);
    r.click("Device");
    r.click("Check the model again in Download Mode");
    r.click("Flash");
    r.click("Start");
    r.wait("but the device is a SM-T220");
    assert!(r.sim.lock().unwrap().total == 0);
}

#[test]
fn the_look_is_remembered() {
    let home = tempfile::tempdir().unwrap();
    let mut r = rig(true, 0);
    let ctx = r.app.ctx.clone();
    r.app.state_mut().use_home(&ctx, home.path().into());
    r.click("Options");
    r.app.state_mut().title_bar = odinrs::gui::TITLE_BAR;
    r.app.run_steps(3);
    r.click("Violet");
    r.click("Dark");
    r.shot("dark-16-violet");
    let saved = fs::read_to_string(home.path().join("settings.json")).unwrap();
    assert!(
        saved.contains("Violet") && saved.contains("Dark"),
        "{saved}"
    );
    let mut again = rig(false, 0);
    let ctx = again.app.ctx.clone();
    again.app.state_mut().use_home(&ctx, home.path().into());
    again.click("Options");
    assert!(ctx.global_style().visuals.dark_mode && again.has("Violet"));
}

#[test]
fn a_device_running_android_is_not_ready() {
    let mut r = rig(true, 0);
    *r.devices.lock().unwrap() = Devices {
        android: 1,
        ..Default::default()
    };
    let file = ap(&r);
    r.add(Slot::Ap, &file);
    r.wait("Put the device in Download Mode.");
    assert!(r.has("Device is on") && !r.has("Ready to flash"));
    assert!(!r.can_start());
    let tab = r.app.get_by_label("One partition").rect().center();
    r.app.event(egui::Event::PointerMoved(tab));
    r.app.run_steps(5);
    if let Some(dir) = std::env::var_os("SHOTS") {
        let image = r.app.render().unwrap();
        image
            .save(Path::new(&dir).join("dark-17-android-hover.png"))
            .unwrap();
    }
}

#[test]
fn a_running_device_can_be_restarted_from_the_app() {
    use odinrs::adb::Target;
    let mut r = rig(true, 0);
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    r.app.state_mut().adb = Some(odinrs::gui::Android {
        restart: Arc::new(move |t| {
            log.lock().unwrap().push(t);
            anyhow::ensure!(t != Target::Fastboot, "the device said no");
            Ok(())
        }),
        installed: Arc::new(|| Ok(("SM-S921B".into(), "S921BXXU1AWM9".into()))),
        partitions: Arc::new(|| {
            Ok([("boot", 3 << 20), ("efs", 8 << 20), ("super", 6 << 30)]
                .map(|(n, s)| (n.to_string(), s))
                .to_vec())
        }),
        back_up: Arc::new(|into, only, progress| {
            assert_eq!(only, ["boot", "efs"]);
            for done in 0..=100 {
                let go = progress(&odinrs::backup::Progress {
                    partition: "efs".into(),
                    done,
                    total: 100,
                });
                anyhow::ensure!(go, "stopped");
                std::thread::sleep(Duration::from_millis(15));
            }
            Ok(odinrs::backup::Backup {
                folder: into.into(),
                saved: vec![("efs".into(), 100), ("boot".into(), 100)],
                failed: vec![],
            })
        }),
    });
    r.click("Device");
    assert!(r.has("can only restart into Android") && !r.has("Recovery"));
    *r.devices.lock().unwrap() = Devices {
        android: 1,
        ..Default::default()
    };
    // Without USB debugging the buttons are there, but only explain themselves.
    r.wait("Turn on USB debugging to use these");
    let off = |r: &Rig, name: &str| r.app.get_by_label(name).accesskit_node().is_disabled();
    assert!(off(&r, "Recovery") && off(&r, "Enter Download Mode"));
    r.shot("dark-24-no-debugging");
    let button = r.app.get_by_label("Enter Download Mode").rect().center();
    r.app.event(egui::Event::PointerMoved(button));
    r.app.run_steps(60);
    assert!(r.has("USB debugging is off on the device"));
    if let Some(dir) = std::env::var_os("SHOTS") {
        let image = r.app.render().unwrap();
        image
            .save(Path::new(&dir).join("dark-24-tooltip.png"))
            .unwrap();
    }
    r.click("Back up");
    assert!(r.has("Turn on USB debugging first"));
    r.click("Device");
    r.devices.lock().unwrap().debugging = true;
    r.wait("Few Samsung devices have Fastboot");
    assert!(!off(&r, "Recovery") && !off(&r, "Enter Download Mode"));
    r.shot("dark-18-restart");
    r.app.set_size(egui::vec2(560.0, 420.0));
    r.app.run_steps(3);
    r.shot("dark-18-restart-small");
    let last = r.app.get_by_label("Android").rect();
    assert!(last.right() <= 540.0, "runs past the margin: {last:?}");
    r.app.get_by_label("Fill in from the device").scroll_to_me();
    r.app.run_steps(5);
    r.click("Fill in from the device");
    let start = Instant::now();
    while r.app.query_all_by_value("S921BXXU1AWM9").next().is_none() {
        assert!(start.elapsed() < Duration::from_secs(5), "never filled in");
        std::thread::sleep(Duration::from_millis(5));
        r.app.step();
    }
    r.app.set_size(egui::vec2(680.0, 500.0));
    r.app.run_steps(5);
    assert!(r.has("On, for SM-S921B"));
    r.shot("dark-19-your-device-filled");
    r.app.get_by_role(egui::accesskit::Role::TextInput).click();
    r.app.run_steps(3);
    r.app
        .key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    r.app.run_steps(3);
    r.shot("dark-26-selected");
    r.app.ctx.set_theme(egui::Theme::Light);
    r.app.run_steps(3);
    r.shot("light-26-selected");
    r.app.ctx.set_theme(egui::Theme::Dark);
    r.app.run_steps(3);
    r.app.set_size(egui::vec2(1600.0, 950.0));
    r.app.run_steps(5);
    r.shot("dark-25-large-device");
    r.click("Flash");
    r.shot("dark-25-large-flash");
    r.app.set_size(egui::vec2(560.0, 420.0));
    r.app.run_steps(5);
    r.click("Device");
    r.app.run_steps(5);
    let tick = r.app.get_by_label("On, for SM-S921B").rect();
    assert!(tick.right() <= 540.0, "runs past the margin: {tick:?}");
    r.app.set_size(egui::vec2(680.0, 500.0));
    r.app.run_steps(5);
    r.click("Back up");
    r.shot("dark-20-backup-intro");
    r.app.set_size(egui::vec2(680.0, 500.0));
    let ctx = r.app.ctx.clone();
    r.click("Choose what to copy");
    r.wait("What to back up");
    assert!(r.has("2 partitions, 12 MB"));
    r.shot("dark-20-backup-choose");
    r.click("Select all");
    assert!(r.has("3 partitions, 6.5 GB"));
    r.click("Android system");
    r.app.state_mut().back_up(&ctx, "somewhere".into());
    r.wait("Copying efs");
    assert!(
        !r.has("Enter Download Mode"),
        "a restart would break the copy"
    );
    r.click("Flash");
    assert!(r.has("Backing up") && !r.can_start());
    r.shot("dark-20-backup-elsewhere");
    // Closing the window asks first, and takes no for an answer.
    let root = egui::ViewportId::ROOT;
    let viewport = r.app.input_mut().viewports.entry(root).or_default();
    viewport.events.push(egui::ViewportEvent::Close);
    r.app.step();
    r.app.run_steps(2);
    assert!(r.has("Stop the backup and close?"));
    r.shot("dark-20-backup-close");
    r.click("Keep copying");
    r.click("Stop");
    assert!(r.has("Stop the backup? Finished"));
    r.click("Keep copying");
    r.shot("dark-20-backup");
    r.wait("2 partitions saved and verified");
    r.shot("dark-20-backup-done");
    r.click("Done");
    r.click("Device");
    r.click("Fastboot");
    r.wait("The device said no");
    // The same from any page, in the status line.
    r.click("Flash");
    r.click("Enter Download Mode");
    r.app.run_steps(5);
    let start = Instant::now();
    while asked.lock().unwrap().len() < 2 && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(*asked.lock().unwrap(), [Target::Fastboot, Target::Download]);
}

#[test]
fn a_backup_is_restored_in_one_go() {
    let mut r = rig(true, 0);
    let folder = r.dir.path().join("SM-T220_backup");
    fs::create_dir(&folder).unwrap();
    let mut sums = String::new();
    for (name, len) in [
        ("boot", 3 * MB),
        ("efs", 5000),
        ("preloader_a", 4000),
        ("recovery", 2 * MB),
        ("super", 9 * MB),
    ] {
        let data = vec![name.len() as u8; len];
        let sum: String = md5::Md5::digest(&data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        fs::write(folder.join(format!("{name}.img")), data).unwrap();
        sums += &format!("{sum}  {name}.img\n");
    }
    fs::write(folder.join("checksums.md5"), sums).unwrap();

    r.click("Restore");
    assert!(!r.can_start());
    r.shot("dark-21-restore-empty");
    r.app.state_mut().open_backup(folder.clone());
    r.app.run_steps(5);
    assert!(r.has("Can't be written over USB: preloader_a"));
    assert!(r.can_start(), "the usual set needs no warning");
    r.click("Show Boot and recovery");
    r.shot("dark-21-restore-open");
    r.click("Hide Boot and recovery");
    r.click("Device data");
    assert!(!r.can_start(), "device data needs consent");
    r.shot("dark-21-restore");
    r.app.set_size(egui::vec2(560.0, 420.0));
    r.app.run_steps(3);
    r.shot("dark-21-restore-small");
    r.app.set_size(egui::vec2(680.0, 500.0));
    r.app.run_steps(3);
    r.click("Device data");
    assert!(r.can_start());

    // A copy that changed on disk is caught before the device is involved.
    let good = fs::read(folder.join("boot.img")).unwrap();
    fs::write(folder.join("boot.img"), vec![9; 3 * MB]).unwrap();
    r.click("Start");
    r.wait("has changed since the backup was made");
    fs::write(folder.join("boot.img"), good).unwrap();
    r.click("Back to files");
    r.click("Start");
    r.wait("Write 3 partitions");
    r.click("Write 3 partitions");
    r.wait("PASS. All 3 partitions were written");
    let sim = r.sim.lock().unwrap();
    let sizes: Vec<_> = sim.flash.iter().map(|(id, d)| (*id, d.len())).collect();
    assert_eq!(sizes.len(), 3, "efs must stay untouched");
    for (id, len) in [(1, 3 * MB), (2, 9 * MB), (6, 2 * MB)] {
        assert!(sizes.contains(&(id, len)), "{sizes:?}");
    }
}

#[test]
fn download_mode_can_be_left_without_writing() {
    // Before connecting, and with the connection a review left open.
    for reviewed in [false, true] {
        let mut r = rig(true, 0);
        r.wait("Exit Download Mode");
        if reviewed {
            let file = ap(&r);
            r.add(Slot::Ap, &file);
            r.click("Start");
            r.wait("This is what will be written");
            r.click("Back");
        } else {
            r.shot("dark-22-exit");
        }
        r.click("Exit Download Mode");
        r.wait("Leaving Download Mode");
        let start = Instant::now();
        while !r.sim.lock().unwrap().rebooted {
            assert!(start.elapsed() < Duration::from_secs(5), "never restarted");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!r.has("Exit Download Mode") && !r.can_start());
        let sim = r.sim.lock().unwrap();
        assert!(sim.rebooted && sim.written.is_empty());
    }
}

#[test]
fn the_safety_notice_comes_first_until_it_is_turned_off() {
    let home = tempfile::tempdir().unwrap();
    let open = || {
        let mut r = rig(false, 0);
        let ctx = r.app.ctx.clone();
        r.app.state_mut().use_home(&ctx, home.path().into());
        r.app.state_mut().greet();
        r.app.run_steps(3);
        r
    };
    let mut r = open();
    assert!(r.has("Before you flash anything") && !r.has("Start"));
    r.shot("light-23-welcome");
    r.app.set_size(egui::vec2(560.0, 420.0));
    r.app.run_steps(3);
    r.shot("light-23-welcome-small");
    r.app.set_size(egui::vec2(680.0, 500.0));
    r.app.run_steps(3);
    r.click("I understand");
    assert!(r.has("Start"));
    let mut r = open();
    r.click("Don't show this again");
    r.click("I understand");
    let mut r = open();
    assert!(!r.has("Before you flash anything"), "it was turned off");
    r.click("Options");
    r.click("Read it again");
    assert!(r.has("Before you flash anything"));
}
