//! Two ways to reach the device.
//!
//! * `Serial`: Download Mode shows up as a serial port. macOS (built-in driver)
//!   and Windows (Samsung's driver) both expose it this way.
//! * `Usb`: raw bulk transfers. Used on Linux, where the kernel driver can be
//!   detached, and on Windows with WinUSB.

use std::io::{Read, Write};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};
use nusb::MaybeFuture;
use nusb::transfer::{Buffer, Bulk, Direction, In, Out};
use serialport::{SerialPort, SerialPortType};

const SAMSUNG: u16 = 0x04e8;
/// Product IDs used in Download Mode.
const DOWNLOAD_MODE: [u16; 3] = [0x685d, 0x6601, 0x68c3];

pub trait Transport {
    fn write(&mut self, data: &[u8], timeout: Duration) -> Result<()>;
    /// Read one reply of `min..=max` bytes.
    fn read(&mut self, min: usize, max: usize, timeout: Duration) -> Result<Vec<u8>>;
    /// The bootloader expects zero-length USB packets at some points. They have
    /// no equivalent on a serial port, and failing to send one isn't an error.
    fn send_empty(&mut self) {}
    fn recv_empty(&mut self) {}
    /// Wake a device that ignores the handshake. Returns false when there is
    /// nothing (more) to try.
    fn rearm(&mut self, _attempt: u32) -> bool {
        false
    }
}

pub struct Serial(Box<dyn SerialPort>);

impl Serial {
    pub fn open(path: &str) -> Result<Self> {
        let port = serialport::new(path, 115_200)
            .timeout(Duration::from_millis(100))
            .open()
            .with_context(|| format!("can't open serial port {path}"))?;
        Ok(Self(port))
    }

    pub fn from_port(port: Box<dyn SerialPort>) -> Self {
        Self(port)
    }
}

fn is_wait(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::{Interrupted, TimedOut, WouldBlock};
    matches!(e.kind(), Interrupted | TimedOut | WouldBlock)
}

impl Transport for Serial {
    fn write(&mut self, mut data: &[u8], timeout: Duration) -> Result<()> {
        let deadline = Instant::now() + timeout;
        while !data.is_empty() {
            match self.0.write(data) {
                Ok(0) => bail!("the serial port closed"),
                Ok(n) => data = &data[n..],
                Err(e) if is_wait(&e) => {
                    ensure!(Instant::now() < deadline, "timed out sending to the device");
                }
                Err(e) => return Err(e).context("sending to the device failed"),
            }
        }
        Ok(())
    }

    fn read(&mut self, min: usize, max: usize, timeout: Duration) -> Result<Vec<u8>> {
        let deadline = Instant::now() + timeout;
        let mut buf = vec![0u8; max];
        let mut n = 0;
        while n < max {
            // A serial port has no message boundaries: once we have enough, only
            // take what is already arriving.
            if n >= min && self.0.bytes_to_read().unwrap_or(0) == 0 {
                std::thread::sleep(Duration::from_millis(5));
                if self.0.bytes_to_read().unwrap_or(0) == 0 {
                    break;
                }
            }
            match self.0.read(&mut buf[n..]) {
                Ok(0) => bail!("the device disconnected"),
                Ok(k) => n += k,
                Err(e) if is_wait(&e) => {
                    ensure!(
                        Instant::now() < deadline,
                        "the device didn't answer in time"
                    );
                }
                Err(e) => return Err(e).context("reading from the device failed"),
            }
        }
        buf.truncate(n);
        Ok(buf)
    }
}

struct Link {
    device: nusb::Device,
    input: nusb::Endpoint<Bulk, In>,
    output: nusb::Endpoint<Bulk, Out>,
}

pub struct Usb {
    /// Empty only while (or after failing at) reconnecting.
    link: Option<Link>,
    /// Real data that arrived while we were waiting for an empty packet.
    early: Vec<u8>,
}

const EMPTY_TIMEOUT: Duration = Duration::from_millis(100);

impl Link {
    fn open(info: &nusb::DeviceInfo) -> Result<Self> {
        const CDC_DATA: u8 = 0x0a;
        let device = info.open().wait().context("can't open the USB device")?;
        let config = device.active_configuration()?;
        let (number, alt, input, output) = config
            .interface_alt_settings()
            .filter(|i| i.class() == CDC_DATA)
            .find_map(|i| {
                let find = |d| {
                    i.endpoints()
                        .find(|e| e.direction() == d)
                        .map(|e| e.address())
                };
                Some((
                    i.interface_number(),
                    i.alternate_setting(),
                    find(Direction::In)?,
                    find(Direction::Out)?,
                ))
            })
            .ok_or_else(|| anyhow!("this USB device has no Download Mode interface"))?;
        let interface = device
            .detach_and_claim_interface(number)
            .wait()
            .context("another driver is holding the USB interface")?;
        if alt != 0 {
            interface.set_alt_setting(alt).wait()?;
        }
        Ok(Self {
            input: interface.endpoint(input)?,
            output: interface.endpoint(output)?,
            device,
        })
    }
}

impl Usb {
    fn open(info: &nusb::DeviceInfo) -> Result<Self> {
        Ok(Self {
            link: Some(Link::open(info)?),
            early: Vec::new(),
        })
    }

    fn link(&mut self) -> Result<&mut Link> {
        self.link
            .as_mut()
            .ok_or_else(|| anyhow!("the device disconnected"))
    }

    /// Reset the port and connect again once the device is back.
    fn reconnect(&mut self) -> Result<()> {
        let old = self.link.take();
        if let Some(l) = old {
            l.device.reset().wait()?;
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            std::thread::sleep(Duration::from_millis(500));
            if let [only] = usb_devices()?.as_slice()
                && let Ok(link) = Link::open(only)
            {
                self.link = Some(link);
                return Ok(());
            }
            ensure!(
                Instant::now() < deadline,
                "the device didn't come back after a USB reset"
            );
        }
    }

    fn receive(&mut self, max: usize, timeout: Duration) -> Result<Vec<u8>> {
        // Requests must be a multiple of the packet size.
        let input = &mut self.link()?.input;
        let packet = input.max_packet_size();
        let len = max.max(1).div_ceil(packet) * packet;
        let done = input.transfer_blocking(Buffer::new(len), timeout);
        let data = done.buffer[..done.actual_len].to_vec();
        match done.status {
            Err(e) if data.is_empty() => Err(anyhow!("the device didn't answer: {e}")),
            _ => Ok(data),
        }
    }
}

impl Transport for Usb {
    fn write(&mut self, data: &[u8], timeout: Duration) -> Result<()> {
        let done = self
            .link()?
            .output
            .transfer_blocking(Buffer::from(data), timeout);
        done.status
            .map_err(|e| anyhow!("sending to the device failed: {e}"))?;
        ensure!(
            done.actual_len == data.len(),
            "the device accepted only part of the data"
        );
        Ok(())
    }

    fn read(&mut self, min: usize, max: usize, timeout: Duration) -> Result<Vec<u8>> {
        let deadline = Instant::now() + timeout;
        let mut data = std::mem::take(&mut self.early);
        while data.len() < min {
            let left = deadline.saturating_duration_since(Instant::now());
            ensure!(!left.is_zero(), "the device didn't answer in time");
            data.extend(self.receive(max - data.len(), left)?);
        }
        if data.len() > max {
            self.early = data.split_off(max);
        }
        Ok(data)
    }

    fn send_empty(&mut self) {
        if let Ok(l) = self.link() {
            let _ = l.output.transfer_blocking(Buffer::new(0), EMPTY_TIMEOUT);
        }
    }

    /// Some bootloaders ignore us until the endpoints are cleared, others until
    /// the port is reset (seen on Linux with SM-T500, SM-S911B and SM-A325F).
    fn rearm(&mut self, attempt: u32) -> bool {
        self.early.clear();
        match attempt {
            0 | 1 | 3 => self.link().is_ok_and(|l| {
                let _ = l.output.clear_halt().wait();
                let _ = l.input.clear_halt().wait();
                true
            }),
            2 => self.reconnect().is_ok(),
            _ => false,
        }
    }

    fn recv_empty(&mut self) {
        if self.early.is_empty()
            && let Ok(data) = self.receive(1, EMPTY_TIMEOUT)
        {
            self.early = data;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Kind {
    Auto,
    Serial,
    Usb,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Download,
    /// Switched on normally.
    Android,
}

/// Whether the device offers adb, which it does only with USB debugging on.
pub fn has_adb(interfaces: &[(u8, u8, u8)]) -> bool {
    interfaces.iter().any(|i| matches!(i, (0xff, 0x42, _)))
}

fn interfaces(device: &nusb::DeviceInfo) -> Vec<(u8, u8, u8)> {
    device
        .interfaces()
        .map(|i| (i.class(), i.subclass(), i.protocol()))
        .collect()
}

/// What a Samsung device is doing, from its product ID and the class, subclass
/// and protocol of its interfaces. The ID alone isn't enough: an SM-T220 with a
/// generic system image has the Download Mode ID while running Android.
pub fn mode(product: u16, interfaces: &[(u8, u8, u8)]) -> Option<Mode> {
    const CDC_DATA: u8 = 0x0a;
    let file_transfer = interfaces.iter().any(|i| i.0 == 0x06);
    if has_adb(interfaces) || file_transfer {
        return Some(Mode::Android);
    }
    if !DOWNLOAD_MODE.contains(&product) {
        return None;
    }
    // Windows lists only what its drivers claimed, so a gap there proves nothing.
    let complete = !cfg!(windows) && !interfaces.is_empty();
    if complete && !interfaces.iter().any(|i| i.0 == CDC_DATA) {
        return Some(Mode::Android);
    }
    Some(Mode::Download)
}

fn samsung_devices() -> Result<Vec<(Mode, nusb::DeviceInfo)>> {
    Ok(nusb::list_devices()
        .wait()
        .context("can't list USB devices")?
        .filter(|d| d.vendor_id() == SAMSUNG)
        .filter_map(|d| Some((mode(d.product_id(), &interfaces(&d))?, d)))
        .collect())
}

/// Samsung devices that are switched on instead of in Download Mode.
pub fn android_devices() -> Result<Vec<nusb::DeviceInfo>> {
    in_mode(Mode::Android)
}

/// How many devices are switched on, and whether all have USB debugging on.
pub fn android_state() -> (usize, bool) {
    let devices = android_devices().unwrap_or_default();
    let debugging = devices.iter().all(|d| has_adb(&interfaces(d)));
    (devices.len(), debugging && !devices.is_empty())
}

pub fn running_android() -> usize {
    android_devices().map_or(0, |d| d.len())
}

fn in_mode(wanted: Mode) -> Result<Vec<nusb::DeviceInfo>> {
    Ok(samsung_devices()?
        .into_iter()
        .filter(|(mode, _)| *mode == wanted)
        .map(|(_, d)| d)
        .collect())
}

pub const NOT_IN_DOWNLOAD_MODE: &str =
    "the device is on, but not in Download Mode. Turn it off, then enter Download Mode";

/// Serial ports that belong to a device in Download Mode.
pub fn serial_ports() -> Vec<String> {
    // A port has the same ID in both modes, so ask USB which one this is.
    if running_android() > 0 && usb_devices().is_ok_and(|d| d.is_empty()) {
        return Vec::new();
    }
    let mut ports: Vec<String> = serialport::available_ports()
        .unwrap_or_default()
        .into_iter()
        .filter(|p| {
            matches!(&p.port_type, SerialPortType::UsbPort(u)
                if u.vid == SAMSUNG && DOWNLOAD_MODE.contains(&u.pid))
        })
        .map(|p| p.port_name)
        // macOS lists every port twice; the tty.* one blocks on open.
        .filter(|n| !n.starts_with("/dev/tty."))
        .collect();
    ports.sort();
    ports.dedup();
    ports
}

/// Devices in Download Mode.
pub fn usb_devices() -> Result<Vec<nusb::DeviceInfo>> {
    in_mode(Mode::Download)
}

pub fn connect(kind: Kind, port: Option<&str>) -> Result<Box<dyn Transport>> {
    if let Some(port) = port {
        ensure!(kind != Kind::Usb, "--port is for serial connections");
        return Ok(Box::new(Serial::open(port)?));
    }
    let (ports, devices) = (serial_ports(), usb_devices()?);
    if ports.is_empty() && devices.is_empty() && running_android() > 0 {
        bail!("{NOT_IN_DOWNLOAD_MODE}");
    }
    ensure!(
        !ports.is_empty() || !devices.is_empty(),
        "no device in Download Mode found. Check the cable and the screen on the device."
    );
    // Never guess which device to write to.
    ensure!(
        devices.len() <= 1,
        "more than one device is in Download Mode. Connect only one."
    );
    let serial = match kind {
        Kind::Serial => true,
        Kind::Usb => false,
        Kind::Auto => !cfg!(target_os = "linux") && !ports.is_empty(),
    };
    if serial {
        match ports.as_slice() {
            [one] => Ok(Box::new(Serial::open(one)?)),
            [] => bail!("the device is connected but has no serial port"),
            _ => bail!(
                "several serial ports match, pick one with --port: {}",
                ports.join(", ")
            ),
        }
    } else {
        let device = devices
            .first()
            .ok_or_else(|| anyhow!("no USB device in Download Mode found"))?;
        Ok(Box::new(Usb::open(device)?))
    }
}
