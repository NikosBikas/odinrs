# OdinRS

Flash Samsung devices in Download Mode from macOS, Linux and Windows. An Odin alternative written in Rust. Not affiliated with Samsung.

> [!WARNING]
> **Tried on one device so far, an SM-T220 from macOS over USB.** Writing `boot` worked both times: the tablet
> started, and `boot` read back identical to the file. Every partition size that could be compared matched Android's own.
> Not tried on a real device: full firmware, any other partition or model, and writing from Windows or Linux.
> Start with `detect` and `pit`, which write nothing. Flashing the wrong firmware can permanently damage a device.

## The app

![OdinRS with a device connected and an AP file added](site/img/files.png)

```bash
./packaging/macos.sh --install                        # macOS: builds and installs OdinRS.app
cargo run --release --features gui --bin odinrs-gui   # Windows and Linux
```

The slots are Odin's: BL, AP, CP, CSC and USERDATA. Drop the files in, press Start, read the plan, then write.
**One partition** takes a single image out of a full package. Guide, Log and Options open from the top right.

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
```

Full firmware takes `--bl`, `--ap`, `--cp` and `--csc`. It shows the plan and waits for you to type `flash`.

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

The model check compares file names. It can't ask the device which model it is.

## Connecting

| System | How it connects | You need |
|---|---|---|
| macOS | Serial port or USB directly, whichever is there | Nothing |
| Linux | USB directly | Permission for the USB device (a udev rule, or root) |
| Windows | Serial port, or WinUSB | Samsung's USB driver |

Choose with `--transport serial|usb` and `--port`.

**No answer to the handshake?** Download Mode answers only once. Hold the power button until the device
turns off, enter Download Mode again and retry.

## Lessons from other tools

| Problem | Here |
|---|---|
| Heimdall keeps sizes in 32 bits, so an image over 4 GiB is cut short but reported as written. Probably what's behind [OdinMac #4](https://github.com/h4rithd/OdinMac/issues/4). | 64-bit sizes, tested with a 4.5 GiB image |
| Uploading a partition table fails on some devices (also #4) | Never uploads one |
| Some devices ignore the first handshake until the connection is cleared or reset (odin4 [#281](https://github.com/Llucs/odin4/issues/281), [#284](https://github.com/Llucs/odin4/issues/284)) | Clears it and tries again, then resets USB once. Not yet confirmed on those devices |
| Archives with an image of 8 GiB or more are rejected (odin4 [#288](https://github.com/Llucs/odin4/issues/288)) | Read correctly, tested |
| Images with no matching partition are skipped with a warning (odin4 [#298](https://github.com/Llucs/odin4/issues/298)) | Stops and names every one |
| The handshake fails with no way forward ([OdinMac #3](https://github.com/h4rithd/OdinMac/issues/3)) | `detect` never uses up the handshake, and the error says how to recover |

## Development

```bash
cargo test --all-features
cargo clippy --all-targets --all-features -- -D warnings
SHOTS=some-folder cargo test --all-features --test gui   # pictures of every screen
./packaging/icon.sh                                      # redraw the icon sizes
```
