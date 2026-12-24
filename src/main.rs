use std::cell::RefCell;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, ensure};
use clap::{Args, Parser, Subcommand};
use odinrs::adb;
use odinrs::archive;
use odinrs::awake::Awake;
use odinrs::backup::{self, Group};
use odinrs::firmware::{Checksum, Input, Package};
use odinrs::pit::Pit;
use odinrs::plan::{Item, Loaded, Request, Slot, plan_id};
use odinrs::protocol::{Session, ask_device};
use odinrs::report::{self, Report};
use odinrs::transport::{self, Kind, Transport};
use serde_json::{Value, json};

const GUIDE: &str = include_str!("../skills/odinrs/SKILL.md");

/// Flash Samsung devices in Download Mode.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// How to talk to the device
    #[arg(long, value_enum, default_value = "auto", global = true)]
    transport: Kind,
    /// Serial port to use, e.g. /dev/cu.usbmodem1101 or COM5
    #[arg(long, global = true)]
    port: Option<String>,
    /// Print one JSON object, for scripts and agents
    #[arg(long, global = true)]
    json: bool,
    /// Show every step as it happens, with times
    #[arg(long, short, global = true)]
    verbose: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Look for a device in Download Mode (changes nothing)
    Detect,
    /// Restart the device (writes nothing)
    ///
    /// From Download Mode, only `android` works. From Android it uses adb, which
    /// needs USB debugging on the device and adb on this computer.
    Reboot {
        #[arg(value_enum)]
        to: adb::Target,
    },
    /// Copy partitions from a rooted device running Android (writes nothing to it)
    ///
    /// Saves what a firmware package can't bring back, such as efs with the
    /// IMEI, and boot, recovery and modem. Personal files are not included.
    Backup {
        /// Where to make the backup's folder
        folder: PathBuf,
        /// Copy only this partition (repeatable)
        #[arg(long, value_name = "NAME")]
        only: Vec<String>,
        /// Add the large system partitions, which firmware packages also hold
        #[arg(long, conflicts_with = "only")]
        all: bool,
    },
    /// Ask the device for its model and installed build (writes nothing)
    ///
    /// Some devices then have to enter Download Mode again before flashing.
    Info,
    /// Read the device's partition table (changes nothing)
    Pit {
        /// Show a saved table instead of asking the device
        #[arg(long, conflicts_with = "save")]
        file: Option<PathBuf>,
        /// Save the table to a file
        #[arg(long)]
        save: Option<PathBuf>,
        /// Leave the device in Download Mode afterwards
        #[arg(long)]
        no_reboot: bool,
    },
    /// Check firmware packages and list what's inside
    Inspect {
        #[arg(required = true)]
        files: Vec<PathBuf>,
    },
    /// Print the guide for AI agents
    AgentGuide,
    /// Write firmware to the device
    Flash(Box<FlashArgs>),
}

#[derive(Args)]
struct FlashArgs {
    /// The firmware download as it is, with BL, AP, CP and CSC inside
    #[arg(long, value_name = "FILE")]
    zip: Option<PathBuf>,
    #[arg(long, value_name = "FILE")]
    bl: Option<PathBuf>,
    #[arg(long, value_name = "FILE")]
    ap: Option<PathBuf>,
    #[arg(long, value_name = "FILE")]
    cp: Option<PathBuf>,
    /// CSC or HOME_CSC package
    #[arg(long, value_name = "FILE")]
    csc: Option<PathBuf>,
    #[arg(long, value_name = "FILE")]
    userdata: Option<PathBuf>,
    /// Write one image to one partition, e.g. boot=boot.img
    #[arg(long, value_name = "NAME=FILE", value_parser = name_and_file)]
    partition: Vec<(String, PathBuf)>,
    /// Restore a folder made by `odinrs backup`, all in one go. Writes boot, recovery
    /// and the Android system, or what --only names
    #[arg(long, value_name = "FOLDER", conflicts_with_all = ["zip", "bl", "ap", "cp", "csc", "userdata", "partition"])]
    backup: Option<PathBuf>,
    /// Take only this partition from the packages or backup (repeatable)
    #[arg(long, value_name = "NAME")]
    only: Vec<String>,
    /// Stop unless the packages are for this model, e.g. SM-S921B
    #[arg(long)]
    model: Option<String>,
    /// The build installed now, as Android's settings show it, to warn about a downgrade
    #[arg(long, value_name = "BUILD")]
    current_build: Option<String>,
    /// Ask the device for its model, and stop if the firmware is for another.
    /// Some devices then refuse to connect until Download Mode is entered again
    #[arg(long)]
    check_device: bool,
    /// Show the plan using a saved partition table, without a device
    #[arg(long, value_name = "PIT")]
    dry_run: Option<PathBuf>,
    /// Allow writing the bootloader
    #[arg(long)]
    allow_bootloader: bool,
    /// Allow erasing personal data
    #[arg(long)]
    allow_wipe: bool,
    /// Allow overwriting data unique to the device (IMEI, calibration)
    #[arg(long)]
    allow_device_data: bool,
    /// Leave the device in Download Mode afterwards
    #[arg(long)]
    no_reboot: bool,
    /// Write without asking, but only if the plan is exactly this one (see --dry-run)
    #[arg(long, value_name = "PLAN_ID", conflicts_with = "dry_run")]
    confirm: Option<String>,
}

fn name_and_file(s: &str) -> Result<(String, PathBuf), String> {
    match s.split_once('=') {
        Some((n, f)) if !n.is_empty() && !f.is_empty() => Ok((n.into(), f.into())),
        _ => Err("expected NAME=FILE".into()),
    }
}

fn size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.1} KiB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MiB", bytes as f64 / 1_048_576.0),
    }
}

fn load_pit(path: &Path) -> Result<Pit> {
    Pit::parse(&std::fs::read(path).with_context(|| format!("can't read {}", path.display()))?)
}

fn print_pit(pit: &Pit) {
    if !pit.label.is_empty() {
        println!("{}", pit.label);
    }
    println!("{:>4}  {:<20} {:>12}  FILE", "ID", "PARTITION", "SIZE");
    for e in &pit.entries {
        let room = e.capacity().map_or("-".into(), size);
        println!(
            "{:>4}  {:<20} {room:>12}  {}",
            e.id, e.partition, e.filename
        );
    }
}

fn print_plan(items: &[Item]) {
    println!("{:<20} {:>12}  IMAGE", "PARTITION", "SIZE");
    for i in items {
        println!(
            "{:<20} {:>12}  {}",
            i.target.partition,
            size(i.image.size),
            i.image.name
        );
    }
    println!("Total: {}", size(items.iter().map(|i| i.image.size).sum()));
}

fn confirm() -> Result<()> {
    print!("Type \"flash\" to write this to the device: ");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    ensure!(answer.trim() == "flash", "cancelled");
    Ok(())
}

/// What kind of failure, and whether the device was changed. Codes are part of
/// the interface documented in skills/odinrs/SKILL.md.
struct Failure {
    exit: i32,
    code: &'static str,
    written: &'static str,
    error: anyhow::Error,
}

type Outcome<T> = std::result::Result<T, Failure>;

fn fail(exit: i32, code: &'static str, written: &'static str) -> impl Fn(anyhow::Error) -> Failure {
    move |error| Failure {
        exit,
        code,
        written,
        error,
    }
}

impl From<anyhow::Error> for Failure {
    fn from(error: anyhow::Error) -> Self {
        fail(1, "failed", "nothing")(error)
    }
}

fn no_connection(e: anyhow::Error) -> Failure {
    fail(3, "no_connection", "nothing")(e)
}
fn refused(e: anyhow::Error) -> Failure {
    fail(4, "refused", "nothing")(e)
}
fn device_error(e: anyhow::Error) -> Failure {
    fail(5, "device_error", "nothing")(e)
}

fn pit_json(pit: &Pit) -> Value {
    let entries: Vec<_> = pit
        .entries
        .iter()
        .map(|e| json!({"id": e.id, "partition": e.partition, "file": e.filename, "capacity": e.capacity()}))
        .collect();
    json!({"label": pit.label, "partitions": entries})
}

fn plan_json(items: &[Item]) -> Value {
    items
        .iter()
        .map(|i| {
            json!({"partition": i.target.partition, "image": i.image.name,
                   "source": i.image.source, "bytes": i.image.size})
        })
        .collect()
}

/// Unpacks a firmware download, showing how far it is.
fn unpack(cli: &Cli, path: &Path, skip: &[Slot]) -> Result<archive::Unpacked> {
    let live = !cli.json && std::io::stdout().is_terminal();
    let mut shown = (String::new(), u64::MAX);
    let unpacked = archive::unpack(path, skip, &mut |name, done, total| {
        let percent = done * 100 / total.max(1);
        let new = shown.0 != name;
        if live && (new || shown.1 != percent) {
            print!("\r\x1b[KUnpacking {name} {percent}%");
            let _ = std::io::stdout().flush();
        } else if cli.json && (new || shown.1 / 10 != percent / 10) {
            eprintln!(
                "{}",
                json!({"event": "unpacking", "file": name, "percent": percent})
            );
        } else if !cli.json && !live && new {
            println!("Unpacking {name}");
        }
        if new || shown.1 != percent {
            shown = (name.to_string(), percent);
        }
        true
    });
    if live && shown.1 != u64::MAX {
        print!("\r\x1b[K");
    }
    unpacked
}

/// One step of the live log, on stderr so stdout stays clean.
fn show_step(cli: &Cli, at: f64, text: &str) {
    if cli.verbose && cli.json {
        eprintln!("{}", json!({"event": "log", "seconds": at, "text": text}));
    } else if cli.verbose {
        eprintln!("{at:>8.1}  {text}");
    }
}

/// Progress goes to stderr in JSON mode, so stdout stays a single object.
fn write_image(session: &mut Session, item: &Item, cli: &Cli) -> Result<()> {
    let as_json = cli.json;
    // The live log has its own lines; a moving percentage would break them up.
    let live = !as_json && !cli.verbose && std::io::stdout().is_terminal();
    let (name, total) = (&item.target.partition, item.image.size);
    let mut shown = u64::MAX;
    let mut data = item.image.reader()?;
    session.flash(&item.target, &mut data, total, &mut |done| {
        let percent = done * 100 / total;
        if live && percent != shown {
            shown = percent;
            print!("\r{name:<20} {percent:>3}%");
            let _ = std::io::stdout().flush();
        } else if as_json && percent / 10 != shown {
            shown = percent / 10;
            eprintln!(
                "{}",
                json!({"event": "progress", "partition": name, "percent": percent})
            );
        }
    })?;
    if !as_json && !cli.verbose {
        println!("{}{name:<20} done", if live { "\r" } else { "" });
    }
    Ok(())
}

fn flash(cli: &Cli, a: &FlashArgs) -> Outcome<Value> {
    let interactive = !cli.json && std::io::stdin().is_terminal();
    // Settle this before connecting: the device answers only one handshake.
    if a.dry_run.is_none() && a.confirm.is_none() && !interactive {
        return Err(refused(anyhow!(
            "nobody is here to confirm. Run with --dry-run first, have a person approve the plan, then pass its id with --confirm"
        )));
    }
    let slots = [
        (Slot::Bl, &a.bl),
        (Slot::Ap, &a.ap),
        (Slot::Cp, &a.cp),
        (Slot::Csc, &a.csc),
        (Slot::UserData, &a.userdata),
    ];
    let mut packages: Vec<(Slot, Input)> = slots
        .into_iter()
        .filter_map(|(s, p)| p.clone().map(|p| (s, p.into())))
        .collect();
    let mut zip_notes = Vec::new();
    if let Some(zip) = &a.zip {
        // A file given by itself wins over the one in the zip.
        let given: Vec<Slot> = packages.iter().map(|(s, _)| *s).collect();
        let unpacked = unpack(cli, zip, &given).map_err(refused)?;
        packages.extend(unpacked.packages);
        zip_notes = unpacked.notes;
    }
    let mut request = Request {
        packages,
        direct: a.partition.clone(),
        only: if a.backup.is_some() {
            Vec::new()
        } else {
            a.only.clone()
        },
        model: a.model.clone(),
        current_build: a.current_build.clone(),
        ask_device: a.check_device,
        allow_bootloader: a.allow_bootloader,
        allow_wipe: a.allow_wipe,
        allow_device_data: a.allow_device_data,
        ..Default::default()
    };
    if let Some(folder) = &a.backup {
        let saved = backup::open(folder).map_err(refused)?;
        for name in &a.only {
            if !saved.iter().any(|s| s.partition == *name) {
                return Err(refused(anyhow!(
                    "the backup has no partition called {name}"
                )));
            }
        }
        request.restore(saved.iter().filter(|s| {
            if a.only.is_empty() {
                Group::of(&s.partition).usual()
            } else {
                a.only.contains(&s.partition)
            }
        }));
    }
    if !cli.json {
        println!("Checking files...");
    }
    let loaded = request.load().map_err(refused)?;
    let mut notes = zip_notes;
    notes.extend(loaded.notes.iter().cloned());
    if a.dry_run.is_some() && a.check_device {
        notes.push("a dry run doesn't ask the device for its model. The real run will".into());
    }
    if !cli.json {
        for note in &notes {
            println!("Note: {note}");
        }
    }
    if let Some(path) = &a.dry_run {
        let items = request.plan(loaded, &load_pit(path)?).map_err(refused)?;
        let id = plan_id(&items)?;
        if !cli.json {
            print_plan(&items);
            println!("Plan id: {id}\nDry run: nothing was written.");
        }
        return Ok(
            json!({"dry_run": true, "plan_id": id, "plan": plan_json(&items), "notes": notes, "written": "nothing"}),
        );
    }

    let mut link = transport::connect(cli.transport, cli.port.as_deref()).map_err(no_connection)?;
    let report = RefCell::new(Report::new(&request));
    report.borrow_mut().notes.clone_from(&notes);
    let log = |text: String| {
        let at = report.borrow_mut().log(&text);
        show_step(cli, at, &text);
    };
    let written = write_all(cli, a, &request, loaded, link.as_mut(), &report, &log);
    let result = match &written {
        Ok(_) => "PASS, everything was written".to_string(),
        Err(f) if f.written == "nothing" => format!("stopped, nothing written: {:#}", f.error),
        Err(f) if f.written == "all" => format!("everything was written, but: {:#}", f.error),
        Err(f) => format!("FAIL: {:#}", f.error),
    };
    // A report that can't be saved doesn't change how the flash went.
    let saved = report::home()
        .context("no home folder to save the report in")
        .and_then(|home| report.borrow().save(&home, &result));
    match &saved {
        Ok(p) if !cli.json => println!("Report: {}", p.display()),
        Err(e) if !cli.json => eprintln!("The report couldn't be saved: {e:#}"),
        _ => {}
    }
    let items = written?;
    let report = report.borrow();
    Ok(
        json!({"dry_run": false, "plan": plan_json(&items), "notes": report.notes, "written": "all",
               "restarting": !a.no_reboot, "report": saved.ok()}),
    )
}

/// Everything from the first word to the device until the last.
fn write_all(
    cli: &Cli,
    a: &FlashArgs,
    request: &Request,
    loaded: Loaded,
    link: &mut dyn Transport,
    report: &RefCell<Report>,
    log: &dyn Fn(String),
) -> Outcome<Vec<Item>> {
    if a.check_device {
        let info = ask_device(link, log).map_err(device_error)?;
        report.borrow_mut().device = Some(info.clone());
        for note in request.check_device(&info).map_err(refused)? {
            if !cli.json {
                println!("Note: {note}");
            }
            report.borrow_mut().notes.push(note);
        }
    }
    let mut session = Session::begin_logged(link, log).map_err(device_error)?;
    let ready = (|| {
        let raw = session.read_pit().map_err(device_error)?;
        let pit = Pit::parse(&raw).map_err(device_error)?;
        let items = request.plan(loaded, &pit).map_err(refused)?;
        report.borrow_mut().set_plan(&items);
        if !cli.json {
            print_plan(&items);
        }
        match &a.confirm {
            Some(want) => {
                let id = plan_id(&items)?;
                if *want != id {
                    return Err(refused(anyhow!(
                        "the plan for this device is {id}, not the approved {want}. The files or the device differ from the dry run"
                    )));
                }
            }
            None => confirm().map_err(refused)?,
        }
        session
            .announce(items.iter().map(|i| i.image.size).sum())
            .map_err(device_error)?;
        Ok(items)
    })();
    let items = match ready {
        Ok(items) => items,
        Err(e) => {
            // Nothing written yet: close the session cleanly.
            let _ = session.end(false);
            return Err(e);
        }
    };
    if !cli.json {
        println!("Writing. Don't unplug the device.");
    }
    let _awake = Awake::hold();
    for item in &items {
        write_image(&mut session, item, cli).map_err(|e| {
            fail(6, "partly_written", "partial")(e.context(
                "flashing stopped partway, so the device may not start. Go back to Download Mode and flash again",
            ))
        })?;
    }
    session.end(!a.no_reboot).map_err(|e| {
        fail(7, "not_closed", "all")(
            e.context("everything was written, but the session didn't close cleanly"),
        )
    })?;
    if !cli.json {
        println!(
            "Finished.{}",
            if a.no_reboot {
                ""
            } else {
                " The device is restarting."
            }
        );
    }
    Ok(items)
}

fn run(cli: &Cli) -> Outcome<Value> {
    let text = !cli.json;
    let start = std::time::Instant::now();
    let log = |step: String| show_step(cli, start.elapsed().as_secs_f64(), &step);
    Ok(match &cli.command {
        Command::AgentGuide => {
            if text {
                print!("{GUIDE}");
            }
            json!({"guide": GUIDE})
        }
        Command::Detect => {
            let ports = transport::serial_ports();
            let devices = transport::usb_devices().map_err(no_connection)?;
            if ports.is_empty() && devices.is_empty() {
                return Err(no_connection(if transport::running_android() > 0 {
                    anyhow!(
                        "{}. If USB debugging is on, `odinrs reboot download` does it for you",
                        transport::NOT_IN_DOWNLOAD_MODE
                    )
                } else {
                    anyhow!("no device in Download Mode found")
                }));
            }
            if text {
                for d in &devices {
                    let name = d.product_string().unwrap_or("");
                    println!(
                        "USB     {:04x}:{:04x} {name}",
                        d.vendor_id(),
                        d.product_id()
                    );
                }
                for p in &ports {
                    println!("Serial  {p}");
                }
            }
            let usb: Vec<_> = devices
                .iter()
                .map(|d| json!({"id": format!("{:04x}:{:04x}", d.vendor_id(), d.product_id()), "name": d.product_string()}))
                .collect();
            json!({"usb": usb, "serial": ports})
        }
        Command::Reboot { to } => {
            let waiting = !transport::usb_devices().map_err(no_connection)?.is_empty()
                || !transport::serial_ports().is_empty();
            if waiting {
                if *to != adb::Target::Android {
                    return Err(refused(anyhow!(
                        "the device is in Download Mode, which can only restart into Android. Use `odinrs reboot android`"
                    )));
                }
                let mut link = transport::connect(cli.transport, cli.port.as_deref())
                    .map_err(no_connection)?;
                Session::leave(link.as_mut(), &log).map_err(device_error)?;
            } else {
                adb::restart(*to).map_err(no_connection)?;
            }
            if text {
                println!("Restarting into {}.", to.name());
            }
            json!({"restarting_into": to.name()})
        }
        Command::Backup { folder, only, all } => {
            let live = text && std::io::stdout().is_terminal();
            let mut shown = (String::new(), u64::MAX);
            let result = adb::back_up(folder, only, *all, &mut |p| {
                let now = (p.partition.clone(), p.done * 100 / p.total.max(1));
                if live && now != shown {
                    print!("\r\x1b[K{:<20} {:>3}% of the backup", now.0, now.1);
                    let _ = std::io::stdout().flush();
                } else if cli.json && now.0 != shown.0 {
                    eprintln!(
                        "{}",
                        json!({"event": "backup", "partition": now.0, "percent": now.1})
                    );
                }
                shown = now;
                true
            });
            if live && shown.1 != u64::MAX {
                print!("\r\x1b[K");
            }
            let b = result?;
            if text {
                for (name, bytes) in &b.saved {
                    println!("{name:<20} {:>12}", size(*bytes));
                }
                for (name, why) in &b.failed {
                    println!("{name:<20} NOT SAVED: {why}");
                }
                println!(
                    "Saved and verified {} partitions in {}\nKeep it private: it can hold your IMEI.",
                    b.saved.len(),
                    b.folder.display()
                );
            }
            if !b.failed.is_empty() {
                let names: Vec<_> = b.failed.iter().map(|f| f.0.as_str()).collect();
                return Err(anyhow!(
                    "the backup in {} is incomplete. Not saved: {}",
                    b.folder.display(),
                    names.join(", ")
                )
                .into());
            }
            let saved: Vec<_> = b
                .saved
                .iter()
                .map(|(n, s)| json!({"partition": n, "bytes": s}))
                .collect();
            json!({"folder": b.folder, "saved": saved})
        }
        Command::Info => {
            let mut link =
                transport::connect(cli.transport, cli.port.as_deref()).map_err(no_connection)?;
            let info = ask_device(link.as_mut(), &log).map_err(device_error)?;
            if text {
                for (name, value) in info.fields() {
                    println!("{name:<8} {value}");
                }
                println!("If the next command can't connect, enter Download Mode again.");
            }
            json!({"model": info.model, "build": info.build, "region": info.region, "storage_gb": info.storage_gb})
        }
        Command::Pit { file: Some(f), .. } => {
            let pit = load_pit(f)?;
            if text {
                print_pit(&pit);
            }
            pit_json(&pit)
        }
        Command::Pit {
            save, no_reboot, ..
        } => {
            // Create the file first, so a bad path doesn't waste the handshake.
            let mut out = match save {
                Some(p) => {
                    let f = std::fs::File::create_new(p);
                    Some(f.with_context(|| format!("can't create {}", p.display()))?)
                }
                None => None,
            };
            let read: Outcome<Vec<u8>> = (|| {
                let mut link = transport::connect(cli.transport, cli.port.as_deref())
                    .map_err(no_connection)?;
                let mut session =
                    Session::begin_logged(link.as_mut(), &log).map_err(device_error)?;
                let raw = session.read_pit();
                let ended = session.end(!no_reboot);
                let raw = raw.map_err(device_error)?;
                ended.map_err(device_error)?;
                Ok(raw)
            })();
            if let (Err(_), Some(p)) = (&read, save) {
                let _ = std::fs::remove_file(p); // the empty file created above
            }
            let raw = read?;
            let pit = Pit::parse(&raw).map_err(device_error)?;
            if let Some(f) = &mut out {
                f.write_all(&raw)
                    .context("can't save the partition table")?;
            }
            if text {
                print_pit(&pit);
                if let Some(p) = save {
                    println!("Saved to {}", p.display());
                }
            }
            let mut v = pit_json(&pit);
            v["saved"] = json!(save);
            v["restarting"] = json!(!no_reboot);
            v
        }
        Command::Inspect { files } => {
            let mut packages = Vec::new();
            let mut inputs: Vec<Input> = Vec::new();
            for path in files {
                if archive::is_zip(path) {
                    let unpacked = unpack(cli, path, &[]).map_err(refused)?;
                    if text {
                        for note in &unpacked.notes {
                            println!("Note: {note}");
                        }
                    }
                    inputs.extend(unpacked.packages.into_iter().map(|(_, p)| p));
                } else {
                    inputs.push(path.clone().into());
                }
            }
            for input in &inputs {
                let path = &input.path;
                let p = Package::read(input).map_err(refused)?;
                let verified = p.checksum == Checksum::Verified;
                if text {
                    println!(
                        "{} ({})",
                        path.display(),
                        if verified {
                            "checksum OK"
                        } else {
                            "no checksum"
                        }
                    );
                    for i in &p.images {
                        println!("  {:<28} {:>12}", i.name, size(i.size));
                    }
                    for (name, why) in &p.skipped {
                        println!("  {name:<28} skipped: {why}");
                    }
                }
                let images: Vec<_> = p
                    .images
                    .iter()
                    .map(|i| json!({"name": i.name, "bytes": i.size}))
                    .collect();
                let skipped: Vec<_> = p
                    .skipped
                    .iter()
                    .map(|(n, why)| json!({"name": n, "reason": why}))
                    .collect();
                packages.push(json!({"file": path, "checksum_verified": verified, "images": images, "skipped": skipped}));
            }
            json!({"packages": packages})
        }
        Command::Flash(a) => flash(cli, a)?,
    })
}

fn main() {
    let cli = Cli::parse();
    match run(&cli) {
        Ok(mut v) => {
            if cli.json {
                v["ok"] = json!(true);
                println!("{v}");
            }
        }
        Err(f) => {
            let message = format!("{:#}", f.error);
            if cli.json {
                println!(
                    "{}",
                    json!({"ok": false, "code": f.code, "error": message, "written": f.written})
                );
            } else {
                eprintln!("Error: {message}");
                if f.written == "nothing"
                    && !matches!(
                        cli.command,
                        Command::Detect | Command::Reboot { .. } | Command::Backup { .. }
                    )
                {
                    eprintln!("Nothing was written.");
                }
            }
            std::process::exit(f.exit);
        }
    }
}
