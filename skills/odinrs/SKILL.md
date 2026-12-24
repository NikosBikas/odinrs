---
name: odinrs
description: Check Samsung firmware packages, read a Samsung device's partition table, and flash devices in Download Mode with the odinrs command. Use when asked to flash, restore or recover a Samsung phone or tablet, or to inspect Odin .tar.md5 firmware.
---

# Using odinrs

A wrong write can permanently damage the device. Reading and checking is free; writing needs a person's approval.

## Rules

1. **Get explicit approval for the exact plan before `flash --confirm`.** Show the person the partitions, the
   files, the device model and the `plan_id`. Approval of one plan doesn't cover another.
2. **Never add `--allow-bootloader`, `--allow-wipe` or `--allow-device-data` to get past a refusal.** Explain the refusal and let the
   person decide. `--allow-wipe` erases their data. `--allow-device-data` can destroy the IMEI for good.
3. **Ask before restarting the device,** including `odinrs reboot`. `pit` and `flash` restart it when done.
4. **Never interrupt a running flash,** and don't put a timeout on it. A full firmware can take many minutes.
5. Prefer the smallest write: `--only boot` instead of a whole package.
6. Always pass `--model` with the exact model, e.g. `SM-T220`. It checks file names only, so also confirm the
   model with the person or with `adb shell getprop ro.product.model`.

7. Use `info` or `--check-device` only if the person agrees: some devices then refuse to connect until they enter
   Download Mode again. If the notes in a plan mention a downgrade, tell the person before asking for approval.
8. Before a risky write, suggest `odinrs backup FOLDER` (needs root and the device on in Android). Ask first: it copies
   the IMEI and other private data to this computer. Never upload or share it.
   Restore with `odinrs flash --backup FOLDER`, on the same device only.

## Steps

```bash
odinrs --json inspect AP_*.tar.md5                 # 1. check the files
odinrs --json detect                               # 2. is a device in Download Mode?
                                                   #    If it is on in Android: odinrs --json reboot download
odinrs --json pit --save device.pit                # 3. read its partition table, then it restarts
odinrs --json flash --ap AP_*.tar.md5 --only boot --model SM-T220 --dry-run device.pit   # 4. get plan_id
# 5. Show the plan to the person and wait for a yes. Put the device back in Download Mode.
odinrs --json flash --ap AP_*.tar.md5 --only boot --model SM-T220 --confirm PLAN_ID      # 6. write
```

`--zip FIRMWARE.zip` replaces `--bl --ap --cp --csc` and always picks HOME_CSC. A file given by its own option wins
over the one in the zip. `--current-build T220XXU8EXH2` (from `adb shell getprop ro.build.version.incremental`) adds a
note if the firmware is a downgrade.

Use the same files and options in steps 4 and 6. If anything differs, step 6 refuses and writes nothing.

Download Mode answers only one connection. After `pit`, or any `device_error`, the device has to leave
Download Mode and enter it again before the next command. `detect` doesn't use up the connection.

## Output

With `--json`, stdout is one object with `ok`. On failure it also has `code`, `error` and `written`. While
flashing, stderr has one object per line: `progress`, `unpacking`, and with `--verbose` also `log`. A finished flash
has `report`, the path of its saved report. Invalid options are reported as plain text, with exit code 2.

| Exit | `code` | `written` | What to do |
|---|---|---|---|
| 0 | | | Done |
| 1 | `failed` | `nothing` | Read `error`: often a file path |
| 2 | | | Fix the command |
| 3 | `no_connection` | `nothing` | Ask the person to check the cable and that the screen shows Download Mode |
| 4 | `refused` | `nothing` | A safety check stopped it. Report it, don't work around it |
| 5 | `device_error` | `nothing` | Re-enter Download Mode, then retry once |
| 6 | `partly_written` | `partial` | **Tell the person right away.** The device may not start. Keep it charged and go back to Download Mode; writing again needs a new approval |
| 7 | `not_closed` | `all` | Everything was sent. Ask the person to restart the device by hand |

If the command was killed or gave no output, treat the device as partly written.

`ok: true` after a flash means the device accepted the data, not that it starts. Check that it boots.
