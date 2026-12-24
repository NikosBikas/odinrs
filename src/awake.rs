//! Keeps the computer from going to sleep halfway through a long job.

use std::process::{Child, Command, Stdio};

/// Holds for as long as it lives. Closing a laptop's lid still wins.
pub struct Awake(Option<Child>);

impl Awake {
    pub fn hold() -> Self {
        if !cfg!(target_os = "macos") {
            return Self(None);
        }
        // It also ends with this process, so a crash can't leave it behind.
        let child = Command::new("/usr/bin/caffeinate")
            .args(["-i", "-w", &std::process::id().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        Self(child.ok())
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
