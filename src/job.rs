//! Runs a flash in the background for the desktop app.
//!
//! Download Mode answers only one handshake, so the connection stays open while
//! the person reviews the plan, goes back and changes something.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};

use anyhow::{Context, Result, ensure};

use crate::awake::Awake;
use crate::pit::Pit;
use crate::plan::{Item, Loaded, Request, Slot, is_bootloader, is_device_data, is_user_data};
use crate::protocol::{Session, ask_device};
use crate::report::Report;
use crate::transport::Transport;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub partition: String,
    pub image: String,
    pub bytes: u64,
    /// Bootloader, personal data or data unique to the device.
    pub risky: bool,
}

pub const CANT_OPEN: &str = "couldn't open the device";

#[derive(Debug)]
pub enum Event {
    /// A step, as it happens.
    Log(String),
    /// Something that went wrong without stopping the job.
    Problem(String),
    CheckingFiles,
    /// The answer to `Leave`: the error, if the device didn't take it.
    Left(Option<String>),
    ReadingDevice,
    /// Waiting for approval. Nothing has been written.
    Review {
        rows: Vec<Row>,
        notes: Vec<String>,
    },
    Progress {
        index: usize,
        /// Bytes over the whole job.
        done: u64,
        total: u64,
    },
    Finished {
        restarting: bool,
        /// Set when everything was written but the session didn't close.
        warning: Option<String>,
    },
    /// Stopped before anything was written.
    Stopped {
        error: String,
        /// False when the device has to enter Download Mode again.
        connected: bool,
    },
    /// Stopped after writing began.
    Broken {
        error: String,
        partition: String,
    },
}

#[derive(Debug)]
pub enum Command {
    Prepare(Box<Request>),
    Write {
        restart: bool,
    },
    /// Leave Download Mode without writing anything.
    Leave,
}

/// Dropping this closes the connection.
pub struct Job {
    pub commands: Sender<Command>,
    pub events: Receiver<Event>,
}

pub fn spawn(
    connect: impl Fn() -> Result<Box<dyn Transport>> + Send + 'static,
    // Where reports go. None keeps none.
    home: Option<PathBuf>,
    wake: impl Fn() + Send + 'static,
) -> Job {
    let (commands, inbox) = channel();
    let (outbox, events) = channel();
    std::thread::spawn(move || {
        let tell = |e| {
            let _ = outbox.send(e);
            wake();
        };
        while let Ok(command) = inbox.recv() {
            match command {
                Command::Prepare(request) => {
                    if !connected(&request, &connect, home.as_ref(), &inbox, &tell) {
                        break;
                    }
                }
                Command::Leave => {
                    let log = |text| tell(Event::Log(text));
                    let left = connect()
                        .context(CANT_OPEN)
                        .and_then(|mut link| Session::leave(link.as_mut(), &log));
                    tell(Event::Left(left.err().map(|e| format!("{e:#}"))));
                }
                // Writing needs an approved plan, which needs a connection first.
                Command::Write { .. } => {}
            }
        }
    });
    Job { commands, events }
}

/// One connection, from handshake to close. Returns false when the app is gone.
fn connected(
    first: &Request,
    connect: &impl Fn() -> Result<Box<dyn Transport>>,
    home: Option<&PathBuf>,
    inbox: &Receiver<Command>,
    tell: &impl Fn(Event),
) -> bool {
    let stop = |e: anyhow::Error, connected| {
        tell(Event::Stopped {
            error: format!("{e:#}"),
            connected,
        });
    };
    tell(Event::CheckingFiles);
    // Bad files are found before the device is involved.
    let loaded = match first.load() {
        Ok(l) => l,
        Err(e) => {
            stop(e, true);
            return true;
        }
    };
    tell(Event::ReadingDevice);
    let report = RefCell::new(Report::new(first));
    let log = |text: String| {
        report.borrow_mut().log(&text);
        tell(Event::Log(text));
    };
    let save = |result: &str| {
        if let Some(home) = home {
            tell(match report.borrow().save(home, result) {
                Ok(p) => Event::Log(format!(
                    "Report saved: {}",
                    p.file_name().unwrap_or_default().to_string_lossy()
                )),
                Err(e) => Event::Problem(format!("The report couldn't be saved: {e:#}")),
            });
        }
    };
    let mut link = match connect().context(CANT_OPEN) {
        Ok(l) => l,
        Err(e) => {
            stop(e, true);
            return true;
        }
    };
    let mut device = None;
    if first.ask_device {
        let asked = ask_device(link.as_mut(), &log).and_then(|info| {
            report.borrow_mut().device = Some(info.clone());
            first.check_device(&info)?;
            Ok(info)
        });
        match asked {
            Ok(info) => device = Some(info),
            Err(e) => {
                save(&format!("stopped, nothing written: {e:#}"));
                stop(e, false);
                return true;
            }
        }
    }
    let opened = Session::begin_logged(link.as_mut(), &log).and_then(|mut s| {
        let pit = Pit::parse(&s.read_pit()?)?;
        Ok((s, pit))
    });
    let (session, pit) = match opened {
        Ok(x) => x,
        Err(e) => {
            save(&format!("stopped, nothing written: {e:#}"));
            stop(e, false);
            return true;
        }
    };

    let prepare = |request: &Request, loaded: Result<Loaded>| -> Option<Vec<Item>> {
        let planned = loaded.and_then(|loaded| {
            let mut notes = loaded.notes.clone();
            match &device {
                Some(info) => {
                    for note in request.check_device(info)? {
                        if !notes.contains(&note) {
                            notes.push(note);
                        }
                    }
                }
                None => ensure!(
                    !request.ask_device,
                    "the device can only be asked for its model before connecting. Restart Download Mode, or turn that option off"
                ),
            }
            Ok((request.plan(loaded, &pit)?, notes))
        });
        match planned {
            Ok((items, notes)) => {
                // The files may have changed since connecting.
                let mut fresh = Report::new(request);
                std::mem::swap(&mut *report.borrow_mut(), &mut fresh);
                report.borrow_mut().continue_from(fresh);
                report.borrow_mut().notes.clone_from(&notes);
                report.borrow_mut().set_plan(&items);
                let rows = items
                    .iter()
                    .map(|i| Row {
                        partition: i.target.partition.clone(),
                        image: i.image.name.clone(),
                        bytes: i.image.size,
                        risky: i.slot == Slot::Bl
                            || i.slot == Slot::UserData
                            || is_bootloader(&i.target.partition)
                            || is_user_data(&i.target.partition)
                            || is_device_data(&i.target.partition),
                    })
                    .collect();
                tell(Event::Review { rows, notes });
                Some(items)
            }
            Err(e) => {
                stop(e, true);
                None
            }
        }
    };

    let mut plan = prepare(first, Ok(loaded));
    loop {
        match inbox.recv() {
            Ok(Command::Prepare(request)) => {
                tell(Event::CheckingFiles);
                plan = prepare(&request, request.load());
            }
            Ok(Command::Write { restart }) => {
                let Some(items) = plan.take() else { continue };
                write(session, &items, restart, tell, &save);
                return true;
            }
            Ok(Command::Leave) => {
                let left = session.end(true);
                tell(Event::Left(left.err().map(|e| format!("{e:#}"))));
                return true;
            }
            Err(_) => {
                let _ = session.end(false);
                return false;
            }
        }
    }
}

fn write(
    mut session: Session,
    items: &[Item],
    restart: bool,
    tell: &impl Fn(Event),
    save: &impl Fn(&str),
) {
    let _awake = Awake::hold();
    let total = items.iter().map(|i| i.image.size).sum();
    if let Err(e) = session.announce(total) {
        // Saved first: the app stops listening after the last event.
        save(&format!("stopped, nothing written: {e:#}"));
        tell(Event::Stopped {
            error: format!("{e:#}"),
            connected: false,
        });
        return;
    }
    let mut before = 0;
    for (index, item) in items.iter().enumerate() {
        let mut shown = u64::MAX;
        let mut progress = |n| {
            let done = before + n;
            // At most a thousand updates, however large the firmware is.
            if done * 1000 / total != shown {
                shown = done * 1000 / total;
                tell(Event::Progress { index, done, total });
            }
        };
        progress(0);
        let result = item.image.reader().and_then(|mut data| {
            session.flash(&item.target, &mut data, item.image.size, &mut progress)
        });
        if let Err(e) = result {
            save(&format!(
                "FAIL while writing {}, number {} of {}: {e:#}",
                item.target.partition,
                index + 1,
                items.len()
            ));
            tell(Event::Broken {
                error: format!("{e:#}"),
                partition: item.target.partition.clone(),
            });
            return;
        }
        before += item.image.size;
    }
    let closed = session
        .end(restart)
        .context("the device didn't confirm the end of the session");
    save(&match &closed {
        Ok(()) => "PASS, everything was written".to_string(),
        Err(e) => format!("everything was written, but: {e:#}"),
    });
    tell(Event::Finished {
        restarting: restart && closed.is_ok(),
        warning: closed.err().map(|e| format!("{e:#}")),
    });
}
