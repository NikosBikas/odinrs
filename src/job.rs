//! Runs a flash in the background for the desktop app.
//!
//! Download Mode answers only one handshake, so the connection stays open while
//! the person reviews the plan, goes back and changes something.

use std::sync::mpsc::{Receiver, Sender, channel};

use anyhow::{Context, Result};

use crate::pit::Pit;
use crate::plan::{Item, Loaded, Request, Slot, is_bootloader, is_device_data, is_user_data};
use crate::protocol::Session;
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
    CheckingFiles,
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
    Write { restart: bool },
}

/// Dropping this closes the connection.
pub struct Job {
    pub commands: Sender<Command>,
    pub events: Receiver<Event>,
}

pub fn spawn(
    connect: impl Fn() -> Result<Box<dyn Transport>> + Send + 'static,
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
            // Writing needs an approved plan, which needs a connection first.
            if let Command::Prepare(request) = command
                && !connected(&request, &connect, &inbox, &tell)
            {
                break;
            }
        }
    });
    Job { commands, events }
}

/// One connection, from handshake to close. Returns false when the app is gone.
fn connected(
    first: &Request,
    connect: &impl Fn() -> Result<Box<dyn Transport>>,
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
    let mut link = match connect().context(CANT_OPEN) {
        Ok(l) => l,
        Err(e) => {
            stop(e, true);
            return true;
        }
    };
    let opened = Session::begin(link.as_mut()).and_then(|mut s| {
        let pit = Pit::parse(&s.read_pit()?)?;
        Ok((s, pit))
    });
    let (session, pit) = match opened {
        Ok(x) => x,
        Err(e) => {
            stop(e, false);
            return true;
        }
    };

    let prepare = |request: &Request, loaded: Result<Loaded>| -> Option<Vec<Item>> {
        let planned = loaded.and_then(|loaded| {
            let notes = loaded.notes.clone();
            Ok((request.plan(loaded, &pit)?, notes))
        });
        match planned {
            Ok((items, notes)) => {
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
                write(session, &items, restart, tell);
                return true;
            }
            Err(_) => {
                let _ = session.end(false);
                return false;
            }
        }
    }
}

fn write(mut session: Session, items: &[Item], restart: bool, tell: &impl Fn(Event)) {
    let total = items.iter().map(|i| i.image.size).sum();
    if let Err(e) = session.announce(total) {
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
    tell(Event::Finished {
        restarting: restart && closed.is_ok(),
        warning: closed.err().map(|e| format!("{e:#}")),
    });
}
