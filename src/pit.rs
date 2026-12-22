//! The PIT: the device's own partition table. Only ever read, never written back.

use anyhow::{Result, bail, ensure};

const MAGIC: u32 = 0x1234_9876;
const HEADER: usize = 28;
const ENTRY: usize = 132;
const MAX_ENTRIES: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub binary_type: u32,
    pub device_type: u32,
    pub id: u32,
    pub block_start: u32,
    pub block_count: u32,
    pub partition: String,
    pub filename: String,
}

impl Entry {
    /// Partition capacity, when the storage type tells us the block size.
    pub fn capacity(&self) -> Option<u64> {
        let block = match self.device_type {
            2 => 512,  // eMMC
            8 => 4096, // UFS
            _ => return None,
        };
        (self.block_count != 0).then(|| u64::from(self.block_count) * block)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pit {
    /// Free-text header fields, usually a format name and the chipset.
    pub label: String,
    pub entries: Vec<Entry>,
}

fn u32_at(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}

fn text(d: &[u8]) -> String {
    let end = d.iter().position(|&b| b == 0).unwrap_or(d.len());
    d[..end]
        .iter()
        .map(|&b| {
            if (0x20..0x7f).contains(&b) {
                b as char
            } else {
                '?'
            }
        })
        .collect()
}

impl Pit {
    pub fn parse(data: &[u8]) -> Result<Self> {
        ensure!(data.len() >= HEADER, "partition table is too short");
        ensure!(
            u32_at(data, 0) == MAGIC,
            "this is not a PIT partition table"
        );
        let count = u32_at(data, 4) as usize;
        ensure!(
            (1..=MAX_ENTRIES).contains(&count),
            "partition table claims {count} entries"
        );
        if data.len() < HEADER + count * ENTRY {
            bail!(
                "partition table is cut short: {count} entries don't fit in {} bytes",
                data.len()
            );
        }
        let label = [text(&data[8..16]), text(&data[16..24])]
            .into_iter()
            .filter(|s| !s.is_empty() && !s.contains('?'))
            .collect::<Vec<_>>()
            .join(" ");
        let entries = data[HEADER..]
            .as_chunks::<ENTRY>()
            .0
            .iter()
            .take(count)
            .map(|e| Entry {
                binary_type: u32_at(e, 0),
                device_type: u32_at(e, 4),
                id: u32_at(e, 8),
                block_start: u32_at(e, 20),
                block_count: u32_at(e, 24),
                partition: text(&e[36..68]),
                filename: text(&e[68..100]),
            })
            .collect();
        Ok(Self { label, entries })
    }

    /// Exactly one entry must match, otherwise we can't know where to write.
    fn unique(&self, what: &str, f: impl Fn(&Entry) -> bool) -> Result<Option<&Entry>> {
        let mut hits = self
            .entries
            .iter()
            .filter(|e| !e.partition.is_empty() && f(e));
        let first = hits.next();
        if let (Some(a), Some(b)) = (first, hits.next()) {
            bail!(
                "{what} matches more than one partition ({} and {})",
                a.partition,
                b.partition
            );
        }
        Ok(first)
    }

    pub fn by_partition(&self, name: &str) -> Result<Option<&Entry>> {
        self.unique(name, |e| e.partition.eq_ignore_ascii_case(name))
    }

    pub fn by_filename(&self, name: &str) -> Result<Option<&Entry>> {
        // Some tables list the compressed name.
        let plain = |s: &str| {
            let s = s.to_ascii_lowercase();
            s.strip_suffix(".lz4").map(str::to_string).unwrap_or(s)
        };
        self.unique(name, |e| {
            !e.filename.is_empty() && plain(&e.filename) == plain(name)
        })
    }
}
