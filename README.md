<p align="center">
  <img src="assets/icon/icon-256.png" width="128" height="128" alt="OdinRS icon">
</p>

<h1 align="center">OdinRS</h1>

<p align="center">
  <b>Flash Samsung devices in Download Mode from macOS, Windows and Linux.</b><br>
  An Odin alternative in Rust. Add the firmware, see exactly what will be written, then write it.<br>
  Back up, restore and restart from the same window.
</p>

<p align="center">
  <a href="https://github.com/NikosBikas/odinrs/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/NikosBikas/odinrs?style=flat-square&label=release&color=1d5bd8"></a>
  <a href="https://github.com/NikosBikas/odinrs/releases"><img alt="Downloads" src="https://img.shields.io/github/downloads/NikosBikas/odinrs/total?style=flat-square&color=26282e"></a>
  <img alt="Written in Rust" src="https://img.shields.io/badge/made%20with-Rust-b7410e?style=flat-square&logo=rust">
  <img alt="Platforms: macOS, Windows, Linux" src="https://img.shields.io/badge/platforms-macOS%20%C2%B7%20Windows%20%C2%B7%20Linux-26282e?style=flat-square">
  <img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-2ea44f?style=flat-square">
  <img alt="Status: early version" src="https://img.shields.io/badge/status-early%20version-d69e2e?style=flat-square">
</p>

<p align="center">
  <a href="https://github.com/NikosBikas/odinrs/releases/latest"><b>Download</b></a> ·
  <a href="https://nikosbikas.github.io/odinrs/">Website</a> ·
  <a href="#features">Features</a> ·
  <a href="#opening-it-the-first-time">First launch</a> ·
  <a href="#commands">Commands</a> ·
  <a href="#backing-up">Backing up</a> ·
  <a href="#what-it-refuses-to-do">Safety</a> ·
  <a href="#tested-devices">Tested devices</a> ·
  <a href="#connecting">Connecting</a> ·
  <a href="#license">License</a>
</p>

> [!WARNING]
> **Early version.** Flashing the wrong firmware can permanently damage a device, so use files for your exact model and
> back up first. [See what has been tested](#tested-devices).

<p align="center">
  <img src="site/img/files.png" width="100%" alt="OdinRS in light mode with a device in Download Mode: an AP file is added, its checksum is OK and the five images inside it are ticked">
</p>
<p align="center">
  <img src="site/img/backup.png" width="100%" alt="OdinRS in dark mode: the Back up page with groups of partitions to choose from"><br>
  <sub>The pictures use a simulated device.</sub>
</p>

## Download

Get the latest version from **[Releases](https://github.com/NikosBikas/odinrs/releases/latest)** and pick the file for your computer:

| System | File |
|---|---|
| **macOS** 11 or later, Apple silicon and Intel | `odinrs-<version>-macos-universal.zip` |
| **Windows** 10 or later, 64-bit | `odinrs-<version>-windows-x86_64.zip` |
| **Linux**, 64-bit Intel or AMD | `odinrs-<version>-linux-x86_64.tar.gz` |

Each one has the app and the `odinrs` command. `SHA256SUMS` has their checksums.

## Features

<p>
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/features-dark.svg">
  <img src="docs/features-light.svg" width="100%" alt="Flash: a firmware zip, its BL, AP, CP and CSC files, or just one partition. See it before it's written: the plan lists every partition, and nothing is written until you agree. Stops bad files: damaged packages, mixed models and images that don't fit; the bootloader, your data and the IMEI each need your permission. Back up and restore: copies the partitions you choose, compares each with the device, and restores them together; needs root. Restart without buttons: into Download Mode, recovery or Android with USB debugging on; leaving Download Mode works without it. Commands and AI agents: the same checks from a terminal with JSON output.">
</picture>
</p>

**How it works:** put the device in Download Mode and connect it. Drop in the firmware zip or its files, press **Start**,
read the plan, then write. The slots are Odin's: BL, AP, CP, CSC and USERDATA. **One partition** takes a single image out of
a full package. A live **Log** shows every step, or only the problems, and **Options** has the theme and colour.

## Opening it the first time

The downloads aren't signed with Apple or Microsoft certificates yet.

- **macOS:** move OdinRS to Applications and open it. macOS stops it the first time: open System Settings → Privacy & Security and choose **Open Anyway**.
- **Windows:** unzip it and open `odinrs-gui.exe`. If SmartScreen appears, choose **More info → Run anyway**.
- **Linux:** unpack it and run `./odinrs-gui`.

## Commands

```bash
odinrs detect                          # is a device in Download Mode? sends it nothing
odinrs pit --save my-device.pit        # read its partition table, then restart it
odinrs inspect AP_*.tar.md5            # verify checksums and list the images

# See what would happen, without a device
odinrs flash --ap AP_*.tar.md5 --only boot --dry-run my-device.pit

# Restore only the stock boot image
odinrs flash --ap AP_*.tar.md5 --only boot --model SM-T220

# Write a single image
odinrs flash --partition boot=boot.img

# The download as it is. HOME_CSC is chosen, so your data stays
odinrs flash --zip SM-T220_firmware.zip --allow-bootloader
```

Full firmware takes `--bl`, `--ap`, `--cp` and `--csc`. It shows the plan and waits for you to type `flash`.
Add `-v` to any command to see every step with its time.

A compressed zip is unpacked next to itself, so it needs that much free space. The space is freed when OdinRS exits.

## Restarting the device

If the device is on with USB debugging enabled, OdinRS can restart it for you. The app has
the buttons on its **Device** page. This needs `adb`, from Android's platform-tools.

```bash
odinrs reboot download     # or: recovery, fastboot, android
```

To leave Download Mode, press **Exit Download Mode** in the app, or run `odinrs reboot android`. If the device doesn't answer,
hold Volume Down and Power for about 10 seconds.

Only a Samsung device on the USB cable is ever restarted, never one that adb reaches over the network. Fastboot depends
on the recovery, and most Samsung ones don't have it.

## Backing up

```bash
odinrs backup ~/Backups                # everything a firmware package can't bring back
odinrs backup ~/Backups --only efs     # one partition
```

This runs while the device is on, because Download Mode can't read partitions. It needs USB debugging and **root**. In the
app, open **Back up**.

Each copy is compared with the device before it's kept. Large system partitions are left out unless you add `--all`.
Photos, apps and other personal files are not included: their partition is encrypted, so a copy would be no use. Keep the folder private: it
can hold your IMEI.

In the app you choose what to copy before it starts. Tick everything for a full copy of the device's software.

Checksums are saved after each partition, so if a backup is interrupted, the finished ones can still be restored. OdinRS
asks before it stops a backup, won't close while it's writing to a device, and keeps a Mac awake during both. Closing the lid,
pulling the cable or forcing the app to quit still interrupts it.

### Restoring

Open **Restore** in the app, or run:

```bash
odinrs flash --backup ~/Backups/SM-T220_backup_...               # boot, recovery and the Android system
odinrs flash --backup ~/Backups/SM-T220_backup_... --only efs --allow-device-data
```

Everything is written in one go, after its checksums are confirmed. Device data and the bootloader are only written if you
ask for them. Use a backup only on the device it came from. **Restoring hasn't been tried on a real device yet.**

## Checking the device

```bash
odinrs info                                                # its model, installed build and region
odinrs flash --ap AP_*.tar.md5 --check-device              # stop if the firmware is for another model
odinrs flash --ap AP_*.tar.md5 --current-build T220XXU8EXH2   # only warn about a downgrade
```

> [!NOTE]
> **`info` and `--check-device` haven't been tried on a real device yet.** They are off unless you ask for them,
> because an SM-A075F is reported to refuse to connect after answering. Nothing is written then: enter Download Mode again and leave the option out.

A downgrade is spotted by the bootloader version in the build name, the 8 in T220XXU**8**EXH2.

## Reports

Each flash that reaches the device leaves a text file with the files, plan, result and timed log. It holds no serial
number and no folder names. Find them with **Log > Show reports**, or in:

| System | Folder |
|---|---|
| macOS | `~/Library/Application Support/OdinRS/reports` |
| Linux | `~/.local/share/odinrs/reports` |
| Windows | `%LOCALAPPDATA%\OdinRS\reports` |

Set `ODINRS_HOME` to keep them somewhere else.

## For AI agents and scripts

Add `--json` to any command for a single JSON object on stdout. `odinrs agent-guide` prints the full guide,
which is also a ready-made skill: [`skills/odinrs/SKILL.md`](skills/odinrs/SKILL.md).

Without a person at the keyboard, OdinRS writes only a plan that was already reviewed. `--dry-run` gives the
plan an id, and `flash --confirm <id>` stops if the files or the device differ from it. There is no `--yes`.

## Tested devices

| Device | Works | Not tried yet |
|---|---|---|
| Galaxy Tab A7 Lite (SM-T220), from macOS | Reading the partition table, writing `boot`, backing up | Full firmware, other partitions, restoring a backup |

Other models, and writing from Windows or Linux, haven't been tried on a real device yet. `odinrs detect` and `odinrs pit` write
nothing, so they're a safe way to start. Tried it on another device? [Tell us how it went](https://github.com/NikosBikas/odinrs/issues).

## What it refuses to do

- Write a damaged or incomplete package. Checksums and LZ4 data are checked before anything is sent.
- Mix packages for different models, or write an image that's too big for its partition.
- Write the bootloader without `--allow-bootloader`.
- Erase personal data without `--allow-wipe`. That includes a plain `CSC`; use `HOME_CSC` to keep your data.
- Overwrite data unique to the device, such as its IMEI, without `--allow-device-data`.
- Change the partition table. There is no option for it.

The `--model` check compares file names. `--check-device` asks the device itself.

## Connecting

| System | How it connects | You need |
|---|---|---|
| macOS | Serial port or USB directly, whichever is there | Nothing |
| Linux | USB directly | Permission for the USB device (a udev rule, or root) |
| Windows | Serial port, or WinUSB | Samsung's USB driver |

Choose with `--transport serial|usb` and `--port`.

**No answer to the handshake?** Download Mode answers only once. Hold the power button until the device
turns off, enter Download Mode again and retry.

## Development

```bash
./packaging/macos.sh --install                           # build and install the Mac app
cargo run --release --features gui --bin odinrs-gui      # run the app on Windows or Linux
cargo test --all-features
cargo clippy --all-targets --all-features -- -D warnings
SHOTS=some-folder cargo test --all-features --test gui   # pictures of every screen
./packaging/icon.sh                                      # redraw the icon sizes
```

## License

OdinRS is free and open source under the [MIT License](LICENSE). [NOTICE](NOTICE) covers the protocol code, and the Geist font
has [its own license](assets/fonts/OFL.txt).

OdinRS is an independent project. It is not made, endorsed or supported by Samsung. Samsung, Odin and Galaxy are names of
their owners, used only to describe compatibility.

<p align="center">
  Made by <b>Nikolaos Bikas</b>, <a href="https://thecreators.gr">The Creators Digital Agency</a>.
</p>
