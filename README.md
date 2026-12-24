# OdinRS

Flash Samsung devices in Download Mode from macOS, Linux and Windows. An Odin alternative written in Rust. Not affiliated with Samsung.

> [!WARNING]
> **Tried on one device so far, an SM-T220 from macOS over USB.** Writing `boot` worked both times: the tablet
> started, and `boot` read back identical to the file. Every partition size that could be compared matched Android's own.
> Backing up works on it too, and every copy matched the device.
> Not tried on a real device: full firmware, any other partition or model, and writing from Windows or Linux.
> Start with `detect` and `pit`, which write nothing. Flashing the wrong firmware can permanently damage a device.

## The app

![OdinRS with a device connected and an AP file added](site/img/files.png)

**[Download it](https://github.com/NikosBikas/odinrs/releases)** for macOS, Windows or Linux. Each download has the app and the `odinrs` command.

- **macOS** (11 or later, Apple silicon and Intel): move OdinRS to Applications and open it. Apple hasn't checked this app,
  so the first time macOS stops it. Open System Settings, Privacy & Security, and choose **Open Anyway**.
- **Windows** (10 or later, 64-bit): unzip it and open `odinrs-gui.exe`. SmartScreen may warn you: choose More info, Run anyway.
- **Linux** (64-bit Intel or AMD): unpack it and run `./odinrs-gui`.

The slots are Odin's: BL, AP, CP, CSC and USERDATA. Drop in the firmware zip or its files, press Start, read the
plan, then write. **One partition** takes a single image out of a full package.

From the top right: **Guide**, a live **Log** of every step that can show only the problems, and **Options** with the theme, colour and extra checks.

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

[MIT](LICENSE). The notice in [NOTICE](NOTICE) covers the protocol code, and the Geist font has
[its own license](assets/fonts/OFL.txt).
