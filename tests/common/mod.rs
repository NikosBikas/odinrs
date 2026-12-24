//! A simulated device. It is strict: anything out of order panics.
#![allow(dead_code)]

use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use anyhow::{Result, ensure};
use odinrs::transport::Transport;

pub struct Part<'a>(pub u32, pub &'a str, pub &'a str, pub u32);

/// Build a partition table: (id, partition, filename, 512-byte blocks).
pub fn pit(parts: &[Part]) -> Vec<u8> {
    let mut d = Vec::new();
    d.extend(0x1234_9876u32.to_le_bytes());
    d.extend((parts.len() as u32).to_le_bytes());
    d.extend(b"COM_TAR2MT6765\0\0\0\0\0\0");
    for Part(id, name, file, blocks) in parts {
        let mut e = [0u8; 132];
        e[4..8].copy_from_slice(&2u32.to_le_bytes());
        e[8..12].copy_from_slice(&id.to_le_bytes());
        e[24..28].copy_from_slice(&blocks.to_le_bytes());
        e[36..36 + name.len()].copy_from_slice(name.as_bytes());
        e[68..68 + file.len()].copy_from_slice(file.as_bytes());
        d.extend(e);
    }
    d
}

/// An answer in the format documented for real devices.
pub const T220: &str = "@#MODEL=SM-T220;UN=CSECRETSERIAL;CAPA=32;VENDOR=SAMSUNG;FWVER=0800;PRODUCT=GX6BMB;SALES=EUX;VER=T220XXU8EXH2;DID=1;TMU_TEMP=30;@#";

/// A zip of (name, content, compressed).
pub fn zip(path: &std::path::Path, files: &[(&str, Vec<u8>, bool)]) {
    use std::io::Write;
    let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for (name, data, compressed) in files {
        let method = if *compressed {
            zip::CompressionMethod::Deflated
        } else {
            zip::CompressionMethod::Stored
        };
        let options = zip::write::SimpleFileOptions::default().compression_method(method);
        z.start_file(*name, options).unwrap();
        z.write_all(data).unwrap();
    }
    z.finish().unwrap();
}

#[derive(PartialEq, Debug, Clone, Copy)]
enum Expect {
    Hello,
    Command,
    Data,
}

pub struct Sim {
    pub pit: Vec<u8>,
    pub version: u32,
    /// Bytes stored per partition id. Only counted when `keep` is false.
    pub flash: HashMap<u32, Vec<u8>>,
    pub written: HashMap<u32, u64>,
    pub keep: bool,
    pub total: u64,
    pub ended: bool,
    pub rebooted: bool,
    pub fail_writes: bool,
    pub failed: bool,
    /// The answer to DVIF. None: stays silent.
    pub info: Option<&'static str>,
    /// As reported for the SM-A075F: no handshake after answering DVIF.
    pub locks_after_info: bool,
    pub asked: bool,
    expect: Expect,
    part_size: usize,
    in_file: bool,
    sequence: Vec<u8>,
    sequence_len: usize,
    received: usize,
    out: VecDeque<u8>,
}

impl Sim {
    pub fn new(pit: Vec<u8>) -> Self {
        Self {
            pit,
            version: 3,
            flash: HashMap::new(),
            written: HashMap::new(),
            keep: true,
            total: 0,
            ended: false,
            rebooted: false,
            fail_writes: false,
            failed: false,
            info: None,
            locks_after_info: false,
            asked: false,
            expect: Expect::Hello,
            part_size: 128 << 10,
            in_file: false,
            sequence: vec![],
            sequence_len: 0,
            received: 0,
            out: VecDeque::new(),
        }
    }

    /// How many bytes make up the next message from the host.
    pub fn next_len(&self) -> usize {
        match self.expect {
            Expect::Hello => 4,
            Expect::Command => 1024,
            Expect::Data => self.part_size,
        }
    }

    pub fn take_output(&mut self) -> Vec<u8> {
        self.out.drain(..).collect()
    }

    fn answer(&mut self, kind: u32, value: u32) {
        self.out.extend(kind.to_le_bytes());
        self.out.extend(value.to_le_bytes());
    }

    pub fn message(&mut self, m: &[u8]) {
        assert_eq!(
            m.len(),
            self.next_len(),
            "wrong message size for {:?}",
            self.expect
        );
        match self.expect {
            Expect::Hello if m == b"DVIF" => {
                self.asked = true;
                self.out.extend(self.info.unwrap_or("").bytes());
            }
            Expect::Hello if self.asked && self.locks_after_info => {}
            Expect::Hello => {
                assert_eq!(m, b"ODIN");
                self.out.extend(b"LOKE");
                self.expect = Expect::Command;
            }
            Expect::Data => {
                if self.keep {
                    self.sequence.extend(m);
                }
                let index = self.received / self.part_size;
                self.received += m.len();
                if self.received == self.sequence_len {
                    self.expect = Expect::Command;
                }
                self.answer(0, index as u32);
            }
            Expect::Command => {
                let w = |i: usize| u32::from_le_bytes(m[i * 4..i * 4 + 4].try_into().unwrap());
                self.command(w(0), w(1), &w);
            }
        }
    }

    fn command(&mut self, kind: u32, request: u32, w: &dyn Fn(usize) -> u32) {
        assert!(
            !self.ended || (kind, request) == (0x67, 1),
            "command after the session ended"
        );
        match (kind, request) {
            (0x64, 0) => self.answer(kind, self.version << 16),
            (0x64, 5) => {
                assert!(self.version >= 2);
                self.part_size = w(2) as usize;
                self.answer(kind, 0);
            }
            (0x64, 2) => {
                self.total = u64::from(w(2)) | u64::from(w(3)) << 32;
                self.answer(kind, 0);
            }
            (0x65, 1) => self.answer(kind, self.pit.len() as u32),
            (0x65, 2) => {
                let at = w(2) as usize * 500;
                let end = (at + 500).min(self.pit.len());
                self.out.extend(&self.pit[at..end]);
            }
            (0x65, 3) => self.answer(kind, 0),
            (0x66, 0) => {
                assert!(!self.in_file, "new file before the last one finished");
                assert!(self.total > 0, "total size was never announced");
                self.in_file = true;
                self.answer(kind, 0);
            }
            (0x66, 2) => {
                assert!(self.in_file);
                self.sequence_len = w(2) as usize;
                assert!(self.sequence_len > 0 && self.sequence_len.is_multiple_of(self.part_size));
                assert!(
                    self.sequence_len <= 30 << 20,
                    "sequence larger than the device buffer"
                );
                self.sequence.clear();
                self.received = 0;
                self.expect = Expect::Data;
                self.answer(kind, 0);
            }
            (0x66, 3) => {
                assert!(self.in_file);
                assert_eq!(w(2), 0, "modem images are not simulated");
                let (bytes, id, last) = (w(3) as usize, w(6), w(7) == 1);
                assert!(bytes <= self.sequence_len && bytes > self.sequence_len - self.part_size);
                if self.fail_writes {
                    self.failed = true;
                    self.answer(0xffff_ffff, -4i32 as u32);
                    return;
                }
                if self.keep {
                    self.flash
                        .entry(id)
                        .or_default()
                        .extend(&self.sequence[..bytes]);
                }
                *self.written.entry(id).or_default() += bytes as u64;
                self.in_file = !last;
                self.answer(kind, 0);
            }
            (0x67, 0) => {
                assert!(!self.in_file, "session ended in the middle of a file");
                self.ended = true;
                self.answer(kind, 0);
            }
            (0x67, 1) => {
                assert!(self.ended);
                self.rebooted = true;
                self.answer(kind, 0);
            }
            other => panic!("unexpected command {other:x?}"),
        }
    }
}

impl Transport for Sim {
    fn write(&mut self, data: &[u8], _: Duration) -> Result<()> {
        ensure!(
            self.out.is_empty(),
            "host wrote before reading the last answer"
        );
        self.message(data);
        Ok(())
    }
    fn read(&mut self, min: usize, max: usize, _: Duration) -> Result<Vec<u8>> {
        let n = self.out.len().min(max);
        ensure!(n >= min, "the device didn't answer in time");
        Ok(self.out.drain(..n).collect())
    }
}
