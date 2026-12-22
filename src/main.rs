use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, ensure};
use clap::{Args, Parser, Subcommand};
use odinrs::firmware::{Checksum, Package};
use odinrs::pit::Pit;
use odinrs::plan::{Item, Request, Slot, plan_id};
use odinrs::protocol::Session;
use odinrs::transport::{self, Kind};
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
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Look for a device in Download Mode (changes nothing)
    Detect,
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
    /// Take only this partition from the packages (repeatable)
    #[arg(long, value_name = "NAME")]
    only: Vec<String>,
    /// Stop unless the packages are for this model, e.g. SM-T220
    #[arg(long)]
    model: Option<String>,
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

/// Progress goes to stderr in JSON mode, so stdout stays a single object.
fn write_image(session: &mut Session, item: &Item, as_json: bool) -> Result<()> {
    let live = !as_json && std::io::stdout().is_terminal();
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
    if !as_json {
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
    let request = Request {
        packages: slots
            .into_iter()
            .filter_map(|(s, p)| p.clone().map(|p| (s, p)))
            .collect(),
        direct: a.partition.clone(),
        only: a.only.clone(),
        model: a.model.clone(),
        allow_bootloader: a.allow_bootloader,
        allow_wipe: a.allow_wipe,
        allow_device_data: a.allow_device_data,
        ..Default::default()
    };
    if !cli.json {
        println!("Checking files...");
    }
    let loaded = request.load().map_err(refused)?;
    let notes = loaded.notes.clone();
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
    let mut session = Session::begin(link.as_mut()).map_err(device_error)?;
    let ready = (|| {
        let raw = session.read_pit().map_err(device_error)?;
        let pit = Pit::parse(&raw).map_err(device_error)?;
        let items = request.plan(loaded, &pit).map_err(refused)?;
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
    for item in &items {
        write_image(&mut session, item, cli.json).map_err(|e| {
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
    Ok(
        json!({"dry_run": false, "plan": plan_json(&items), "notes": notes, "written": "all", "restarting": !a.no_reboot}),
    )
}

fn run(cli: &Cli) -> Outcome<Value> {
    let text = !cli.json;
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
                return Err(no_connection(anyhow!("no device in Download Mode found")));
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
                let mut session = Session::begin(link.as_mut()).map_err(device_error)?;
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
            for path in files {
                let p = Package::open(path).map_err(refused)?;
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
                if f.written == "nothing" {
                    eprintln!("Nothing was written.");
                }
            }
            std::process::exit(f.exit);
        }
    }
}
