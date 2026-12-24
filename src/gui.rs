//! The desktop app: Odin's familiar layout, with one status band that says what
//! is going on and one review step before anything is written.

mod view;
mod widgets;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use eframe::egui;

use crate::adb::{self, Target};
use crate::archive::{self, Unpacked};
use crate::backup::{self, Backup, Group, Progress, Saved};
use crate::firmware::{Checksum, Input, Package, not_firmware};
use crate::job::{self, Command, Event, Job, Row};
use crate::plan::{Request, Slot, is_bootloader, is_device_data, is_user_data, slot_for};
use crate::report;
use crate::transport::{self, Kind, Transport};

/// What can be asked of a device running Android.
#[derive(Clone)]
pub struct Android {
    pub restart: Arc<dyn Fn(Target) -> Result<()> + Send + Sync>,
    /// Model and installed build.
    pub installed: Arc<dyn Fn() -> Result<(String, String)> + Send + Sync>,
    /// Names and sizes of what can be backed up.
    pub partitions: Arc<dyn Fn() -> Sizes + Send + Sync>,
    /// Copies the named partitions into a new folder inside the given one.
    pub back_up: Arc<BackUp>,
}
type Sizes = Result<Vec<(String, u64)>>;
type BackUp =
    dyn Fn(&Path, &[String], &mut dyn FnMut(&Progress) -> bool) -> Result<Backup> + Send + Sync;

enum BackupNews {
    Progress(Progress),
    Done(Result<Backup>),
}

/// The backup row. Dropping `Running` stops the copy.
enum BackupState {
    Idle,
    Listing(Receiver<Sizes>),
    /// Waiting for the person to choose what to copy.
    Choosing(Vec<Choice>),
    Running(Receiver<BackupNews>, Option<Progress>),
    Saved(PathBuf, usize),
    Failed(String),
}
type Installed = Receiver<Result<(String, String)>>;
pub type Connect = Arc<dyn Fn() -> Result<Box<dyn Transport>> + Send + Sync>;

/// What is plugged in right now. The count is of devices in Download Mode.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Devices {
    pub count: usize,
    pub port: Option<String>,
    /// Connected but switched on normally.
    pub android: usize,
    /// Those have USB debugging on, so adb can reach them.
    pub debugging: bool,
}

fn detect() -> Devices {
    let ports = transport::serial_ports();
    let (android, debugging) = transport::android_state();
    let usb = transport::usb_devices().map_or(0, |d| d.len());
    Devices {
        count: usb.max(ports.len()),
        port: ports.into_iter().next(),
        android,
        debugging,
    }
}

const THEMES: [(egui::ThemePreference, &str); 3] = [
    (egui::ThemePreference::System, "System"),
    (egui::ThemePreference::Light, "Light"),
    (egui::ThemePreference::Dark, "Dark"),
];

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

enum Zip {
    Progress(String, u64),
    Done(Result<Unpacked>),
}

/// A firmware download being unpacked. Dropping it stops the work.
struct Unpacking {
    news: Receiver<Zip>,
    name: String,
    percent: u64,
}

struct Picked {
    input: Input,
    ticket: u64,
    contents: Contents,
}

impl Picked {
    fn name(&self) -> String {
        self.input.name()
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
    Restore,
}

/// One job each.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Flash,
    Backup,
    Restore,
    Device,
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

/// An opened backup folder.
struct Restore {
    folder: PathBuf,
    parts: Vec<Choice>,
    saved: Vec<Saved>,
    /// Copies that Download Mode can't write.
    left_out: Vec<String>,
}

/// What to do once the person confirms that the backup may stop.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ask {
    Stop,
    Close,
}

pub struct App {
    /// The safety notice is open, in place of everything else.
    welcome: bool,
    skip_welcome: bool,
    asking: Option<Ask>,
    connect: Connect,
    devices: Arc<Mutex<Devices>>,
    inspected: Inspected,
    tickets: u64,
    job: Option<Job>,
    stage: Stage,
    mode: Mode,
    page: Page,
    slots: [Option<Picked>; 5],
    single: Option<Picked>,
    restore: Option<Restore>,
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
    /// What came of restarting the device. Gone once the connection changes.
    device_note: Option<String>,
    seen: Devices,
    /// Waiting for the device to leave Download Mode.
    leaving: bool,
    /// Download Mode has been used up; the device must restart it.
    used_up: bool,
    /// The last write failed partway, and none has succeeded since.
    incomplete: bool,
    review_since: Option<f64>,
    restart: bool,
    current_build: String,
    ask_device: bool,
    unpacking: Option<Unpacking>,
    /// None without adb.
    pub adb: Option<Android>,
    backup: BackupState,
    reading: Option<Installed>,
    read_failed: Option<String>,
    restarting: Option<(Target, Receiver<Result<()>>)>,
    /// Room to leave for the window buttons, where they sit on the content.
    pub title_bar: f32,
    /// Where reports and settings are kept. None keeps neither.
    home: Option<PathBuf>,
    opened: Instant,
    log: Vec<Entry>,
    /// The log shows only warnings and errors.
    only_problems: bool,
    copied: Option<Instant>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Level {
    Step,
    Done,
    Warning,
    Error,
}

struct Entry {
    /// Seconds since the app opened.
    at: f64,
    level: Level,
    text: String,
}

impl Entry {
    fn problem(&self) -> bool {
        matches!(self.level, Level::Warning | Level::Error)
    }
}

/// Height of the macOS title bar. The header's own margin adds to it.
pub const TITLE_BAR: f32 = 26.0;

pub fn run() -> eframe::Result {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon/icon-256.png"))
        .expect("the built-in icon is a valid PNG");
    // On macOS the content runs up behind the window buttons, so the title bar has
    // the app's own ground. Elsewhere the system draws it in the chosen theme.
    let top = if cfg!(target_os = "macos") {
        TITLE_BAR
    } else {
        0.0
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false)
            .with_title("OdinRS")
            .with_app_id("odinrs")
            .with_icon(icon)
            .with_inner_size([760.0, 560.0 + top])
            .with_min_inner_size([760.0, 560.0 + top]),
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
            let mut app = App::new(&cc.egui_ctx, connect, devices);
            app.title_bar = top;
            if adb::find().is_some() {
                app.adb = Some(Android {
                    restart: Arc::new(adb::restart),
                    installed: Arc::new(adb::installed),
                    partitions: Arc::new(adb::partitions),
                    back_up: Arc::new(|into, only, progress| {
                        adb::back_up(into, only, false, progress)
                    }),
                });
            }
            if let Some(home) = report::home() {
                app.use_home(&cc.egui_ctx, home);
            }
            app.greet();
            #[cfg(target_os = "macos")]
            menu(&cc.egui_ctx);
            Ok(Box::new(app))
        }),
    )
}

/// The usual macOS menu, except that Quit asks the window to close. The one it
/// replaces ends the app at once, even while a device is being written.
#[cfg(target_os = "macos")]
fn menu(ctx: &egui::Context) {
    use muda::accelerator::{Accelerator, Code, Modifiers};
    use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem as Usual, Submenu};
    let key = Accelerator::new(Modifiers::META, Code::KeyQ);
    let quit = MenuItem::new("Quit OdinRS", true, Some(key));
    let built = Submenu::with_items(
        "OdinRS",
        true,
        &[
            &Usual::about(None, None),
            &Usual::separator(),
            &Usual::hide(None),
            &Usual::hide_others(None),
            &Usual::show_all(None),
            &Usual::separator(),
            &quit,
        ],
    )
    .and_then(|app| Menu::with_items(&[&app]));
    let Ok(menu) = built else { return };
    let (ctx, id) = (ctx.clone(), quit.id().clone());
    MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
        if e.id == id {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            ctx.request_repaint();
        }
    })));
    menu.init_for_nsapp();
    // It has to live as long as the app.
    std::mem::forget(menu);
}

fn is_package(path: &Path) -> bool {
    let name = path.to_string_lossy().to_ascii_lowercase();
    name.ends_with(".tar") || name.ends_with(".md5")
}

fn stem(image: &str) -> &str {
    image.split('.').next().unwrap_or(image)
}

fn inspect(input: &Input) -> Contents {
    let path = input.path.as_path();
    if input.unpacked.is_none()
        && let Some(why) = not_firmware(path)
    {
        return Contents::Bad(why);
    }
    if !is_package(path) {
        return match std::fs::metadata(path) {
            Ok(m) if m.len() > 0 => Contents::Raw { bytes: m.len() },
            Ok(_) => Contents::Bad("This file is empty.".into()),
            Err(e) => Contents::Bad(format!("Can't open this file: {e}")),
        };
    }
    match Package::read(input) {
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
            welcome: false,
            skip_welcome: false,
            asking: None,
            connect,
            devices,
            inspected: channel(),
            tickets: 0,
            job: None,
            stage: Stage::Setup,
            mode: Mode::Full,
            page: Page::Flash,
            slots: Default::default(),
            single: None,
            restore: None,
            single_image: None,
            single_partition: String::new(),
            allowed: [false; 3],
            found: [false; 3],
            show_consent: false,
            drop_note: None,
            device_note: None,
            seen: Devices::default(),
            leaving: false,
            used_up: false,
            incomplete: false,
            review_since: None,
            restart: true,
            current_build: String::new(),
            ask_device: false,
            unpacking: None,
            adb: None,
            backup: BackupState::Idle,
            reading: None,
            read_failed: None,
            restarting: None,
            title_bar: 0.0,
            home: None,
            opened: Instant::now(),
            log: Vec::new(),
            only_problems: false,
            copied: None,
        }
    }

    fn say(&mut self, text: impl Into<String>) {
        self.record(Level::Step, text);
    }

    fn warn(&mut self, text: impl Into<String>) {
        self.record(Level::Warning, text);
    }

    fn fail(&mut self, text: impl Into<String>) {
        self.record(Level::Error, text);
    }

    fn record(&mut self, level: Level, text: impl Into<String>) {
        self.log.push(Entry {
            at: self.opened.elapsed().as_secs_f64(),
            level,
            text: text.into(),
        });
    }

    /// Keep reports and settings in this folder, and load the settings.
    pub fn use_home(&mut self, ctx: &egui::Context, home: PathBuf) {
        let saved: serde_json::Value = std::fs::read(home.join("settings.json"))
            .ok()
            .and_then(|s| serde_json::from_slice(&s).ok())
            .unwrap_or_default();
        self.home = Some(home);
        self.skip_welcome = saved["skip_welcome"] == true;
        for (theme, name) in THEMES {
            if saved["theme"] == name {
                ctx.set_theme(theme);
            }
        }
        for accent in widgets::Accent::ALL {
            if saved["accent"] == accent.name() {
                widgets::set_accent(ctx, accent);
            }
        }
    }

    fn save_look(&mut self, ctx: &egui::Context) {
        let Some(home) = &self.home else { return };
        let theme = ctx.options(|o| o.theme_preference);
        let theme = THEMES.iter().find(|t| t.0 == theme).map(|t| t.1);
        let look = serde_json::json!({"theme": theme, "accent": widgets::accent(ctx).name(),
                                     "skip_welcome": self.skip_welcome});
        let saved = std::fs::create_dir_all(home)
            .and_then(|()| std::fs::write(home.join("settings.json"), look.to_string()));
        if let Err(e) = saved {
            self.fail(format!("Settings couldn't be saved: {e}"));
        }
    }

    /// Shows the safety notice, unless the person has turned it off.
    pub fn greet(&mut self) {
        self.welcome = !self.skip_welcome;
    }

    fn devices(&self) -> Devices {
        self.devices.lock().unwrap().clone()
    }

    fn picked(&mut self, ctx: &egui::Context, input: Input) -> Picked {
        self.tickets += 1;
        let ticket = self.tickets;
        // Checksums of multi-gigabyte files take a while.
        let (send, ctx, file) = (self.inspected.0.clone(), ctx.clone(), input.clone());
        std::thread::spawn(move || {
            let _ = send.send((ticket, inspect(&file)));
            ctx.request_repaint();
        });
        Picked {
            input,
            ticket,
            contents: Contents::Reading,
        }
    }

    /// Where the current job is shown.
    fn job_page(&self) -> Page {
        if self.mode == Mode::Restore {
            Page::Restore
        } else {
            Page::Flash
        }
    }

    fn set_mode(&mut self, mode: Mode) {
        if self.mode != mode {
            self.mode = mode;
            self.selection_changed();
        }
        self.page = self.job_page();
    }

    fn open(&mut self, page: Page) {
        match page {
            Page::Flash if self.mode == Mode::Restore => {
                let only_single = self.single.is_some() && self.slots.iter().all(Option::is_none);
                self.set_mode(if only_single {
                    Mode::Single
                } else {
                    Mode::Full
                });
            }
            Page::Restore => self.set_mode(Mode::Restore),
            _ => self.page = page,
        }
    }

    /// A new selection needs new consent.
    fn selection_changed(&mut self) {
        self.allowed = [false; 3];
        self.found = [false; 3];
        self.drop_note = None;
    }

    /// Unpacks a firmware download in the background, then fills the slots.
    fn open_zip(&mut self, ctx: &egui::Context, path: PathBuf) {
        let (send, news) = channel();
        let ctx = ctx.clone();
        let name = Input::from(path.clone()).name();
        self.drop_note = None;
        self.set_mode(if self.mode == Mode::Single {
            Mode::Single
        } else {
            Mode::Full
        });
        self.say(format!("Opening {name}"));
        std::thread::spawn(move || {
            let mut shown = (String::new(), u64::MAX);
            let done = archive::unpack(&path, &[], &mut |file, done, total| {
                let now = (file.to_string(), done * 100 / total.max(1));
                if now == shown {
                    return true;
                }
                shown = now.clone();
                let listening = send.send(Zip::Progress(now.0, now.1)).is_ok();
                ctx.request_repaint();
                listening
            });
            let _ = send.send(Zip::Done(done));
            ctx.request_repaint();
        });
        self.unpacking = Some(Unpacking {
            news,
            name,
            percent: 0,
        });
    }

    fn unzipped(&mut self, ctx: &egui::Context, done: Result<Unpacked>) {
        self.unpacking = None;
        let Unpacked {
            packages,
            mut notes,
        } = match done {
            Ok(u) => u,
            Err(e) => {
                let why = view::plain(&format!("{e:#}"));
                self.fail(why.clone());
                self.drop_note = Some(why);
                return;
            }
        };
        if self.mode == Mode::Single {
            // Most single images come from AP.
            let mut packages = packages;
            let at = packages.iter().position(|(s, _)| *s == Slot::Ap);
            let (_, input) = packages.swap_remove(at.unwrap_or(0));
            notes = vec![format!("{} was taken from the zip", input.name())];
            self.choose_single(ctx, input);
        } else {
            // One download is one set: nothing from an earlier one may stay.
            self.slots = Default::default();
            for (slot, input) in packages {
                self.choose(ctx, slot, input);
            }
        }
        if !notes.is_empty() {
            let note = view::plain(&notes.join(". "));
            self.say(note.clone());
            self.drop_note = Some(note);
        }
    }

    pub fn choose(&mut self, ctx: &egui::Context, wanted: Slot, input: impl Into<Input>) {
        let input = input.into();
        if input.unpacked.is_none() && archive::is_zip(&input.path) {
            self.open_zip(ctx, input.path);
            return;
        }
        let name = input.name();
        let slot = slot_for(&name).unwrap_or(wanted);
        if slot != wanted {
            self.say(format!(
                "{name} belongs in {}, so it was put there.",
                view::key(slot)
            ));
        }
        let picked = self.picked(ctx, input);
        if let Some(i) = SLOTS.iter().position(|s| *s == slot) {
            self.slots[i] = Some(picked);
        }
        self.selection_changed();
    }

    pub fn choose_single(&mut self, ctx: &egui::Context, input: impl Into<Input>) {
        let input = input.into();
        if input.unpacked.is_none() && archive::is_zip(&input.path) {
            self.open_zip(ctx, input.path);
            return;
        }
        let name = input.name();
        self.single_partition = stem(&name).to_string();
        self.single_image = None;
        self.single = Some(self.picked(ctx, input));
        self.selection_changed();
    }

    pub fn open_backup(&mut self, folder: PathBuf) {
        self.set_mode(Mode::Restore);
        self.restore = None;
        self.selection_changed();
        match backup::open(&folder) {
            Ok(all) => {
                let (saved, rest): (Vec<_>, Vec<_>) = all.into_iter().partition(Saved::restorable);
                self.say(format!("Backup opened: {}", view::partitions(saved.len())));
                self.restore = Some(Restore {
                    folder,
                    parts: saved
                        .iter()
                        .map(|s| Choice {
                            name: s.partition.clone(),
                            bytes: s.bytes,
                            on: Group::of(&s.partition).usual(),
                        })
                        .collect(),
                    saved,
                    left_out: rest.into_iter().map(|s| s.partition).collect(),
                });
            }
            Err(e) => {
                let why = view::plain(&format!("{e:#}"));
                self.fail(why.clone());
                self.drop_note = Some(why);
            }
        }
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
            if path.is_dir() {
                self.open_backup(path.clone());
                return;
            }
            if archive::is_zip(path) {
                self.open_zip(ctx, path.clone());
                return;
            }
            if let Some(why) = not_firmware(path) {
                self.drop_note = Some(format!("{}: {why}.", name(path)));
                return;
            }
            if self.mode == Mode::Single || slot_for(&name(path)).is_none() {
                self.set_mode(Mode::Single);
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
                    self.set_mode(Mode::Full);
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
            self.warn(note.clone());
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
            Mode::Restore => self
                .restore
                .iter()
                .flat_map(|r| &r.parts)
                .filter(|p| p.on)
                .map(|p| (Slot::Direct, p.name.clone()))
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
            Mode::Restore => Vec::new(),
        };
        let devices = self.devices().count;
        if self.leaving {
            Some("Restarting the device...")
        } else if self.unpacking.is_some() {
            Some("Unpacking the firmware...")
        } else if matches!(self.backup, BackupState::Running(..)) {
            Some("Wait for the backup to finish.")
        } else if self.mode == Mode::Restore && self.restore.is_none() {
            Some("Choose a backup to begin.")
        } else if self.mode != Mode::Restore && files.is_empty() {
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
            Some(match self.mode {
                Mode::Full => "Tick at least one image.",
                Mode::Single => "Choose the partition to write.",
                Mode::Restore => "Tick at least one partition.",
            })
        } else if let Some(risk) = self.unanswered() {
            Some(match risk {
                Risk::Bootloader => "Tick the bootloader warning to continue.",
                Risk::Wipe => "Tick the erase warning to continue.",
                Risk::DeviceData => "Tick the device data warning to continue.",
            })
        } else if devices == 0 && self.devices().android > 0 {
            Some("Put the device in Download Mode.")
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
            current_build: Some(self.current_build.trim().to_string()).filter(|b| !b.is_empty()),
            ask_device: self.ask_device,
            ..Default::default()
        };
        match self.mode {
            Mode::Full => {
                for (slot, p) in SLOTS.iter().zip(&self.slots) {
                    let Some(p) = p else { continue };
                    r.packages.push((*slot, p.input.clone()));
                    r.skip.extend(
                        p.images()
                            .iter()
                            .filter(|i| !i.on)
                            .map(|i| (*slot, i.name.clone())),
                    );
                }
            }
            Mode::Restore => {
                if let Some(b) = &self.restore {
                    let on = |s: &&Saved| b.parts.iter().any(|p| p.on && p.name == s.partition);
                    r.restore(b.saved.iter().filter(on));
                }
            }
            Mode::Single => {
                if let Some(p) = &self.single {
                    if matches!(p.contents, Contents::Raw { .. }) {
                        r.direct
                            .push((self.single_partition.trim().into(), p.input.path.clone()));
                    } else {
                        r.packages
                            .push((slot_for(&p.name()).unwrap_or(Slot::Ap), p.input.clone()));
                        r.pick = self.single_image.clone();
                    }
                }
            }
        }
        r
    }

    /// Fills in the model and build from the connected device.
    fn read_installed(&mut self, ctx: &egui::Context) {
        let Some(Android { installed, .. }) = self.adb.clone() else {
            return;
        };
        let (send, news) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = send.send(installed());
            ctx.request_repaint();
        });
        self.read_failed = None;
        self.reading = Some(news);
    }

    /// Asks the device what there is to back up, so the person can choose.
    pub fn list_partitions(&mut self, ctx: &egui::Context) {
        let Some(Android { partitions, .. }) = self.adb.clone() else {
            return;
        };
        let (send, news) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = send.send(partitions());
            ctx.request_repaint();
        });
        self.backup = BackupState::Listing(news);
    }

    /// Copies what is ticked.
    pub fn back_up(&mut self, ctx: &egui::Context, into: PathBuf) {
        let BackupState::Choosing(parts) = &self.backup else {
            return;
        };
        let only: Vec<String> = parts
            .iter()
            .filter(|p| p.on)
            .map(|p| p.name.clone())
            .collect();
        // An empty list would mean the usual set.
        if only.is_empty() {
            return;
        }
        let Some(Android { back_up, .. }) = self.adb.clone() else {
            return;
        };
        let (send, news) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut shown = (String::new(), u64::MAX);
            let done = back_up(&into, &only, &mut |p| {
                let now = (p.partition.clone(), p.done * 1000 / p.total.max(1));
                if now == shown {
                    return true;
                }
                shown = now;
                ctx.request_repaint();
                send.send(BackupNews::Progress(p.clone())).is_ok()
            });
            let _ = send.send(BackupNews::Done(done));
            ctx.request_repaint();
        });
        self.say("Backing up partitions");
        self.backup = BackupState::Running(news, None);
    }

    fn on_backup(&mut self, news: BackupNews) {
        match news {
            BackupNews::Progress(p) => {
                let mut name = None;
                if let BackupState::Running(_, last) = &mut self.backup {
                    if last.as_ref().is_none_or(|l| l.partition != p.partition) {
                        name = Some(p.partition.clone());
                    }
                    *last = Some(p);
                }
                if let Some(name) = name {
                    self.say(format!("Copying {name}"));
                }
            }
            BackupNews::Done(Ok(b)) => {
                for (name, why) in &b.failed {
                    self.fail(format!("{name} wasn't saved: {why}"));
                }
                let names: Vec<_> = b.failed.iter().map(|f| f.0.as_str()).collect();
                if names.is_empty() {
                    self.record(
                        Level::Done,
                        format!(
                            "Backup saved and verified: {}",
                            view::partitions(b.saved.len())
                        ),
                    );
                    self.backup = BackupState::Saved(b.folder, b.saved.len());
                } else {
                    self.backup = BackupState::Failed(format!(
                        "The backup is incomplete. Not saved: {}. The log says why.",
                        names.join(", ")
                    ));
                }
            }
            BackupNews::Done(Err(e)) => {
                let why = view::plain(&format!("{e:#}"));
                self.fail(why.clone());
                self.backup = BackupState::Failed(why);
            }
        }
    }

    fn restart_into(&mut self, ctx: &egui::Context, target: Target) {
        let Some(Android { restart, .. }) = self.adb.clone() else {
            return;
        };
        let (send, news) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = send.send(restart(target));
            ctx.request_repaint();
        });
        self.device_note = None;
        self.say(format!("Restarting the device into {}", target.name()));
        self.restarting = Some((target, news));
    }

    fn start(&mut self, ctx: &egui::Context) {
        let request = Box::new(self.request());
        self.send(ctx, Command::Prepare(request));
        self.stage = Stage::Working("Checking files");
    }

    fn leave_download_mode(&mut self, ctx: &egui::Context) {
        self.device_note = None;
        self.leaving = true;
        self.say("Leaving Download Mode");
        self.send(ctx, Command::Leave);
    }

    fn send(&mut self, ctx: &egui::Context, command: Command) {
        // Reuse the open connection if there is one.
        let job = self.job.get_or_insert_with(|| {
            let (connect, ctx) = (self.connect.clone(), ctx.clone());
            job::spawn(
                move || connect(),
                self.home.clone(),
                move || ctx.request_repaint(),
            )
        });
        let _ = job.commands.send(command);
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
        self.restore = None;
        self.single_image = None;
        self.single_partition.clear();
        self.stage = Stage::Setup;
        self.unpacking = None;
        self.selection_changed();
    }

    fn on_event(&mut self, event: Event) {
        match event {
            Event::Log(line) => self.say(line),
            Event::Problem(line) => self.fail(line),
            Event::Left(error) => {
                self.job = None;
                self.used_up = true;
                // After a success it stays set until the device is gone.
                self.leaving = error.is_none();
                self.device_note = error.map(|e| {
                    self.fail(view::plain(&e));
                    "The device didn't answer. Hold Volume Down and Power for about 10 seconds to restart it.".into()
                });
            }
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
                    self.warn(n.clone());
                }
                self.review_since = None;
                self.stage = Stage::Review { rows, notes };
            }
            Event::Progress { index, done, total } => {
                if let Stage::Writing {
                    index: i,
                    done: d,
                    total: t,
                    ..
                } = &mut self.stage
                {
                    (*i, *d, *t) = (index, done, total);
                }
            }
            Event::Finished {
                restarting,
                warning,
            } => {
                self.job = None;
                self.used_up = !restarting;
                self.incomplete = false;
                self.record(Level::Done, "PASS: everything was written.");
                if let Some(why) = &warning {
                    self.warn(view::plain(why));
                }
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
                self.fail(format!("Stopped, nothing written: {error}"));
                self.stage = Stage::Stopped { error, connected };
            }
            Event::Broken { error, partition } => {
                self.job = None;
                self.used_up = true;
                self.incomplete = true;
                self.fail(format!("FAIL while writing {partition}: {error}"));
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
        while let Some(news) = self.unpacking.as_ref().and_then(|u| u.news.try_recv().ok()) {
            match news {
                Zip::Progress(name, percent) => {
                    if let Some(u) = &mut self.unpacking {
                        (u.name, u.percent) = (name, percent);
                    }
                }
                Zip::Done(done) => self.unzipped(ctx, done),
            }
        }
        if let BackupState::Listing(news) = &self.backup
            && let Ok(found) = news.try_recv()
        {
            self.backup = match found {
                Ok(parts) => BackupState::Choosing(
                    parts
                        .into_iter()
                        .map(|(name, bytes)| Choice {
                            on: Group::of(&name) != Group::System,
                            name,
                            bytes,
                        })
                        .collect(),
                ),
                Err(e) => {
                    let why = view::plain(&format!("{e:#}"));
                    self.fail(why.clone());
                    BackupState::Failed(why)
                }
            };
        }
        while let BackupState::Running(news, _) = &self.backup
            && let Ok(news) = news.try_recv()
        {
            self.on_backup(news);
        }
        if let Some(done) = self.reading.as_ref().and_then(|r| r.try_recv().ok()) {
            self.reading = None;
            match done {
                // The build names the model as well.
                Ok((_, build)) => self.current_build = build,
                Err(e) => {
                    let why = view::plain(&format!("{e:#}"));
                    self.fail(why.clone());
                    self.read_failed = Some(why);
                }
            }
        }
        if let Some(done) = self.restarting.as_ref().and_then(|r| r.1.try_recv().ok()) {
            self.restarting = None;
            if let Err(e) = done {
                let why = view::plain(&format!("{e:#}"));
                self.fail(why.clone());
                self.device_note = Some(why);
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
        let now = self.devices();
        if self.seen != now {
            self.seen = now;
            self.device_note = None;
        }
        if self.devices().count == 0 {
            self.used_up = false;
            self.leaving = false;
        }
        if idle && self.job.is_some() && self.devices().count == 0 {
            self.job = None;
            self.say("The device was disconnected.");
            if matches!(self.stage, Stage::Review { .. }) {
                self.stage = Stage::Setup;
            }
        }
        let copying = matches!(self.backup, BackupState::Running(..));
        if !copying {
            self.asking = None;
        }
        let closing = ctx.input(|i| i.viewport().close_requested());
        if copying && closing {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.asking = Some(Ask::Close);
            self.page = Page::Backup;
        }
        if matches!(self.stage, Stage::Writing { .. }) && closing {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.warn(
                "Can't close while writing. Closing now could leave the device unable to start.",
            );
            self.page = Page::Log;
        }
        if matches!(self.stage, Stage::Setup) && !self.welcome {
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
