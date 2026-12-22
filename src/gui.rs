//! The desktop app: Odin's familiar layout, with one status band that says what
//! is going on and one review step before anything is written.

mod view;
mod widgets;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use eframe::egui;

use crate::firmware::{Checksum, Package, not_firmware};
use crate::job::{self, Command, Event, Job, Row};
use crate::plan::{Request, Slot, is_bootloader, is_device_data, is_user_data};
use crate::transport::{self, Kind, Transport};

pub type Connect = Arc<dyn Fn() -> Result<Box<dyn Transport>> + Send + Sync>;

/// What is plugged in right now, in Download Mode.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Devices {
    pub count: usize,
    pub port: Option<String>,
}

fn detect() -> Devices {
    let ports = transport::serial_ports();
    let usb = transport::usb_devices().map_or(0, |d| d.len());
    Devices {
        count: usb.max(ports.len()),
        port: ports.into_iter().next(),
    }
}

pub const SLOTS: [Slot; 5] = [Slot::Bl, Slot::Ap, Slot::Cp, Slot::Csc, Slot::UserData];

struct Choice {
    name: String,
    bytes: u64,
    on: bool,
}

enum Contents {
    Reading,
    /// A firmware package.
    Package {
        verified: bool,
        images: Vec<Choice>,
    },
    /// A single raw image.
    Raw {
        bytes: u64,
    },
    Bad(String),
}

/// What can't be undone. Each needs its own answer.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Risk {
    Bootloader,
    Wipe,
    DeviceData,
}

const RISKS: [Risk; 3] = [Risk::Bootloader, Risk::Wipe, Risk::DeviceData];

type Inspected = (Sender<(u64, Contents)>, Receiver<(u64, Contents)>);

struct Picked {
    path: PathBuf,
    ticket: u64,
    contents: Contents,
}

impl Picked {
    fn name(&self) -> String {
        self.path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }
    fn images(&self) -> &[Choice] {
        match &self.contents {
            Contents::Package { images, .. } => images,
            _ => &[],
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Full,
    Single,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Guide,
    Log,
    Options,
}

enum Stage {
    Setup,
    Working(&'static str),
    Review {
        rows: Vec<Row>,
        notes: Vec<String>,
    },
    Writing {
        rows: Vec<Row>,
        index: usize,
        done: u64,
        total: u64,
    },
    Pass {
        rows: Vec<Row>,
        restarting: bool,
        warning: Option<String>,
    },
    Stopped {
        error: String,
        connected: bool,
    },
    Broken {
        error: String,
        partition: String,
    },
}

pub struct App {
    connect: Connect,
    devices: Arc<Mutex<Devices>>,
    inspected: Inspected,
    tickets: u64,
    job: Option<Job>,
    stage: Stage,
    mode: Mode,
    /// The open side panel, if any.
    tab: Option<Tab>,
    slots: [Option<Picked>; 5],
    single: Option<Picked>,
    single_image: Option<String>,
    single_partition: String,
    /// The user's answers, by `Risk`.
    allowed: [bool; 3],
    /// Risks the device's own table revealed that the file names didn't.
    found: [bool; 3],
    /// Bring the unanswered warning into view.
    show_consent: bool,
    /// What happened to files that were dropped but not used.
    drop_note: Option<String>,
    /// Download Mode has been used up; the device must restart it.
    used_up: bool,
    /// The last write failed partway, and none has succeeded since.
    incomplete: bool,
    review_since: Option<f64>,
    restart: bool,
    model: String,
    log: Vec<String>,
}

pub fn run() -> eframe::Result {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon/icon-256.png"))
        .expect("the built-in icon is a valid PNG");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("OdinRS")
            .with_app_id("odinrs")
            .with_icon(icon)
            .with_inner_size([680.0, 500.0])
            .with_min_inner_size([560.0, 420.0]),
        ..Default::default()
    };
    eframe::run_native(
        "OdinRS",
        options,
        Box::new(|cc| {
            let devices = Arc::new(Mutex::new(Devices::default()));
            let (weak, ctx) = (Arc::downgrade(&devices), cc.egui_ctx.clone());
            std::thread::spawn(move || {
                while let Some(shared) = weak.upgrade() {
                    let now = detect();
                    let mut old = shared.lock().unwrap();
                    if *old != now {
                        *old = now;
                        ctx.request_repaint();
                    }
                    drop(old);
                    drop(shared);
                    std::thread::sleep(Duration::from_millis(800));
                }
            });
            let connect = Arc::new(|| transport::connect(Kind::Auto, None));
            Ok(Box::new(App::new(&cc.egui_ctx, connect, devices)))
        }),
    )
}

/// "HOME_CSC_..." belongs in the CSC slot, and so on.
fn slot_for(name: &str) -> Option<Slot> {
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

fn is_package(path: &Path) -> bool {
    let name = path.to_string_lossy().to_ascii_lowercase();
    name.ends_with(".tar") || name.ends_with(".md5")
}

fn stem(image: &str) -> &str {
    image.split('.').next().unwrap_or(image)
}

fn inspect(path: &Path) -> Contents {
    if let Some(why) = not_firmware(path) {
        return Contents::Bad(why);
    }
    if !is_package(path) {
        return match std::fs::metadata(path) {
            Ok(m) if m.len() > 0 => Contents::Raw { bytes: m.len() },
            Ok(_) => Contents::Bad("This file is empty.".into()),
            Err(e) => Contents::Bad(format!("Can't open this file: {e}")),
        };
    }
    match Package::open(path) {
        Ok(p) => Contents::Package {
            verified: p.checksum == Checksum::Verified,
            images: p
                .images
                .into_iter()
                .map(|i| Choice {
                    name: i.name,
                    bytes: i.size,
                    on: true,
                })
                .collect(),
        },
        Err(e) => Contents::Bad(format!("{e:#}").replace(&path.display().to_string(), "this file")),
    }
}

impl App {
    pub fn new(ctx: &egui::Context, connect: Connect, devices: Arc<Mutex<Devices>>) -> Self {
        widgets::install_style(ctx);
        Self {
            connect,
            devices,
            inspected: channel(),
            tickets: 0,
            job: None,
            stage: Stage::Setup,
            mode: Mode::Full,
            tab: None,
            slots: Default::default(),
            single: None,
            single_image: None,
            single_partition: String::new(),
            allowed: [false; 3],
            found: [false; 3],
            show_consent: false,
            drop_note: None,
            used_up: false,
            incomplete: false,
            review_since: None,
            restart: true,
            model: String::new(),
            log: Vec::new(),
        }
    }

    fn say(&mut self, line: impl Into<String>) {
        self.log.push(line.into());
    }

    fn devices(&self) -> Devices {
        self.devices.lock().unwrap().clone()
    }

    fn picked(&mut self, ctx: &egui::Context, path: PathBuf) -> Picked {
        self.tickets += 1;
        let ticket = self.tickets;
        // Checksums of multi-gigabyte files take a while.
        let (send, ctx, file) = (self.inspected.0.clone(), ctx.clone(), path.clone());
        std::thread::spawn(move || {
            let _ = send.send((ticket, inspect(&file)));
            ctx.request_repaint();
        });
        Picked {
            path,
            ticket,
            contents: Contents::Reading,
        }
    }

    /// A new selection needs new consent.
    fn selection_changed(&mut self) {
        self.allowed = [false; 3];
        self.found = [false; 3];
        self.drop_note = None;
    }

    pub fn choose(&mut self, ctx: &egui::Context, wanted: Slot, path: PathBuf) {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let slot = slot_for(&name).unwrap_or(wanted);
        if slot != wanted {
            self.say(format!(
                "{name} belongs in {}, so it was put there.",
                view::key(slot)
            ));
        }
        let picked = self.picked(ctx, path);
        if let Some(i) = SLOTS.iter().position(|s| *s == slot) {
            self.slots[i] = Some(picked);
        }
        self.selection_changed();
    }

    pub fn choose_single(&mut self, ctx: &egui::Context, path: PathBuf) {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        self.single_partition = stem(&name).to_string();
        self.single_image = None;
        self.single = Some(self.picked(ctx, path));
        self.selection_changed();
    }

    /// Dropped files find their own place.
    pub fn drop_files(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        let name = |p: &Path| {
            p.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        };
        if let [path] = paths.as_slice() {
            if let Some(why) = not_firmware(path) {
                self.drop_note = Some(format!("{}: {why}.", name(path)));
                return;
            }
            if self.mode == Mode::Single || slot_for(&name(path)).is_none() {
                self.mode = Mode::Single;
                self.choose_single(ctx, path.clone());
                return;
            }
        }
        let is_home = |p: &Path| name(p).to_ascii_uppercase().starts_with("HOME_CSC");
        let has_home = paths.iter().any(|p| is_home(p));
        let (mut used, mut ignored, mut notes) = (Vec::new(), Vec::new(), Vec::new());
        for path in paths {
            match slot_for(&name(&path)) {
                // Never let the order of the files decide whether data is erased.
                Some(Slot::Csc) if has_home && !is_home(&path) => notes.push(
                    "Both CSC files were dropped. HOME_CSC was chosen because it keeps your data."
                        .to_string(),
                ),
                Some(slot) if !used.contains(&slot) => {
                    used.push(slot);
                    self.mode = Mode::Full;
                    self.choose(ctx, slot, path);
                }
                _ => ignored.push(name(&path)),
            }
        }
        if !ignored.is_empty() {
            notes.push(format!("Not used: {}.", ignored.join(", ")));
        }
        if !notes.is_empty() {
            let note = notes.join(" ");
            self.say(note.clone());
            self.drop_note = Some(note);
        }
    }

    /// Names of everything currently selected, with the slot it comes from.
    fn selected(&self) -> Vec<(Slot, String)> {
        match self.mode {
            Mode::Full => SLOTS
                .iter()
                .zip(&self.slots)
                .filter_map(|(s, p)| p.as_ref().map(|p| (*s, p)))
                .flat_map(|(s, p)| {
                    p.images()
                        .iter()
                        .filter(|i| i.on)
                        .map(move |i| (s, i.name.clone()))
                })
                .collect(),
            Mode::Single => {
                let Some(p) = &self.single else { return vec![] };
                let slot = slot_for(&p.name()).unwrap_or(Slot::Ap);
                match &p.contents {
                    Contents::Raw { .. } => vec![(Slot::Direct, self.single_partition.clone())],
                    _ => self
                        .single_image
                        .iter()
                        .map(|i| (slot, i.clone()))
                        .collect(),
                }
            }
        }
    }

    fn has_risk(&self, risk: Risk) -> bool {
        let any = |test: &dyn Fn(Slot, &str) -> bool| {
            self.selected().iter().any(|(s, i)| test(*s, stem(i)))
        };
        self.found[risk as usize]
            || match risk {
                Risk::Bootloader => any(&|s, i| s == Slot::Bl || is_bootloader(i)),
                Risk::Wipe => {
                    let plain_csc = self.mode == Mode::Full
                        && self.slots[3]
                            .as_ref()
                            .is_some_and(|p| p.name().to_ascii_uppercase().starts_with("CSC_"));
                    plain_csc || any(&|s, i| s == Slot::UserData || is_user_data(i))
                }
                Risk::DeviceData => any(&|_, i| is_device_data(i)),
            }
    }

    fn risks(&self) -> Vec<Risk> {
        RISKS.into_iter().filter(|r| self.has_risk(*r)).collect()
    }

    /// The first warning still waiting for an answer.
    fn unanswered(&self) -> Option<Risk> {
        self.risks()
            .into_iter()
            .find(|r| !self.allowed[*r as usize])
    }

    /// Why Start can't be pressed yet.
    fn blocker(&self) -> Option<&'static str> {
        let files: Vec<&Picked> = match self.mode {
            Mode::Full => self.slots.iter().flatten().collect(),
            Mode::Single => self.single.iter().collect(),
        };
        let devices = self.devices().count;
        if files.is_empty() {
            Some("Choose a file to begin.")
        } else if files.iter().any(|f| matches!(f.contents, Contents::Bad(_))) {
            Some("Remove the file that can't be used.")
        } else if files
            .iter()
            .any(|f| matches!(f.contents, Contents::Reading))
        {
            Some("Checking the files...")
        } else if self.mode == Mode::Full
            && files
                .iter()
                .any(|f| matches!(f.contents, Contents::Raw { .. }))
        {
            Some("Move the single image to One partition.")
        } else if self.selected().iter().all(|(_, n)| n.trim().is_empty()) {
            Some(if self.mode == Mode::Full {
                "Tick at least one image."
            } else {
                "Choose the partition to restore."
            })
        } else if let Some(risk) = self.unanswered() {
            Some(match risk {
                Risk::Bootloader => "Tick the bootloader warning to continue.",
                Risk::Wipe => "Tick the erase warning to continue.",
                Risk::DeviceData => "Tick the device data warning to continue.",
            })
        } else if devices == 0 {
            Some("Connect a device in Download Mode.")
        } else if devices > 1 {
            Some("Connect only one device.")
        } else if self.used_up {
            Some("Restart Download Mode first.")
        } else {
            None
        }
    }

    fn request(&self) -> Request {
        let mut r = Request {
            allow_bootloader: self.allowed[Risk::Bootloader as usize],
            allow_wipe: self.allowed[Risk::Wipe as usize],
            allow_device_data: self.allowed[Risk::DeviceData as usize],
            model: Some(self.model.trim().to_string()).filter(|m| !m.is_empty()),
            ..Default::default()
        };
        match self.mode {
            Mode::Full => {
                for (slot, p) in SLOTS.iter().zip(&self.slots) {
                    let Some(p) = p else { continue };
                    r.packages.push((*slot, p.path.clone()));
                    r.skip.extend(
                        p.images()
                            .iter()
                            .filter(|i| !i.on)
                            .map(|i| (*slot, i.name.clone())),
                    );
                }
            }
            Mode::Single => {
                if let Some(p) = &self.single {
                    if matches!(p.contents, Contents::Raw { .. }) {
                        r.direct
                            .push((self.single_partition.trim().into(), p.path.clone()));
                    } else {
                        r.packages
                            .push((slot_for(&p.name()).unwrap_or(Slot::Ap), p.path.clone()));
                        r.pick = self.single_image.clone();
                    }
                }
            }
        }
        r
    }

    fn start(&mut self, ctx: &egui::Context) {
        let request = Box::new(self.request());
        // Reuse the open connection if there is one.
        let job = self.job.get_or_insert_with(|| {
            let (connect, ctx) = (self.connect.clone(), ctx.clone());
            job::spawn(move || connect(), move || ctx.request_repaint())
        });
        let _ = job.commands.send(Command::Prepare(request));
        self.stage = Stage::Working("Checking files");
    }

    fn write(&mut self) {
        if let (Some(job), Stage::Review { rows, .. }) = (&self.job, &mut self.stage) {
            let rows = std::mem::take(rows);
            let _ = job.commands.send(Command::Write {
                restart: self.restart,
            });
            let total = rows.iter().map(|r| r.bytes).sum();
            self.stage = Stage::Writing {
                rows,
                index: 0,
                done: 0,
                total,
            };
        }
    }

    fn reset(&mut self) {
        self.slots = Default::default();
        self.single = None;
        self.single_image = None;
        self.single_partition.clear();
        self.stage = Stage::Setup;
        self.selection_changed();
    }

    fn on_event(&mut self, event: Event) {
        match event {
            Event::CheckingFiles => {
                self.say("Checking files...");
                self.stage = Stage::Working("Checking files");
            }
            Event::ReadingDevice => {
                self.say("Reading the device's partition table...");
                self.stage = Stage::Working("Reading the device");
            }
            Event::Review { rows, notes } => {
                self.say(format!(
                    "Ready: {}. Nothing written yet.",
                    view::partitions(rows.len())
                ));
                for n in &notes {
                    self.say(format!("Note: {n}"));
                }
                self.review_since = None;
                self.stage = Stage::Review { rows, notes };
            }
            Event::Progress { index, done, total } => {
                let mut line = None;
                if let Stage::Writing {
                    rows,
                    index: i,
                    done: d,
                    total: t,
                } = &mut self.stage
                {
                    if (index != *i || self.log.last().is_none_or(|l| !l.starts_with("Writing")))
                        && let Some(r) = rows.get(index)
                    {
                        line = Some(format!("Writing {}...", r.partition));
                    }
                    (*i, *d, *t) = (index, done, total);
                }
                if let Some(l) = line {
                    self.say(l);
                }
            }
            Event::Finished {
                restarting,
                warning,
            } => {
                self.job = None;
                self.used_up = !restarting;
                self.incomplete = false;
                self.say("PASS: everything was written.");
                if let Stage::Writing { rows, .. } = &mut self.stage {
                    let rows = std::mem::take(rows);
                    self.stage = Stage::Pass {
                        rows,
                        restarting,
                        warning,
                    };
                }
            }
            Event::Stopped { error, connected } => {
                if !connected {
                    self.job = None;
                    self.used_up = true;
                }
                // The device's table can show a risk that the file names hide.
                for (risk, option) in RISKS.into_iter().zip([
                    "--allow-bootloader",
                    "--allow-wipe",
                    "--allow-device-data",
                ]) {
                    self.found[risk as usize] |= error.contains(option);
                }
                let error = view::plain(&error);
                self.say(format!("Stopped, nothing written: {error}"));
                self.stage = Stage::Stopped { error, connected };
            }
            Event::Broken { error, partition } => {
                self.job = None;
                self.used_up = true;
                self.incomplete = true;
                self.say(format!("FAIL while writing {partition}: {error}"));
                self.stage = Stage::Broken { error, partition };
            }
        }
    }

    fn update(&mut self, ctx: &egui::Context) {
        while let Ok((ticket, contents)) = self.inspected.1.try_recv() {
            let mut all = self.slots.iter_mut().chain([&mut self.single]).flatten();
            if let Some(p) = all.find(|p| p.ticket == ticket) {
                p.contents = contents;
            }
        }
        while let Some(event) = self.job.as_ref().and_then(|j| j.events.try_recv().ok()) {
            self.on_event(event);
        }
        // An unplugged device takes its open connection with it.
        let idle = matches!(
            self.stage,
            Stage::Setup | Stage::Stopped { .. } | Stage::Review { .. }
        );
        if self.devices().count == 0 {
            self.used_up = false;
        }
        if idle && self.job.is_some() && self.devices().count == 0 {
            self.job = None;
            self.say("The device was disconnected.");
            if matches!(self.stage, Stage::Review { .. }) {
                self.stage = Stage::Setup;
            }
        }
        if matches!(self.stage, Stage::Writing { .. })
            && ctx.input(|i| i.viewport().close_requested())
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.say(
                "Can't close while writing. Closing now could leave the device unable to start.",
            );
            self.tab = Some(Tab::Log);
        }
        if matches!(self.stage, Stage::Setup) {
            let dropped: Vec<PathBuf> = ctx.input(|i| {
                i.raw
                    .dropped_files
                    .iter()
                    .map(|f| f.path().to_path_buf())
                    .collect()
            });
            if !dropped.is_empty() {
                self.drop_files(ctx, dropped);
            }
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.update(ctx);
    }
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        self.draw(ui);
    }
}
