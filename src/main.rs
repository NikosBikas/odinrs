use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Parser, Subcommand};
use moonflash::firmware::{Checksum, Package};
use moonflash::pit::Pit;
use moonflash::plan::{Item, Request, Slot};
use moonflash::protocol::Session;
use moonflash::transport::{self, Kind};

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
    /// Leave the device in Download Mode afterwards
    #[arg(long)]
    no_reboot: bool,
    /// Don't ask before writing
    #[arg(long)]
    yes: bool,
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
    ensure!(
        std::io::stdin().is_terminal(),
        "refusing to write without confirmation. Add --yes to skip it."
    );
    print!("Type \"flash\" to write this to the device: ");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    ensure!(answer.trim() == "flash", "cancelled, nothing was written");
    Ok(())
}

fn write_all(session: &mut Session, items: &[Item]) -> Result<()> {
    session.announce(items.iter().map(|i| i.image.size).sum())?;
    let live = std::io::stdout().is_terminal();
    for i in items {
        let (name, total) = (&i.target.partition, i.image.size);
        let mut shown = u64::MAX;
        let mut data = i.image.reader()?;
        session.flash(&i.target, &mut data, total, &mut |done| {
            let percent = done * 100 / total;
            if live && percent != shown {
                shown = percent;
                print!("\r{name:<20} {percent:>3}%");
                let _ = std::io::stdout().flush();
            }
        })?;
        println!("{}{name:<20} done", if live { "\r" } else { "" });
    }
    Ok(())
}

fn flash(cli: &Cli, a: &FlashArgs) -> Result<()> {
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
    };
    println!("Checking files...");
    let loaded = request.load()?;
    for note in &loaded.notes {
        println!("Note: {note}");
    }
    if let Some(pit) = &a.dry_run {
        print_plan(&request.plan(loaded, &load_pit(pit)?)?);
        println!("Dry run: nothing was written.");
        return Ok(());
    }

    let mut link = transport::connect(cli.transport, cli.port.as_deref())?;
    let mut session = Session::begin(link.as_mut())?;
    let ready = session.read_pit().and_then(|raw| {
        let items = request.plan(loaded, &Pit::parse(&raw)?)?;
        print_plan(&items);
        if !a.yes {
            confirm()?;
        }
        Ok(items)
    });
    let items = match ready {
        Ok(items) => items,
        Err(e) => {
            // Nothing written yet: close the session cleanly.
            let _ = session.end(false);
            return Err(e);
        }
    };
    println!("Writing. Don't unplug the device.");
    if let Err(e) = write_all(&mut session, &items) {
        println!();
        return Err(e.context(
            "flashing stopped partway, so the device may not start. Go back to Download Mode and flash again",
        ));
    }
    session
        .end(!a.no_reboot)
        .context("everything was written, but the session didn't close cleanly")?;
    println!(
        "Finished.{}",
        if a.no_reboot {
            ""
        } else {
            " The device is restarting."
        }
    );
    Ok(())
}

fn run(cli: &Cli) -> Result<()> {
    match &cli.command {
        Command::Detect => {
            let (ports, devices) = (transport::serial_ports(), transport::usb_devices()?);
            for d in &devices {
                println!(
                    "USB     {:04x}:{:04x} {}",
                    d.vendor_id(),
                    d.product_id(),
                    d.product_string().unwrap_or("")
                );
            }
            for p in &ports {
                println!("Serial  {p}");
            }
            if ports.is_empty() && devices.is_empty() {
                bail!("no device in Download Mode found");
            }
        }
        Command::Pit { file: Some(f), .. } => print_pit(&load_pit(f)?),
        Command::Pit {
            save, no_reboot, ..
        } => {
            let mut link = transport::connect(cli.transport, cli.port.as_deref())?;
            let mut session = Session::begin(link.as_mut())?;
            let raw = session.read_pit();
            session.end(!no_reboot)?;
            let raw = raw?;
            print_pit(&Pit::parse(&raw)?);
            if let Some(path) = save {
                let mut f = std::fs::File::create_new(path)
                    .with_context(|| format!("can't create {}", path.display()))?;
                f.write_all(&raw)?;
                println!("Saved to {}", path.display());
            }
        }
        Command::Inspect { files } => {
            for path in files {
                let p = Package::open(path)?;
                let sum = if p.checksum == Checksum::Verified {
                    "checksum OK"
                } else {
                    "no checksum"
                };
                println!("{} ({sum})", path.display());
                for i in &p.images {
                    println!("  {:<28} {:>12}", i.name, size(i.size));
                }
                for (name, why) in &p.skipped {
                    println!("  {name:<28} skipped: {why}");
                }
            }
        }
        Command::Flash(a) => flash(cli, a)?,
    }
    Ok(())
}

fn main() {
    if let Err(e) = run(&Cli::parse()) {
        eprintln!("Error: {e:#}");
        std::process::exit(1);
    }
}
