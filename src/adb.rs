//! Restarting a device that is running Android, through Google's adb tool.
//!
//! adb can list phones on the network and emulators too, so a command only ever
//! goes to the one whose serial number is also on the USB cable.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::OnceLock;
use std::time::SystemTime;

use anyhow::{Context, Result, anyhow, bail, ensure};

use crate::awake::Awake;
use crate::backup::{self, Backup, Progress, Shell};
use crate::device::Build;
use crate::report::stamp;
use crate::transport;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Target {
    /// Download Mode, for flashing
    Download,
    /// Recovery
    Recovery,
    /// Fastboot, which few Samsung recoveries have
    Fastboot,
    /// An ordinary restart
    Android,
}

impl Target {
    pub const ALL: [Self; 4] = [
        Self::Download,
        Self::Recovery,
        Self::Fastboot,
        Self::Android,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Download => "Download Mode",
            Self::Recovery => "Recovery",
            Self::Fastboot => "Fastboot",
            Self::Android => "Android",
        }
    }

    fn args(self) -> &'static [&'static str] {
        match self {
            Self::Download => &["reboot", "download"],
            Self::Recovery => &["reboot", "recovery"],
            Self::Fastboot => &["reboot", "fastboot"],
            Self::Android => &["reboot"],
        }
    }
}

/// Apps opened from the desktop don't get the terminal's PATH, so look where
/// Android's tools and package managers put adb as well.
pub fn find() -> Option<&'static PathBuf> {
    static ADB: OnceLock<Option<PathBuf>> = OnceLock::new();
    ADB.get_or_init(|| {
        let var = |n| std::env::var_os(n).map(PathBuf::from);
        let mut folders: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default();
        let sdks = [
            var("ANDROID_HOME"),
            var("ANDROID_SDK_ROOT"),
            var("HOME").map(|h| h.join("Library/Android/sdk")),
            var("HOME").map(|h| h.join("Android/Sdk")),
            var("LOCALAPPDATA").map(|h| h.join("Android/Sdk")),
        ];
        folders.extend(sdks.into_iter().flatten().map(|s| s.join("platform-tools")));
        folders.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
        let file = format!("adb{}", std::env::consts::EXE_SUFFIX);
        folders
            .into_iter()
            .filter(|f| f.is_absolute())
            .map(|f| f.join(&file))
            .find(|f| f.is_file())
    })
    .as_ref()
}

fn command(args: &[&str]) -> Result<Command> {
    let adb = find().context(
        "adb isn't installed. It comes with Android's platform-tools. You can also enter Download Mode with the buttons",
    )?;
    let mut command = Command::new(adb);
    command.args(args);
    #[cfg(windows)]
    {
        // Don't flash a console window over the app.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::os::windows::process::CommandExt::creation_flags(&mut command, CREATE_NO_WINDOW);
    }
    Ok(command)
}

fn run(args: &[&str]) -> Result<String> {
    let out = command(args)?.output().context("adb couldn't be started")?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        bail!(
            "adb reported: {}",
            why.trim().lines().last().unwrap_or("an error")
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Checks that `serial`, seen on the cable, is ready in the output of `adb devices`.
pub fn check_ready(list: &str, serial: &str) -> Result<()> {
    let state = list
        .lines()
        .filter_map(|l| l.split_once('\t'))
        .find(|(id, _)| *id == serial)
        .map(|(_, state)| state.trim());
    match state {
        Some("device" | "recovery") => Ok(()),
        Some("unauthorized") => {
            bail!(
                "the device is asking whether to trust this computer. Unlock it, allow it, then try again"
            )
        }
        Some(other) => {
            bail!("adb can't use the device right now ({other}). Reconnect the cable and try again")
        }
        None => bail!(
            "adb can't see the device. Turn on USB debugging in its developer options, or use the buttons"
        ),
    }
}

/// The one Samsung device on the cable, ready for adb.
pub struct Cable {
    serial: String,
}

impl Cable {
    pub fn find() -> Result<Self> {
        let devices = transport::android_devices()?;
        ensure!(
            devices.len() <= 1,
            "more than one Samsung device is connected. Connect only one"
        );
        let device = devices
            .first()
            .ok_or_else(|| anyhow!("no Samsung device running Android is connected"))?;
        let serial = device
            .serial_number()
            .filter(|s| !s.is_empty())
            .context(
                "the device doesn't give a serial number, so it can't be told apart from others",
            )?
            .to_string();
        check_ready(&run(&["devices"])?, &serial)?;
        Ok(Self { serial })
    }

    fn run(&self, args: &[&str]) -> Result<String> {
        let args = [&["-s", self.serial.as_str()], args].concat();
        // An error text from adb can name the device; keep the serial out of logs.
        run(&args).map_err(|e| anyhow!("{}", format!("{e:#}").replace(&self.serial, "the device")))
    }
}

/// Ends the command on this side when the reader is dropped early.
struct Output(Child, ChildStdout);

impl Read for Output {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.1.read(buf)
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Shell for Cable {
    fn text(&self, command: &str) -> Result<String> {
        self.run(&["shell", command])
    }

    fn stream(&self, text: &str) -> Result<Box<dyn Read>> {
        // exec-out leaves the bytes alone; shell could change line ends.
        let mut child = command(&["-s", &self.serial, "exec-out", text])?
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("adb couldn't be started")?;
        let out = child.stdout.take().context("adb gave no output")?;
        Ok(Box::new(Output(child, out)))
    }
}

/// Names and sizes of the partitions that can be backed up. Needs root.
pub fn partitions() -> Result<Vec<(String, u64)>> {
    backup::list(&Cable::find()?)
}

/// Copies partitions into a new folder inside `into`.
pub fn back_up(
    into: &Path,
    only: &[String],
    all: bool,
    progress: &mut dyn FnMut(&Progress) -> bool,
) -> Result<Backup> {
    let _awake = Awake::hold();
    let cable = Cable::find()?;
    let model = installed_on(&cable).map_or("Samsung".into(), |(model, _)| model);
    let folder = into.join(format!("{model}_backup_{}", stamp(SystemTime::now())));
    backup::run(&cable, &folder, only, all, progress)
}

/// Writes nothing to the device.
pub fn restart(target: Target) -> Result<()> {
    Cable::find()?.run(target.args()).map(drop)
}

/// The model and build of the installed bootloader. It names the real model even
/// when a custom system calls itself something else.
pub fn installed() -> Result<(String, String)> {
    installed_on(&Cable::find()?)
}

fn installed_on(cable: &Cable) -> Result<(String, String)> {
    let text = cable.text("getprop ro.boot.bootloader")?;
    let build = text.trim();
    let parsed = Build::parse(build).context("the device didn't give a build number")?;
    Ok((format!("SM-{}", parsed.model), build.to_string()))
}
