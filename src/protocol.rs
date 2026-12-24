//! The Download Mode protocol. Packet layouts and sequencing follow Heimdall
//! (MIT, see NOTICE).
//!
//! Sizes are 64-bit throughout. In 32 bits an image over 4 GiB (often `super.img`)
//! would be cut short and still be reported as written.

use std::io::Read;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};

use crate::device::DeviceInfo;
use crate::pit::{Entry, Pit};
use crate::transport::Transport;

const PACKET: usize = 1024;
const PIT_PART: usize = 500;
const MAX_PIT: usize = 1 << 20;
const TIMEOUT: Duration = Duration::from_secs(10);

const SESSION: u32 = 0x64;
const PIT: u32 = 0x65;
const TRANSFER: u32 = 0x66;
const END: u32 = 0x67;
const FILE_PART: u32 = 0x00;

/// Told about each step as it happens.
pub type Log<'a> = &'a dyn Fn(String);

fn no_log(_: String) {}

fn mib(bytes: u64) -> String {
    format!("{:.1} MiB", bytes as f64 / 1_048_576.0)
}

/// Ask what the device is, before the handshake.
///
/// On at least one model (SM-A075F, by its author's account) the device then
/// refuses the handshake until Download Mode is entered again, while other tools
/// flash straight after asking. So this is only done when the person wants it.
pub fn ask_device(link: &mut dyn Transport, log: Log) -> Result<DeviceInfo> {
    log("Asking the device what it is".into());
    link.write(b"DVIF", TIMEOUT)?;
    let mut answer = Vec::new();
    for nudge in [false, true] {
        if nudge {
            // Some devices wait for an empty packet before they answer.
            link.send_empty();
        }
        // The answer can arrive in pieces, with no length up front.
        let mut wait = Duration::from_millis(1500);
        while answer.len() < 4096
            && let Ok(more) = link.read(1, 512, wait)
        {
            answer.extend(more);
            wait = Duration::from_millis(200);
        }
        if !answer.is_empty() {
            break;
        }
    }
    let info = DeviceInfo::parse(&answer).context(
        "the device didn't say what it is. Enter Download Mode again and continue without asking it",
    )?;
    for (name, value) in info.fields() {
        log(format!("{name}: {value}"));
    }
    Ok(info)
}

fn handshake(link: &mut dyn Transport, log: Log) -> Result<()> {
    let once = |link: &mut dyn Transport, timeout| -> Result<()> {
        link.write(b"ODIN", timeout)?;
        let hello = link.read(4, 4, timeout)?;
        ensure!(
            hello == b"LOKE",
            "the device answered, but not with the Download Mode handshake"
        );
        Ok(())
    };
    let mut attempt = 0;
    let mut result = Err(anyhow::anyhow!("the connection couldn't be prepared"));
    let mut can_retry = link.rearm(0);
    if !can_retry {
        log("Handshake".into());
        result = once(link, TIMEOUT);
    }
    while can_retry {
        log(format!("Handshake, attempt {}", attempt + 1));
        result = once(link, Duration::from_secs(2));
        if result.is_ok() {
            if attempt > 0 {
                // An earlier attempt's answer may still be on its way.
                let _ = link.read(1, 4, Duration::from_millis(200));
            }
            break;
        }
        attempt += 1;
        can_retry = link.rearm(attempt);
    }
    result.context(
        "no answer to the handshake. Download Mode answers only once, so hold the power \
         button until the device turns off, enter Download Mode again and retry",
    )
}

pub struct Session<'a> {
    link: &'a mut dyn Transport,
    log: Log<'a>,
    part_size: usize,
    parts_per_sequence: usize,
    write_timeout: Duration,
}

impl<'a> Session<'a> {
    pub fn begin(link: &'a mut dyn Transport) -> Result<Self> {
        Self::begin_logged(link, &no_log)
    }

    pub fn begin_logged(link: &'a mut dyn Transport, log: Log<'a>) -> Result<Self> {
        handshake(link, log)?;

        let mut s = Self {
            link,
            log,
            part_size: 128 << 10,
            parts_per_sequence: 240,
            write_timeout: Duration::from_secs(30),
        };
        // We offer the highest protocol version; the bootloader answers with its own
        // in the upper half. Before version 2 the transfer size is fixed.
        let version = s.command(SESSION, &[0, i32::MAX as u32], TIMEOUT)? >> 16;
        if version >= 2 {
            let size = 1 << 20;
            let refused = s.command(SESSION, &[5, size], TIMEOUT)?;
            ensure!(
                refused == 0,
                "the device refused the transfer size (code {refused})"
            );
            s.part_size = size as usize;
            s.parts_per_sequence = 30;
            s.write_timeout = Duration::from_secs(120);
        }
        log(format!(
            "Connected: protocol {version}, sending {} KiB at a time",
            s.part_size >> 10
        ));
        Ok(s)
    }

    fn send(&mut self, kind: u32, args: &[u32]) -> Result<()> {
        let mut packet = [0u8; PACKET];
        for (slot, v) in packet
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(std::iter::once(&kind).chain(args))
        {
            slot.copy_from_slice(&v.to_le_bytes());
        }
        self.link.write(&packet, TIMEOUT)
    }

    fn reply(&mut self, kind: u32, timeout: Duration) -> Result<u32> {
        let r = self.link.read(8, 8, timeout)?;
        let word = |i: usize| u32::from_le_bytes([r[i], r[i + 1], r[i + 2], r[i + 3]]);
        if word(0) != kind {
            bail!(
                "the device reported an error (reply {:#x}, code {})",
                word(0),
                word(4) as i32
            );
        }
        Ok(word(4))
    }

    fn command(&mut self, kind: u32, args: &[u32], timeout: Duration) -> Result<u32> {
        self.send(kind, args)?;
        self.reply(kind, timeout)
    }

    /// The raw partition table, for saving to disk.
    pub fn read_pit(&mut self) -> Result<Vec<u8>> {
        let size = self.command(PIT, &[1], TIMEOUT)? as usize;
        ensure!(
            (1..=MAX_PIT).contains(&size),
            "the device reported a {size}-byte partition table"
        );
        let mut data = Vec::with_capacity(size);
        for part in 0..size.div_ceil(PIT_PART) {
            self.send(PIT, &[2, part as u32])?;
            let want = PIT_PART.min(size - data.len());
            data.extend(self.link.read(want, PIT_PART, TIMEOUT)?);
        }
        data.truncate(size); // the last part may be padded
        self.link.recv_empty();
        self.command(PIT, &[3], TIMEOUT)?;
        let pit = Pit::parse(&data)?;
        (self.log)(format!(
            "Partition table read: {} entries, {size} bytes",
            pit.entries.len()
        ));
        Ok(data)
    }

    /// Leaves Download Mode without writing anything.
    pub fn leave(link: &'a mut dyn Transport, log: Log<'a>) -> Result<()> {
        Self::begin_logged(link, log)?.end(true)
    }

    /// Announce the size of everything that will be flashed.
    pub fn announce(&mut self, total: u64) -> Result<()> {
        // Older bootloaders read only the low half; the rest of the packet is zero anyway.
        let code = self.command(SESSION, &[2, total as u32, (total >> 32) as u32], TIMEOUT)?;
        ensure!(code == 0, "the device refused the total size (code {code})");
        (self.log)(format!("Announced {} in total", mib(total)));
        Ok(())
    }

    /// Write `size` bytes from `data` to the partition described by `entry`.
    pub fn flash(
        &mut self,
        entry: &Entry,
        data: &mut dyn Read,
        size: u64,
        progress: &mut dyn FnMut(u64),
    ) -> Result<()> {
        ensure!(size > 0, "nothing to write");
        let name = &entry.partition;
        (self.log)(format!("Writing {name}, {}", mib(size)));
        let start = Instant::now();
        self.command(TRANSFER, &[0], TIMEOUT)?;
        let sequence = (self.part_size * self.parts_per_sequence) as u64;
        let mut sent = 0u64;
        let mut part = vec![0u8; self.part_size];
        while sent < size {
            let bytes = sequence.min(size - sent);
            let parts = bytes.div_ceil(self.part_size as u64);
            self.command(
                TRANSFER,
                &[2, (parts * self.part_size as u64) as u32],
                TIMEOUT,
            )?;
            let mut left = bytes;
            for index in 0..parts as u32 {
                let n = left.min(self.part_size as u64) as usize;
                data.read_exact(&mut part[..n])
                    .context("the image ended too early")?;
                part[n..].fill(0);
                if index > 0 {
                    self.link.send_empty();
                }
                self.link.write(&part, self.write_timeout)?;
                let got = self.reply(FILE_PART, self.write_timeout)?;
                ensure!(
                    got == index,
                    "the device confirmed part {got} instead of {index}"
                );
                left -= n as u64;
                progress(sent + bytes - left);
            }
            sent += bytes;
            let last = u32::from(sent == size);
            let bytes = bytes as u32;
            self.link.send_empty();
            if entry.binary_type == 1 {
                self.send(TRANSFER, &[3, 1, bytes, 1, entry.device_type, last])?;
            } else {
                self.send(
                    TRANSFER,
                    &[3, 0, bytes, 0, entry.device_type, entry.id, last],
                )?;
            }
            self.link.send_empty();
            // The device writes to storage here, which can take a while.
            self.reply(TRANSFER, self.write_timeout)
                .with_context(|| format!("writing {name} failed"))?;
            let speed = sent as f64 / 1_048_576.0 / start.elapsed().as_secs_f64().max(0.001);
            (self.log)(if last == 1 {
                format!(
                    "{name} written in {:.1} s, {speed:.0} MiB/s",
                    start.elapsed().as_secs_f64()
                )
            } else {
                format!("{name}: {} of {}, {speed:.0} MiB/s", mib(sent), mib(size))
            });
        }
        Ok(())
    }

    pub fn end(mut self, reboot: bool) -> Result<()> {
        self.command(END, &[0], TIMEOUT)?;
        (self.log)("Session closed".into());
        if reboot {
            (self.log)("Restarting the device".into());
            self.send(END, &[1])?;
            // The device may restart before its answer gets out.
            let _ = self.reply(END, Duration::from_secs(3));
        }
        Ok(())
    }
}
