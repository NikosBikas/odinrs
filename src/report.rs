//! A text file about each flash, for asking for help and for keeping track of
//! what worked. It holds file names but no folders and no serial numbers.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};

use crate::device::DeviceInfo;
use crate::plan::{Item, Request};

/// Where OdinRS keeps its reports and settings.
pub fn home() -> Option<PathBuf> {
    let var = |n| {
        std::env::var_os(n)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if let Some(dir) = var("ODINRS_HOME") {
        return Some(dir);
    }
    if cfg!(windows) {
        var("LOCALAPPDATA").map(|d| d.join("OdinRS"))
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|d| d.join("Library/Application Support/OdinRS"))
    } else {
        var("XDG_DATA_HOME")
            .or_else(|| var("HOME").map(|d| d.join(".local/share")))
            .map(|d| d.join("odinrs"))
    }
}

pub fn folder(home: &Path) -> PathBuf {
    home.join("reports")
}

pub struct Report {
    started: SystemTime,
    clock: Instant,
    pub device: Option<DeviceInfo>,
    files: Vec<String>,
    pub notes: Vec<String>,
    plan: Vec<String>,
    lines: Vec<String>,
}

/// 2026-12-24 10:15:30, from seconds since 1970, in UTC.
fn date(seconds: u64) -> String {
    let (days, s) = ((seconds / 86400) as i64, seconds % 86400);
    // Howard Hinnant's days-to-civil algorithm.
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

/// For file names, e.g. 2026-12-24_10-15-30.
pub fn stamp(at: SystemTime) -> String {
    let since = at.duration_since(UNIX_EPOCH).unwrap_or_default();
    date(since.as_secs()).replace(' ', "_").replace(':', "-")
}

impl Report {
    pub fn new(request: &Request) -> Self {
        let packages = request.packages.iter().map(|(_, p)| p.name());
        let direct = request.direct.iter().map(|(partition, p)| {
            let name = p.file_name().unwrap_or_default().to_string_lossy();
            format!("{name} to {partition}")
        });
        Self {
            started: SystemTime::now(),
            clock: Instant::now(),
            device: None,
            files: packages.chain(direct).collect(),
            notes: Vec::new(),
            plan: Vec::new(),
            lines: Vec::new(),
        }
    }

    /// Keep the time, device and log of an earlier report on the same connection.
    pub fn continue_from(&mut self, earlier: Self) {
        self.started = earlier.started;
        self.clock = earlier.clock;
        self.device = earlier.device;
        self.lines = earlier.lines;
    }

    /// Records what happened, and returns the seconds since the start.
    pub fn log(&mut self, text: &str) -> f64 {
        let at = self.clock.elapsed().as_secs_f64();
        self.lines.push(format!("{at:>8.1}  {text}"));
        at
    }

    pub fn set_plan(&mut self, items: &[Item]) {
        self.plan = items
            .iter()
            .map(|i| {
                format!(
                    "{:<20} {:>13} bytes  {}",
                    i.target.partition, i.image.size, i.image.name
                )
            })
            .collect();
    }

    fn text(&self, result: &str) -> String {
        let since = self.started.duration_since(UNIX_EPOCH).unwrap_or_default();
        let mut t = format!(
            "OdinRS {} on {} {}\nDate:    {} UTC\nResult:  {result}\n",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            date(since.as_secs()),
        );
        match &self.device {
            Some(d) => {
                for (k, v) in d.fields() {
                    let _ = writeln!(t, "{:<8} {v}", format!("{k}:"));
                }
            }
            None => t.push_str("Model:   not asked\n"),
        }
        for (title, lines) in [
            ("Files", &self.files),
            ("Notes", &self.notes),
            ("Plan", &self.plan),
            ("Log, in seconds", &self.lines),
        ] {
            if !lines.is_empty() {
                let _ = write!(t, "\n{title}\n");
                for l in lines {
                    let _ = writeln!(t, "  {l}");
                }
            }
        }
        // Error texts can carry full paths, which name the user.
        for var in ["HOME", "USERPROFILE"] {
            if let Ok(home) = std::env::var(var)
                && home.len() > 1
            {
                t = t.replace(&home, "~");
            }
        }
        t
    }

    pub fn save(&self, home: &Path, result: &str) -> Result<PathBuf> {
        let dir = folder(home);
        std::fs::create_dir_all(&dir).with_context(|| format!("can't create {}", dir.display()))?;
        let stem = stamp(self.started);
        // Two within a second must not overwrite each other.
        for n in 1.. {
            let name = if n == 1 {
                format!("{stem}.txt")
            } else {
                format!("{stem}_{n}.txt")
            };
            let path = dir.join(name);
            match std::fs::File::create_new(&path) {
                Ok(mut f) => {
                    f.write_all(self.text(result).as_bytes())?;
                    return Ok(path);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e).with_context(|| format!("can't save {}", path.display())),
            }
        }
        unreachable!("a free name always turns up")
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dates() {
        assert_eq!(super::date(0), "1970-01-01 00:00:00");
        assert_eq!(super::date(951_782_399), "2000-02-28 23:59:59");
        assert_eq!(super::date(951_782_400), "2000-02-29 00:00:00");
        assert_eq!(super::date(1_798_113_600), "2026-12-24 12:00:00");
    }
}
