//! What the device says about itself, and what a build name such as
//! T220XXU8EXH2 says about the firmware.

use std::path::Path;

/// The answer to `DVIF`. The unique device number in it is dropped on purpose:
/// nothing here needs it, and reports are meant to be shared.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceInfo {
    pub model: Option<String>,
    /// The installed bootloader, e.g. T220XXU8EXH2.
    pub build: Option<String>,
    pub region: Option<String>,
    pub storage_gb: Option<u32>,
}

impl DeviceInfo {
    /// `@#MODEL=SM-T220;UN=...;CAPA=32;...;VER=T220XXU8EXH2;...@#`
    pub fn parse(answer: &[u8]) -> Option<Self> {
        let text = String::from_utf8_lossy(answer);
        let mut info = Self::default();
        for (key, value) in text.split(';').filter_map(|p| p.split_once('=')) {
            let clean = |c: char| c == '@' || c == '#' || c == '\0' || c.is_whitespace();
            let value: String = value
                .trim_matches(clean)
                .chars()
                .filter(char::is_ascii_graphic)
                .collect();
            let known = || Some(value.clone()).filter(|v| !v.is_empty());
            match key.trim_matches(clean) {
                "MODEL" => info.model = known(),
                "VER" => info.build = known(),
                "SALES" => info.region = known(),
                "CAPA" => info.storage_gb = value.parse().ok(),
                _ => {}
            }
        }
        (info != Self::default()).then_some(info)
    }

    /// Label and value of everything known.
    pub fn fields(&self) -> Vec<(&'static str, String)> {
        [
            ("Model", self.model.clone()),
            ("Build", self.build.clone()),
            ("Region", self.region.clone()),
            ("Storage", self.storage_gb.map(|g| format!("{g} GB"))),
        ]
        .into_iter()
        .filter_map(|(k, v)| v.map(|v| (k, v)))
        .collect()
    }
}

/// T220 XX U 8 EXH2: model, region, kind, bootloader version, date and revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Build {
    pub model: String,
    /// Samsung devices refuse a bootloader with a lower one. 1-9, then A-Z.
    pub version: char,
}

impl Build {
    pub fn parse(text: &str) -> Option<Self> {
        // Android's settings put its own version in front: UP1A.231005.007.T220XXU8EXH2
        let text = text.trim().rsplit(['.', ' ']).next()?.to_ascii_uppercase();
        if !text.is_ascii() || text.len() < 12 {
            return None;
        }
        // Fixed from the end; only the model varies in length.
        let (model, rest) = text.split_at(text.len() - 8);
        let r = rest.as_bytes();
        let fits = r[..3].iter().all(u8::is_ascii_uppercase)
            && r[3].is_ascii_alphanumeric()
            && r[3] != b'0'
            && r[4..7].iter().all(u8::is_ascii_uppercase)
            && r[7].is_ascii_alphanumeric();
        let m = model.as_bytes();
        let model_fits = m[0].is_ascii_uppercase()
            && m[1..4].iter().all(u8::is_ascii_digit)
            && m.iter().all(u8::is_ascii_alphanumeric);
        (fits && model_fits).then(|| Self {
            model: model.to_string(),
            version: r[3] as char,
        })
    }

    pub fn in_name(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_str()?;
        name.split(['_', '.']).find_map(Self::parse)
    }

    pub fn is_older_than(&self, other: &Self) -> bool {
        self.version.to_digit(36) < other.version.to_digit(36)
    }
}

/// SM-S931U1 and S931U take the same firmware; SM-G965F and G965U don't.
pub fn same_model(a: &str, b: &str) -> bool {
    let plain = |m: &str| {
        let m = m.trim().to_ascii_uppercase();
        let m = m.strip_prefix("SM-").unwrap_or(&m);
        let m = m.split(['/', ' ']).next().unwrap_or(m);
        if m.ends_with("U1") {
            m[..m.len() - 1].to_string()
        } else {
            m.to_string()
        }
    };
    plain(a) == plain(b)
}
