//! What the window shows.

use std::path::PathBuf;

use eframe::egui::{
    self, Align, Align2, Color32, FontId, Layout, Rect, RichText, Sense, Stroke, Ui, WidgetInfo,
    pos2, vec2,
};

use super::widgets::{
    AMBER, Accent, BLUE, BLUE_DEEP, GREEN, Icon, RED, SLATE, accent, bold, choices, colors, icon,
    icon_button, icon_label, primary, secondary, secondary_if, set_accent, strong, swatches, tab,
    weak,
};
use super::{
    App, Ask, BackupState, Choice, Contents, Entry, Level, Mode, Page, Picked, RISKS, Risk, SLOTS,
    Stage, THEMES, stem,
};
use crate::adb::Target;
use crate::backup::Group;
use crate::device::Build;
use crate::job::{CANT_OPEN, Row};
use crate::plan::{DOWNGRADE, Slot, is_device_data};
use crate::report;

pub fn key(slot: Slot) -> &'static str {
    match slot {
        Slot::Bl => "BL",
        Slot::Ap => "AP",
        Slot::Cp => "CP",
        Slot::Csc => "CSC",
        Slot::UserData => "USERDATA",
        Slot::Direct => "IMAGE",
    }
}

/// Name and what a first-timer needs to know.
fn about(slot: Slot) -> (&'static str, &'static str) {
    match slot {
        Slot::Bl => (
            "Bootloader",
            "Starts the device. Add it with a full firmware set.",
        ),
        Slot::Ap => ("System", "Android itself. The largest file."),
        Slot::Cp => ("Modem", "Mobile network. Wi-Fi-only devices have none."),
        Slot::Csc => (
            "Region settings",
            "HOME_CSC keeps your data. CSC erases it.",
        ),
        Slot::UserData => (
            "User data",
            "Rarely included. Replaces everything you've stored.",
        ),
        Slot::Direct => ("Image", ""),
    }
}

pub fn partitions(n: usize) -> String {
    if n == 1 {
        "1 partition".into()
    } else {
        format!("{n} partitions")
    }
}

fn size(bytes: u64) -> String {
    let b = bytes as f64;
    match bytes {
        0..1_000_000 => format!("{:.0} KB", (b / 1e3).max(1.0)),
        1_000_000..1_000_000_000 => format!("{:.0} MB", b / 1e6),
        _ => format!("{:.1} GB", b / 1e9),
    }
}

/// Error texts are shared with the command line; drop its option names.
pub fn plain(error: &str) -> String {
    let e = error
        .replace(" Add --allow-bootloader if you mean it.", "")
        .replace(" Add --allow-wipe if you mean it.", "")
        .replace(" Add --allow-device-data if you mean it.", "")
        .replace(", or add --allow-wipe", "")
        .replace("Open it with --zip instead", "Add it by itself")
        .replace("pick one with --port", "connect only one");
    let mut chars = e.chars();
    let mut e: String = chars
        .next()
        .map(|c| c.to_uppercase().collect::<String>() + chars.as_str())
        .unwrap_or(e);
    if !e.ends_with(['.', '?', '!']) {
        e.push('.');
    }
    e
}

const RESTART_MODE: &str =
    "Hold Volume Down and Power until it turns off, then enter Download Mode again.";

/// The next step after a stop. There must always be one.
fn advice(error: &str) -> String {
    let e = error.to_lowercase();
    if e.contains(CANT_OPEN) {
        let system = if cfg!(windows) {
            " On Windows, Samsung's USB driver must be installed."
        } else if cfg!(target_os = "linux") {
            " On Linux, you may need permission to use the USB device."
        } else {
            ""
        };
        format!("Close other flashing tools, reconnect the cable and try again.{system}")
    } else if e.contains("no partition on this device matches") {
        "Check the model in the firmware's file name. If it's right, go back and untick the image named above.".into()
    } else if e.contains("since the backup was made") {
        "Go back and untick that partition, or use another backup.".into()
    } else if e.contains("different models") || e.contains("the firmware is for") {
        "Go back and use files made for this exact model.".into()
    } else if e.contains("holds only") {
        "This firmware is probably for another model. Go back and check its file name.".into()
    } else if e.contains("checksum") || e.contains("damaged") || e.contains("incomplete") {
        "Download the firmware again, then go back and choose the new file.".into()
    } else {
        "Go back and check the files. If you ask for help, copy the log and include it.".into()
    }
}

impl Risk {
    /// The question, beside the file that causes it.
    fn consent(self) -> &'static str {
        match self {
            Risk::Bootloader => {
                "Write the bootloader. A bad write here can't be repaired over USB."
            }
            Risk::Wipe => "Erase everything stored on the device.",
            Risk::DeviceData => {
                "Overwrite data unique to this device, such as its IMEI or calibration. Without your own backup it can't be restored."
            }
        }
    }
    /// The reminder, before writing.
    fn reminder(self) -> &'static str {
        match self {
            Risk::Bootloader => "This writes the bootloader.",
            Risk::Wipe => "This erases everything stored on the device.",
            Risk::DeviceData => {
                "This overwrites data unique to this device, such as its IMEI. Firmware can't restore it."
            }
        }
    }
}

struct Band {
    ground: Color32,
    icon: Icon,
    title: String,
    detail: String,
    /// Fraction written.
    progress: Option<f32>,
}

impl App {
    fn status(&self) -> Band {
        let band = |ground, icon, title: &str, detail: String| Band {
            ground,
            icon,
            title: title.into(),
            detail,
            progress: None,
        };
        let devices = self.devices();
        if let (Stage::Setup, BackupState::Running(_, progress)) = (&self.stage, &self.backup) {
            let part = progress
                .as_ref()
                .map_or(0.0, |p| p.done as f32 / p.total.max(1) as f32);
            return Band {
                progress: Some(part),
                ..band(
                    BLUE,
                    Icon::Plug,
                    "Backing up",
                    "Don't unplug the device or close this window.".into(),
                )
            };
        }
        match &self.stage {
            Stage::Setup if self.leaving => band(
                SLATE,
                Icon::Plug,
                "Leaving Download Mode",
                "The device should restart by itself. Nothing is written.".into(),
            ),
            Stage::Setup if self.restarting.is_some() => band(
                SLATE,
                Icon::Plug,
                "Restarting the device",
                "This takes a few seconds.".into(),
            ),
            Stage::Setup if self.used_up => band(
                AMBER,
                Icon::Warning,
                "Restart Download Mode",
                RESTART_MODE.into(),
            ),
            Stage::Setup if self.incomplete && devices.count < 2 => band(
                AMBER,
                Icon::Warning,
                "The last write was incomplete",
                if devices.count == 0 {
                    "Enter Download Mode again, then flash the same files."
                } else {
                    "The device is connected. Flash the same files again."
                }
                .into(),
            ),
            Stage::Setup => match devices.count {
                0 if devices.android > 0 => band(
                    SLATE,
                    Icon::Plug,
                    "Device is on",
                    if self.adb.is_some() && devices.debugging {
                        "Ready to back up. To flash, enter Download Mode."
                    } else if self.adb.is_some() {
                        "Turn on USB debugging to restart it or back it up from here."
                    } else {
                        "To flash, turn it off and enter Download Mode."
                    }
                    .into(),
                ),
                0 => band(
                    SLATE,
                    Icon::Plug,
                    "No device",
                    "Connect it with a USB cable.".into(),
                ),
                1 => band(
                    BLUE,
                    Icon::Plug,
                    "In Download Mode",
                    "Ready to flash or restore.".into(),
                ),
                n => band(
                    AMBER,
                    Icon::Warning,
                    "Too many devices",
                    format!("{n} are connected. Leave only one."),
                ),
            },
            Stage::Working(what) => {
                band(BLUE, Icon::Plug, what, "Nothing is being written.".into())
            }
            Stage::Review { rows, .. } => band(
                BLUE,
                Icon::Plug,
                "Ready to write",
                format!("{}. Nothing has been written yet.", partitions(rows.len())),
            ),
            Stage::Writing {
                rows,
                index,
                done,
                total,
            } => Band {
                progress: Some(*done as f32 / (*total).max(1) as f32),
                ..band(
                    BLUE_DEEP,
                    Icon::Plug,
                    &format!("Writing {}", rows.get(*index).map_or("", |r| &r.partition)),
                    format!(
                        "{} of {}. Don't unplug the device.",
                        index + 1,
                        partitions(rows.len())
                    ),
                )
            },
            Stage::Pass {
                rows, restarting, ..
            } => {
                let next = if *restarting {
                    "The device is restarting."
                } else {
                    "You can restart the device now."
                };
                let what = if rows.len() == 1 {
                    "1 partition was"
                } else {
                    &format!("All {} were", partitions(rows.len()))
                };
                band(
                    GREEN,
                    Icon::Check,
                    "PASS",
                    format!("{what} written. {next}"),
                )
            }
            Stage::Stopped { .. } => band(
                AMBER,
                Icon::Warning,
                "Stopped",
                if self.incomplete {
                    "Nothing was written this time. The last write is still incomplete."
                } else {
                    "Nothing was written to the device."
                }
                .into(),
            ),
            Stage::Broken { partition, .. } => band(
                RED,
                Icon::Cross,
                "FAIL",
                format!(
                    "Stopped while writing {partition}. The device may not start until you flash it again."
                ),
            ),
        }
    }

    /// Read before the first use. Everything on it can really happen.
    fn welcome_page(&mut self, ui: &mut Ui) {
        let c = colors(ui);
        let ctx = ui.ctx().clone();
        let margin = egui::Margin {
            left: 20,
            right: 20,
            top: 20 + self.title_bar as i8,
            bottom: 14,
        };
        egui::Panel::bottom("welcome")
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(c.ground)
                    .inner_margin(egui::Margin::symmetric(20, 14)),
            )
            .show(ui, |ui| {
                column(ui, |ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.set_min_height(30.0);
                        if primary(ui, "I understand", c.fill, true).clicked() {
                            self.welcome = false;
                            self.save_look(&ctx);
                        }
                        if secondary(ui, "Quit").clicked() {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.checkbox(&mut self.skip_welcome, "Don't show this again");
                        });
                    });
                });
            });
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(c.ground).inner_margin(margin))
            .show(ui, |ui| {
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
 column(ui, |ui| {
                    ui.horizontal(|ui| {
                        icon_label(ui, Icon::Warning, c.warn, 18.0);
                        ui.heading("Before you flash anything");
                    });
                    ui.add_space(6.0);
                    ui.label("OdinRS changes the software your device needs to start. You use it at your own risk, and it comes without any warranty.");
                    ui.add_space(14.0);
                    for (name, text) in [
                        ("What can go wrong", "The wrong files, or an interrupted write, can erase your data or leave the device unable to start. Some damage can't be repaired."),
                        ("Warranty", "Unofficial software can void your warranty and permanently turn off Samsung features that depend on Knox."),
                        ("Stay safe", "Use firmware for your exact model. Back up first. Charge the device, and don't unplug it while OdinRS is writing."),
                        ("Your own device", "Only use OdinRS on a device that is yours, or that you're allowed to change. It isn't made or supported by Samsung."),
                    ] {
                        entry(ui, name, Line::Text, |ui| {
                            ui.label(text);
                        });
                    }
 });
                });
            });
    }

    pub(super) fn draw(&mut self, ui: &mut Ui) {
        if self.welcome {
            self.welcome_page(ui);
            return;
        }
        self.nav(ui);
        self.header(ui);
        let c = colors(ui);
        // Pages without anything to press get the room.
        if !matches!(self.page, Page::Device | Page::Guide | Page::Options) {
            egui::Panel::bottom("actions")
                .show_separator_line(false)
                .frame(
                    egui::Frame::new()
                        .fill(c.ground)
                        .inner_margin(egui::Margin::symmetric(20, 14)),
                )
                .show(ui, |ui| {
                    column(ui, |ui| match self.page {
                        Page::Log => self.log_actions(ui),
                        Page::Backup => self.backup_actions(ui),
                        _ => self.actions(ui),
                    });
                });
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(c.ground))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    // Each page keeps its own place.
                    .id_salt(self.page as u8)
                    .auto_shrink(false)
                    .stick_to_bottom(self.page == Page::Log)
                    .show(ui, |ui| {
                        egui::Frame::new()
                            .inner_margin(egui::Margin::symmetric(20, 16))
                            .show(ui, |ui| {
                                column(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    if let Some(note) = &self.device_note
                                        && self.page != Page::Log
                                    {
                                        notice(ui, note, None);
                                        ui.add_space(10.0);
                                    }
                                    match self.page {
                                        Page::Flash | Page::Restore => self.main(ui),
                                        Page::Backup => self.backup_page(ui),
                                        Page::Device => self.device_page(ui),
                                        Page::Guide => guide(ui),
                                        Page::Log => self.log_page(ui),
                                        Page::Options => self.options(ui),
                                    }
                                });
                            });
                    });
            });
    }

    /// The only navigation: jobs on the left, help and settings on the right.
    fn nav(&mut self, ui: &mut Ui) {
        // Full screen has no window buttons.
        let full = ui.input(|i| i.viewport().fullscreen == Some(true));
        let title_bar = if full { 0.0 } else { self.title_bar };
        let c = colors(ui);
        let busy = !matches!(self.stage, Stage::Setup);
        let mut chosen = None;
        let shown = egui::Panel::top("nav")
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(c.ground)
                    .inner_margin(egui::Margin {
                        left: 20,
                        right: 20,
                        top: 4 + title_bar as i8,
                        bottom: 0,
                    }),
            )
            .show(ui, |ui| {
                column(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 20.0;
                        for (page, name) in [
                            (Page::Flash, "Flash"),
                            (Page::Backup, "Back up"),
                            (Page::Restore, "Restore"),
                            (Page::Device, "Device"),
                        ] {
                            // One flash at a time: its page is the one to finish on.
                            let other = busy
                                && matches!(page, Page::Flash | Page::Restore)
                                && page != self.job_page();
                            if tab(ui, name, self.page == page, !other).clicked() {
                                chosen = Some(page);
                            }
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 16.0;
                            for (page, name) in [
                                (Page::Options, "Options"),
                                (Page::Log, "Log"),
                                (Page::Guide, "Guide"),
                            ] {
                                if tab(ui, name, self.page == page, true).clicked() {
                                    chosen = Some(page);
                                }
                            }
                        });
                    });
                });
            });
        let r = shown.response.rect;
        ui.painter()
            .hline(r.x_range(), r.bottom(), Stroke::new(1.0, c.line));
        if let Some(page) = chosen {
            self.open(page);
        }
    }

    /// Why a device that is on can't be asked to do anything.
    fn no_adb(&self) -> Option<&'static str> {
        if self.adb.is_none() {
            Some(
                "This needs adb, from Android's platform-tools. Install it, then open OdinRS again.",
            )
        } else if !self.devices().debugging {
            Some("USB debugging is off on the device. The Device page shows how to turn it on.")
        } else {
            None
        }
    }

    /// Whether the device can go into Download Mode (true) or out of it (false)
    /// from here.
    fn mode_switch(&self) -> Option<bool> {
        let devices = self.devices();
        let copying = matches!(
            self.backup,
            BackupState::Listing(_) | BackupState::Running(..)
        );
        if !matches!(self.stage, Stage::Setup)
            || copying
            || self.leaving
            || self.restarting.is_some()
        {
            None
        } else if devices.count == 0 && devices.android == 1 {
            Some(true)
        // After a failed write the device should stay where it can be repaired.
        } else if devices.count == 1 && !self.used_up && !self.incomplete {
            Some(false)
        } else {
            None
        }
    }

    /// One line that says where the whole job is. Writing fills its lower edge.
    fn header(&mut self, ui: &mut Ui) {
        let status = self.status();
        let switch = self.mode_switch();
        let mut pressed = false;
        let c = colors(ui);
        let color = match status.ground {
            GREEN => c.good,
            RED => c.bad,
            AMBER => c.warn,
            SLATE => c.weak,
            _ => c.accent,
        };
        let outcome = [GREEN, RED, AMBER].contains(&status.ground);
        let shown = egui::Panel::top("status")
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(c.ground)
                    .inner_margin(egui::Margin {
                        left: 20,
                        right: 20,
                        top: 12,
                        bottom: 12,
                    }),
            )
            .show(ui, |ui| {
                column(ui, |ui| {
                    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                        if let Some(enter) = switch {
                            let name = if enter {
                                "Enter Download Mode"
                            } else {
                                "Exit Download Mode"
                            };
                            // Centred on the two lines beside it.
                            pressed = egui::Frame::new()
                                .inner_margin(egui::Margin {
                                    top: 4,
                                    ..Default::default()
                                })
                                .show(ui, |ui| {
                                    let why = self.no_adb().filter(|_| enter);
                                    let button = secondary_if(ui, name, why.is_none());
                                    button
                                        .on_disabled_hover_text(why.unwrap_or_default())
                                        .clicked()
                                })
                                .inner;
                        }
                        ui.with_layout(Layout::left_to_right(Align::Min), |ui| {
                            ui.spacing_mut().item_spacing = vec2(10.0, 1.0);
                            let (dot, _) = ui.allocate_exact_size(vec2(14.0, 20.0), Sense::hover());
                            if outcome {
                                let mark = Rect::from_center_size(dot.center(), vec2(14.0, 14.0));
                                icon(ui, mark, status.icon, color);
                            } else {
                                ui.painter().circle_filled(dot.center(), 4.0, color);
                            }
                            ui.vertical(|ui| {
                                ui.set_width(ui.available_width() - 12.0);
                                let percent =
                                    status.progress.map(|f| format!("{}%", (f * 100.0) as u32));
                                let title = match &percent {
                                    Some(p) => format!("{}  {p}", status.title),
                                    None => status.title.clone(),
                                };
                                let title_color = if outcome { color } else { c.text };
                                ui.label(strong(title, 15.0).color(title_color));
                                let detail = RichText::new(&status.detail).size(13.0).color(c.weak);
                                let detail = ui.add(egui::Label::new(detail).wrap());
                                let spoken = match percent {
                                    Some(p) => format!("{}, {p}. {}", status.title, status.detail),
                                    None => format!("{}. {}", status.title, status.detail),
                                };
                                detail.widget_info(|| {
                                    WidgetInfo::labeled(
                                        egui::accesskit::Role::Status,
                                        true,
                                        &spoken,
                                    )
                                });
                            });
                        });
                    });
                });
            });
        if pressed {
            let ctx = ui.ctx().clone();
            if switch == Some(true) {
                self.restart_into(&ctx, Target::Download);
            } else {
                self.leave_download_mode(&ctx);
            }
        }
        let r = shown.response.rect;
        let p = ui.painter();
        p.hline(r.x_range(), r.bottom(), Stroke::new(1.0, c.line));
        if let Some(f) = status.progress {
            let done = r.left()..=r.left() + r.width() * f;
            p.hline(done, r.bottom() - 0.5, Stroke::new(3.0, c.accent));
        } else if outcome {
            p.hline(r.x_range(), r.bottom() - 0.5, Stroke::new(3.0, color));
        }
    }

    fn log_actions(&mut self, ui: &mut Ui) {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.set_min_height(30.0);
            if !self.log.is_empty() {
                let copied = self
                    .copied
                    .is_some_and(|at| at.elapsed().as_secs_f32() < 2.0);
                let name = if copied { "Copied" } else { "Copy log" };
                if secondary(ui, name).clicked() {
                    // All of it, whatever is shown: the steps before an error explain it.
                    let lines = self
                        .log
                        .iter()
                        .map(|l| format!("{:>8.1}  {}\n", l.at, l.text));
                    ui.ctx().copy_text(lines.collect());
                    self.copied = Some(std::time::Instant::now());
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(2100));
                }
                if secondary(ui, "Clear log").clicked() {
                    self.log.clear();
                    self.only_problems = false;
                    self.copied = None;
                }
            }
            let reports = self.home.as_deref().map(report::folder);
            if let Some(dir) = reports.filter(|d| d.is_dir())
                && secondary(ui, "Show reports").clicked()
                && let Err(e) = show_folder(&dir)
            {
                self.fail(format!("Can't open {}: {e}", dir.display()));
            }
            if !self.log.is_empty() {
                let problems = self.log.iter().filter(|l| l.problem()).count();
                let name = format!("Problems ({problems})");
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    // As high as the buttons, so both sides line up.
                    ui.spacing_mut().interact_size.y = 30.0;
                    choices(
                        ui,
                        &mut self.only_problems,
                        &[(false, "Everything"), (true, &name)],
                    );
                });
            }
        });
    }

    fn log_page(&self, ui: &mut Ui) {
        let c = colors(ui);
        if self.log.is_empty() {
            ui.label(weak(
                ui,
                "Each step appears here as it happens, with the time since OdinRS opened.",
            ));
            return;
        }
        if self.only_problems && !self.log.iter().any(Entry::problem) {
            ui.label(weak(ui, "No warnings or errors."));
            return;
        }
        ui.spacing_mut().item_spacing.y = 3.0;
        for line in &self.log {
            if self.only_problems && !line.problem() {
                continue;
            }
            let (mark, color) = match line.level {
                Level::Step => (None, c.text),
                Level::Done => (Some(Icon::Check), c.good),
                Level::Warning => (Some(Icon::Warning), c.warn),
                Level::Error => (Some(Icon::Cross), c.bad),
            };
            ui.horizontal_top(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(60.0, 18.0), Sense::hover());
                let at = line.at as u64;
                ui.painter().text(
                    rect.left_top(),
                    Align2::LEFT_TOP,
                    if at < 60 {
                        format!("{at}s")
                    } else {
                        format!("{}m {:02}s", at / 60, at % 60)
                    },
                    FontId::proportional(13.0),
                    c.weak,
                );
                let (rect, _) = ui.allocate_exact_size(vec2(14.0, 18.0), Sense::hover());
                if let Some(mark) = mark {
                    let place = Rect::from_center_size(rect.center(), vec2(13.0, 13.0));
                    icon(ui, place, mark, color);
                }
                ui.add(
                    egui::Label::new(RichText::new(&line.text).size(13.0).color(color))
                        .selectable(true)
                        .wrap(),
                );
            });
        }
    }

    fn options(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        entry(ui, "Theme", Line::Control, |ui| {
            let mut theme = ctx.options(|o| o.theme_preference);
            if choices(ui, &mut theme, &THEMES) {
                ctx.set_theme(theme);
                self.save_look(&ctx);
            }
        });
        entry(ui, "Colour", Line::Control, |ui| {
            let mut chosen: Accent = accent(&ctx);
            if swatches(ui, &mut chosen) {
                set_accent(&ctx, chosen);
                self.save_look(&ctx);
            }
        });
        entry(ui, "When finished", Line::Text, |ui| {
            ui.checkbox(&mut self.restart, "Restart the device");
        });
        entry(ui, "Safety notice", Line::Control, |ui| {
            if secondary(ui, "Read it again").clicked() {
                self.welcome = true;
            }
        });
        entry(ui, "Never does", Line::Text, |ui| {
            ui.label(weak(ui, "OdinRS doesn't re-partition. Writing the bootloader or erasing data always asks first, next to the file that does it."));
        });
    }

    fn device_page(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.restart_row(ui);
        entry(ui, "Firmware check", Line::Text, |ui| {
            ui.label("Tell OdinRS what's installed on your device. It then stops firmware made for another model, and warns you before you go back to an older version.");
            ui.label(weak(ui, "Optional. You can flash without it."));
            ui.add_space(4.0);
            let connected = self.no_adb().is_none() && self.devices().android == 1;
            if self.reading.is_some() {
                ui.horizontal(|ui| {
                    ui.set_min_height(30.0);
                    ui.spinner();
                    ui.label("Reading from the device...");
                });
            } else if connected {
                if secondary(ui, "Fill in from the device").clicked() {
                    self.read_installed(&ctx);
                }
                ui.label(weak(ui, "Or type the build number yourself:"));
            } else {
                ui.label(weak(ui, "Connect the device while it's on, with USB debugging, to have this filled in for you. Or type it:"));
            }
            if let Some(why) = &self.read_failed {
                ui.label(RichText::new(why).size(13.0).color(colors(ui).bad));
            }
            ui.horizontal(|ui| {
                let edit = egui::TextEdit::singleline(&mut self.current_build)
                    .hint_text("Build number")
                    .desired_width(210.0)
                    .margin(vec2(8.0, 6.0));
                ui.add(edit).on_hover_text("Build number");
                if let Some(b) = Build::parse(&self.current_build) {
                    icon_label(ui, Icon::Check, colors(ui).good, 14.0);
                    ui.label(format!("On, for SM-{}", b.model));
                }
            });
            let typed = !self.current_build.trim().is_empty();
            if typed && Build::parse(&self.current_build).is_none() {
                let why = "This isn't a full build number yet. Copy all of it.";
                ui.label(RichText::new(why).size(13.0).color(colors(ui).bad));
            }
            ui.label(weak(ui, "On the device, open Settings, About, Software information and look for Build number."));
        });
        entry(ui, "Ask the device", Line::Text, |ui| {
            ui.checkbox(
                &mut self.ask_device,
                "Check the model again in Download Mode",
            );
            ui.label(weak(
                ui,
                "Leave this off unless you need it. Some devices refuse to connect afterwards. If yours does, enter Download Mode again and turn this off.",
            ));
        });
    }

    fn main(&mut self, ui: &mut Ui) {
        match &self.stage {
            Stage::Setup => self.setup(ui),
            Stage::Working(what) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(strong(format!("{what}..."), 14.0));
                });
                ui.label(weak(ui, "Large files can take a minute. You'll see exactly what will be written before anything happens."));
            }
            Stage::Review { rows, notes } => {
                ui.heading("This is what will be written");
                ui.add_space(8.0);
                // First, so a long list can't push it out of sight.
                for risk in self.risks() {
                    notice(ui, risk.reminder(), None);
                    ui.add_space(6.0);
                }
                let (warnings, notes): (Vec<_>, Vec<_>) =
                    notes.iter().partition(|n| n.starts_with(DOWNGRADE));
                for warning in warnings {
                    notice(ui, &plain(warning), None);
                    ui.add_space(6.0);
                }
                for note in notes {
                    ui.label(weak(ui, plain(note)));
                    ui.add_space(4.0);
                }
                ui.add_space(4.0);
                rows_ui(ui, rows, None, 0.0);
            }
            Stage::Writing {
                rows, index, done, ..
            } => {
                let before: u64 = rows.iter().take(*index).map(|r| r.bytes).sum();
                let part = rows.get(*index).map_or(0.0, |r| {
                    done.saturating_sub(before) as f32 / r.bytes.max(1) as f32
                });
                rows_ui(ui, rows, Some(*index), part);
            }
            Stage::Pass { rows, warning, .. } => {
                if let Some(w) = warning {
                    notice(
                        ui,
                        &format!("{} Restart the device by hand.", plain(w)),
                        None,
                    );
                    ui.add_space(10.0);
                }
                rows_ui(ui, rows, Some(rows.len()), 0.0);
                ui.add_space(8.0);
                ui.label(weak(
                    ui,
                    "The device accepted everything. The first start can take a few minutes.",
                ));
            }
            Stage::Stopped { error, connected } => {
                ui.heading("Why it stopped");
                ui.add_space(4.0);
                ui.label(error);
                ui.add_space(12.0);
                ui.label(strong("What to do now", 14.0));
                if self.found.contains(&true) {
                    ui.label("Go back to allow it, or choose something else to write.");
                } else if !connected {
                    ui.label(format!("{RESTART_MODE} It answers only once each time."));
                } else {
                    ui.label(advice(error));
                }
            }
            Stage::Broken { error, .. } => {
                ui.heading("What to do now");
                ui.add_space(6.0);
                step(
                    ui,
                    1,
                    "Keep the device charged and don't try to use it yet.",
                );
                step(
                    ui,
                    2,
                    "Hold Volume Down and Power until the screen turns off, then enter Download Mode again.",
                );
                step(
                    ui,
                    3,
                    "Go back here and flash the same files again. Try another cable or USB port if it keeps failing.",
                );
                ui.add_space(12.0);
                ui.label(strong("Reported error", 14.0));
                ui.label(plain(error));
            }
        }
    }

    fn restoring(&mut self, ui: &mut Ui) {
        let mut open = false;
        entry(ui, "Backup folder", Line::Control, |ui| {
            ui.horizontal(|ui| {
                let text = if self.restore.is_some() {
                    "Change..."
                } else {
                    "Choose folder..."
                };
                open = secondary(ui, text).clicked();
                if let Some(name) = self.restore.as_ref().and_then(|r| r.folder.file_name()) {
                    ui.add(egui::Label::new(name.to_string_lossy()).truncate());
                }
            });
            if self.restore.is_none() {
                ui.label(weak(
                    ui,
                    "Made with OdinRS from this same device. Everything you tick is written in one go.",
                ));
            }
        });
        if open && let Some(folder) = rfd::FileDialog::new().pick_folder() {
            self.open_backup(folder);
        }
        for group in Group::ALL {
            let Some(restore) = &mut self.restore else {
                return;
            };
            let help = match group {
                Group::Start => "The usual fix when Android doesn't start.",
                Group::System => "Android itself.",
                Group::Other => "Modem, logo and settings. Only if one is broken.",
                Group::Device => "Only for a real problem, such as a lost IMEI.",
                Group::Bootloader => "Better repaired with official firmware.",
            };
            if group_ui(ui, group, help, &mut restore.parts) {
                self.selection_changed();
            }
            let risk = match group {
                Group::Device => Risk::DeviceData,
                Group::Bootloader => Risk::Bootloader,
                _ => continue,
            };
            if self.has_risk(risk) {
                self.consent(ui, risk);
                ui.add_space(8.0);
            }
        }
        if self.has_risk(Risk::Wipe) {
            self.consent(ui, Risk::Wipe);
        }
        if let Some(r) = self.restore.as_ref().filter(|r| !r.left_out.is_empty()) {
            ui.label(weak(
                ui,
                format!("Can't be written over USB: {}.", r.left_out.join(", ")),
            ));
        }
    }

    fn setup(&mut self, ui: &mut Ui) {
        if self.mode != Mode::Restore {
            let mut mode = self.mode;
            let kinds = [
                (Mode::Full, "Full firmware"),
                (Mode::Single, "One partition"),
            ];
            if choices(ui, &mut mode, &kinds) {
                self.set_mode(mode);
            }
            ui.add_space(10.0);
        }
        if let Some(note) = &self.drop_note {
            notice(ui, note, None);
            ui.add_space(10.0);
        }
        if let Some(u) = &self.unpacking {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.add(
                    egui::Label::new(format!("Unpacking {}, {}%", u.name, u.percent)).truncate(),
                );
            });
            ui.add_space(10.0);
        }
        match self.mode {
            Mode::Full => {
                for i in 0..SLOTS.len() {
                    self.slot(ui, i);
                }
                if self.slots.iter().all(Option::is_none) && self.unpacking.is_none() {
                    let accent = colors(ui).accent;
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.label(weak(
                            ui,
                            "Drop the zip or its files here, or choose each one. First time?",
                        ));
                        if ui
                            .link(RichText::new("Read the guide").size(13.0).color(accent))
                            .clicked()
                        {
                            self.page = Page::Guide;
                        }
                    });
                }
            }
            Mode::Single => self.single(ui),
            Mode::Restore => self.restoring(ui),
        }
        let ctx = ui.ctx().clone();
        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("drop"));
            let rect = ctx.content_rect();
            let p = ctx.layer_painter(layer);
            p.rect_filled(rect, 0.0, colors(ui).fill.gamma_multiply(0.92));
            let font = FontId::new(20.0, bold());
            p.text(
                rect.center(),
                Align2::CENTER_CENTER,
                "Drop the firmware here",
                font,
                Color32::WHITE,
            );
        }
    }

    fn restart_row(&mut self, ui: &mut Ui) {
        let devices = self.devices();
        let problem = self.no_adb();
        let mut chosen = None;
        entry(ui, "Restart into", Line::Control, |ui| {
            let why = if devices.count > 0 {
                "From Download Mode the device can only restart into Android. Use Exit Download Mode above."
            } else if devices.android != 1 {
                "Connect one device while it's on."
            } else if self.mode_switch().is_none() {
                "Wait until the device is free."
            } else {
                ui.horizontal(|ui| {
                    // All four fit in the smallest window.
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.spacing_mut().button_padding.x = 9.0;
                    for target in Target::ALL {
                        let button = secondary_if(ui, target.name(), problem.is_none())
                            .on_disabled_hover_text(problem.unwrap_or_default());
                        if button.clicked() {
                            chosen = Some(target);
                        }
                    }
                });
                if self.adb.is_none() {
                    ui.label(problem.unwrap_or_default());
                } else if problem.is_some() {
                    ui.add_space(4.0);
                    ui.label(strong("Turn on USB debugging to use these", 14.0));
                    for (i, text) in [
                        "On the device, open Settings, About, Software information. Tap Build number seven times.",
                        "Go back to Settings, open Developer options and turn on USB debugging.",
                        "Keep the cable connected, and allow this computer when the device asks.",
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        step(ui, i + 1, text);
                    }
                } else {
                    ui.label(weak(ui, "Few Samsung devices have Fastboot."));
                }
                return;
            };
            ui.add_space(3.0);
            ui.label(weak(ui, why));
        });
        if let Some(target) = chosen {
            self.restart_into(&ui.ctx().clone(), target);
        }
    }

    fn backup_page(&mut self, ui: &mut Ui) {
        let c = colors(ui);
        match &mut self.backup {
            BackupState::Idle => {
                ui.heading("Copy the device's partitions");
                ui.add_space(4.0);
                ui.label("Saves them to this computer or a network drive. You choose which ones, and nothing on the device changes.");
                ui.label(weak(
                    ui,
                    "Photos, apps and other personal files aren't included.",
                ));
                ui.add_space(14.0);
                ui.label(strong("Before you start", 14.0));
                ui.add_space(4.0);
                let mut steps = vec![
                    "Turn the device on normally, not in Download Mode.",
                    "Turn on USB debugging in Settings, Developer options, and connect the cable.",
                    "The device must be rooted, for example with Magisk. It may ask you to allow Shell.",
                ];
                if self.adb.is_none() {
                    steps.push(
                        "Install adb, from Android's platform-tools, then open OdinRS again.",
                    );
                }
                for (i, text) in steps.into_iter().enumerate() {
                    step(ui, i + 1, text);
                }
            }
            BackupState::Listing(_) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(strong("Asking for root...", 14.0));
                });
                ui.label(weak(ui, "Look at the device's screen and allow Shell."));
            }
            BackupState::Choosing(parts) => {
                ui.horizontal(|ui| {
                    ui.heading("What to back up");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        for (text, value) in [("Select none", false), ("Select all", true)] {
                            let text = RichText::new(text).size(13.0).color(c.accent);
                            if ui.link(text).clicked() {
                                parts.iter_mut().for_each(|p| p.on = value);
                            }
                        }
                    });
                });
                ui.add_space(6.0);
                for group in Group::ALL {
                    let help = match group {
                        Group::Start => "Needed to start Android.",
                        Group::System => "Large. Include it if you run a custom system.",
                        Group::Other => "Modem, logo and settings.",
                        Group::Device => "IMEI and keys. No firmware has these.",
                        Group::Bootloader => "Start-up code.",
                    };
                    group_ui(ui, group, help, parts);
                }
            }
            BackupState::Running(_, progress) => {
                let (name, done, total) = match progress {
                    Some(p) => (p.partition.as_str(), p.done, p.total.max(1)),
                    None => ("", 0, 1),
                };
                ui.heading(if name.is_empty() {
                    "Starting...".into()
                } else {
                    format!("Copying {name}")
                });
                ui.add_space(4.0);
                if !name.is_empty() {
                    ui.label(format!("{} of {}", size(done), size(total)));
                }
                ui.label(weak(ui, "Each copy is compared with the device before the next one starts, so large partitions pause at the end."));
            }
            BackupState::Saved(folder, count) => {
                ui.horizontal(|ui| {
                    icon_label(ui, Icon::Check, c.good, 16.0);
                    ui.heading(format!("{} saved and verified", partitions(*count)));
                });
                ui.add_space(4.0);
                ui.label(folder.display().to_string());
                ui.label(weak(
                    ui,
                    "Keep it private: it can hold your IMEI. To write it back, open Restore.",
                ));
            }
            BackupState::Failed(why) => {
                ui.heading("The backup didn't finish");
                ui.add_space(4.0);
                ui.label(RichText::new(why.as_str()).color(c.bad));
            }
        }
    }

    fn backup_actions(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let fill = colors(ui).fill;
        let devices = self.devices();
        let ready = self.no_adb().is_none()
            && devices.android == 1
            && devices.count == 0
            && self.restarting.is_none();
        let mut next = None;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.set_min_height(30.0);
            let hint = match &self.backup {
                BackupState::Idle | BackupState::Failed(_) => {
                    let again = matches!(self.backup, BackupState::Failed(_));
                    let name = if again {
                        "Try again"
                    } else {
                        "Choose what to copy"
                    };
                    if primary(ui, name, fill, ready).clicked() {
                        self.list_partitions(&ctx);
                    }
                    if ready {
                        "Nothing is copied yet.".into()
                    } else if devices.count > 0 {
                        "Exit Download Mode first.".into()
                    } else if self.adb.is_none() {
                        "adb isn't installed.".into()
                    } else if devices.android == 1 {
                        "Turn on USB debugging first.".into()
                    } else {
                        "Connect a device that is on.".into()
                    }
                }
                BackupState::Listing(_) => {
                    if secondary(ui, "Stop").clicked() {
                        next = Some(BackupState::Idle);
                    }
                    String::new()
                }
                BackupState::Running(..) => match self.asking {
                    None => {
                        if secondary(ui, "Stop").clicked() {
                            self.asking = Some(Ask::Stop);
                        }
                        String::new()
                    }
                    Some(ask) => {
                        if primary(ui, "Keep copying", fill, true).clicked() {
                            self.asking = None;
                        }
                        let (question, answer) = match ask {
                            Ask::Stop => ("Stop the backup?", "Stop it"),
                            Ask::Close => ("Stop the backup and close?", "Stop and close"),
                        };
                        if secondary(ui, answer).clicked() {
                            next = Some(BackupState::Idle);
                            self.asking = None;
                            if ask == Ask::Close {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        }
                        format!("{question} Finished partitions are kept.")
                    }
                },
                BackupState::Choosing(parts) => {
                    let on = || parts.iter().filter(|p| p.on);
                    let (count, bytes) = (on().count(), on().map(|p| p.bytes).sum());
                    let go = primary(ui, "Choose where to save", fill, count > 0).clicked();
                    if secondary(ui, "Cancel").clicked() {
                        next = Some(BackupState::Idle);
                    }
                    let hint = if count == 0 {
                        "Tick at least one partition.".into()
                    } else {
                        format!("{}, {}", partitions(count), size(bytes))
                    };
                    if go && let Some(into) = rfd::FileDialog::new().pick_folder() {
                        self.back_up(&ctx, into);
                    }
                    hint
                }
                BackupState::Saved(folder, _) => {
                    if primary(ui, "Done", fill, true).clicked() {
                        next = Some(BackupState::Idle);
                    }
                    if secondary(ui, "Show folder").clicked() {
                        let _ = show_folder(folder);
                    }
                    String::new()
                }
            };
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                if self.asking.is_some() {
                    ui.label(hint);
                } else {
                    ui.label(weak(ui, hint));
                }
            });
        });
        if let Some(state) = next {
            self.backup = state;
        }
    }

    fn slot(&mut self, ui: &mut Ui, index: usize) {
        let slot = SLOTS[index];
        let (name, help) = about(slot);
        let action = file_row(ui, key(slot), name, help, self.slots[index].as_ref());
        match action {
            Action::Pick(path) => self.choose(&ui.ctx().clone(), slot, path),
            Action::Remove => {
                self.slots[index] = None;
                self.selection_changed();
            }
            Action::None => {}
        }
        let mut changed = false;
        let link = colors(ui).accent;
        if let Some(Picked {
            contents: Contents::Package { images, .. },
            ticket,
            ..
        }) = &mut self.slots[index]
        {
            let on = images.iter().filter(|i| i.on).count();
            let title = if images.len() == 1 && on == 1 {
                "1 image".to_string()
            } else if on == images.len() {
                format!("All {on} images")
            } else {
                format!("{on} of {} images", images.len())
            };
            ui.indent(("inside", index), |ui| {
                egui::CollapsingHeader::new(RichText::new(title).size(13.0))
                    .id_salt(*ticket)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for (text, value) in [("Select all", true), ("Select none", false)] {
                                if ui
                                    .link(RichText::new(text).size(13.0).color(link))
                                    .clicked()
                                {
                                    images.iter_mut().for_each(|i| i.on = value);
                                    changed = true;
                                }
                            }
                        });
                        ui.spacing_mut().interact_size.y = 20.0;
                        ui.spacing_mut().item_spacing.y = 2.0;
                        for i in images.iter_mut() {
                            ui.horizontal(|ui| {
                                changed |= ui.checkbox(&mut i.on, &i.name).changed();
                                ui.label(weak(ui, size(i.bytes)));
                            });
                        }
                    });
            });
        }
        if changed {
            self.selection_changed();
        }
        let raw = |p: &Picked| matches!(p.contents, Contents::Raw { .. });
        if self.slots[index].as_ref().is_some_and(raw) {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(weak(ui, "This is a single image, not a package."));
                if secondary(ui, "Move to One partition").clicked()
                    && let Some(p) = self.slots[index].take()
                {
                    self.set_mode(Mode::Single);
                    self.choose_single(&ui.ctx().clone(), p.input);
                }
            });
        }
        // Ask where the risk is.
        let used: Vec<bool> = self.slots.iter().map(Option::is_some).collect();
        let first = |options: &[usize]| options.iter().copied().find(|i| used[*i]).unwrap_or(1);
        let unique = (0..SLOTS.len()).find(|i| {
            let images = self.slots[*i].iter().flat_map(|p| p.images());
            images
                .into_iter()
                .any(|c| c.on && is_device_data(stem(&c.name)))
        });
        for risk in RISKS {
            let place = match risk {
                Risk::Bootloader => first(&[0]),
                Risk::Wipe => first(&[4, 3]),
                Risk::DeviceData => unique.unwrap_or(1),
            };
            if self.mode == Mode::Full && place == index && self.has_risk(risk) {
                self.consent(ui, risk);
            }
        }
    }

    fn consent(&mut self, ui: &mut Ui, risk: Risk) {
        let show = self.show_consent && self.unanswered() == Some(risk);
        let answer = &mut self.allowed[risk as usize];
        ui.add_space(4.0);
        if let Some(tick) = notice(ui, risk.consent(), Some(answer))
            && show
        {
            tick.scroll_to_me(Some(Align::Center));
            tick.request_focus();
            self.show_consent = false;
        }
        ui.add_space(4.0);
    }

    fn consents(&mut self, ui: &mut Ui) {
        for risk in self.risks() {
            self.consent(ui, risk);
        }
    }

    fn single(&mut self, ui: &mut Ui) {
        let help = "An .img file, or a package such as AP to take one image from.";
        match file_row(ui, "FILE", "Firmware or image", help, self.single.as_ref()) {
            Action::Pick(path) => self.choose_single(&ui.ctx().clone(), path),
            Action::Remove => {
                self.single = None;
                self.single_image = None;
                self.selection_changed();
            }
            Action::None => {}
        }
        let mut changed = false;
        match self.single.as_ref().map(|p| &p.contents) {
            Some(Contents::Package { images, .. }) => {
                ui.add_space(10.0);
                ui.heading("Which one?");
                ui.add_space(4.0);
                let images: Vec<_> = images.iter().map(|i| (i.name.clone(), i.bytes)).collect();
                for (name, bytes) in images {
                    let on = self.single_image.as_deref() == Some(&name);
                    ui.horizontal(|ui| {
                        if ui.radio(on, &name).clicked() && !on {
                            self.single_image = Some(name.clone());
                            changed = true;
                        }
                        ui.label(weak(ui, size(bytes)));
                    });
                    if on && !changed {
                        self.consents(ui);
                    }
                }
            }
            Some(Contents::Raw { .. }) => {
                ui.add_space(10.0);
                let label = ui.label(strong("Partition to write", 14.0));
                let edit =
                    egui::TextEdit::singleline(&mut self.single_partition).margin(vec2(8.0, 5.0));
                changed |= ui.add(edit).labelled_by(label.id).changed();
                ui.label(weak(ui, "Taken from the file name. Check that it's right."));
                if !changed {
                    self.consents(ui);
                }
            }
            _ => {}
        }
        if changed {
            self.selection_changed();
        }
    }

    fn actions(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let fill = colors(ui).fill;
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.set_min_height(30.0);
            match &self.stage {
                Stage::Setup => {
                    let blocker = self.blocker();
                    if primary(ui, "Start", fill, blocker.is_none()).clicked() {
                        self.start(&ctx);
                    }
                    let filled = match self.mode {
                        Mode::Full => self.slots.iter().any(Option::is_some),
                        Mode::Single => self.single.is_some(),
                        Mode::Restore => self.restore.is_some(),
                    };
                    if (filled || self.unpacking.is_some()) && secondary(ui, "Reset").clicked() {
                        self.reset();
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                        let text =
                            blocker.unwrap_or("You'll review everything before it's written.");
                        // The warning may be scrolled out of sight.
                        if blocker.is_some_and(|b| b.starts_with("Tick the")) {
                            let text = RichText::new(text).size(13.0).color(colors(ui).accent);
                            self.show_consent |= ui.link(text).clicked();
                        } else {
                            ui.label(weak(ui, text));
                        }
                    });
                }
                Stage::Working(_) => {}
                Stage::Review { rows, .. } => {
                    let text = format!("Write {}", partitions(rows.len()));
                    let color = if self.risks().is_empty() { fill } else { RED };
                    // It appears where Start was: don't let a double click through.
                    let now = ui.input(|i| i.time);
                    let ready = now - *self.review_since.get_or_insert(now) > 0.6;
                    if !ready {
                        ctx.request_repaint();
                    }
                    if primary(ui, &text, color, ready).clicked() {
                        self.write();
                    } else if secondary(ui, "Back").clicked() {
                        self.stage = Stage::Setup;
                    }
                }
                Stage::Writing { .. } => {
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.label(weak(ui, "Keep the cable still and this window open."));
                    });
                }
                Stage::Pass { .. } => {
                    if primary(ui, "Done", fill, true).clicked() {
                        self.reset();
                    }
                }
                Stage::Stopped { .. } | Stage::Broken { .. } => {
                    if primary(ui, "Back to files", fill, true).clicked() {
                        self.stage = Stage::Setup;
                    }
                }
            }
        });
    }
}

/// One line per group, like the slots. Its partitions fold out below.
fn group_ui(ui: &mut Ui, group: Group, help: &str, parts: &mut [Choice]) -> bool {
    let inside = |p: &&mut Choice| Group::of(&p.name) == group;
    let mut mine: Vec<&mut Choice> = parts.iter_mut().filter(inside).collect();
    if mine.is_empty() {
        return false;
    }
    let c = colors(ui);
    let on = mine.iter().filter(|p| p.on).count();
    let mut all = on == mine.len();
    let mut changed = false;
    let total = size(mine.iter().map(|p| p.bytes).sum());
    let count = if on == 0 || all {
        format!("{}, {total}", partitions(mine.len()))
    } else {
        format!("{on} of {}, {total}", partitions(mine.len()))
    };
    let id = ui.make_persistent_id(("group", group.name()));
    let mut open = ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
    let row = ui.horizontal(|ui| {
        ui.set_min_height(38.0);
        let some = on > 0 && !all;
        let tick = egui::Checkbox::new(&mut all, strong(group.name(), 14.0)).indeterminate(some);
        if ui.add(tick).changed() {
            mine.iter_mut().for_each(|p| p.on = all);
            changed = true;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let name = if open { "Hide" } else { "Show" };
            let link = ui.link(RichText::new(name).size(13.0).color(c.accent));
            let spoken = format!("{name} {}", group.name());
            link.widget_info(|| WidgetInfo::labeled(egui::accesskit::Role::Button, true, &spoken));
            if link.clicked() {
                open = !open;
                ui.data_mut(|d| d.insert_temp(id, open));
            }
            ui.label(weak(ui, count));
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(egui::Label::new(weak(ui, help)).truncate());
            });
        });
    });
    if open {
        ui.indent(id, |ui| {
            ui.spacing_mut().interact_size.y = 20.0;
            ui.spacing_mut().item_spacing.y = 2.0;
            for p in &mut mine {
                ui.horizontal(|ui| {
                    changed |= ui.checkbox(&mut p.on, &p.name).changed();
                    ui.label(weak(ui, size(p.bytes)));
                });
            }
        });
        ui.add_space(6.0);
    }
    let y = if open {
        ui.min_rect().bottom()
    } else {
        row.response.rect.bottom()
    };
    ui.painter()
        .hline(ui.max_rect().x_range(), y, Stroke::new(1.0, c.line));
    changed
}

enum Action {
    None,
    Pick(PathBuf),
    Remove,
}

fn browse() -> Action {
    rfd::FileDialog::new()
        .add_filter(
            "Firmware",
            &["zip", "md5", "tar", "img", "bin", "lz4", "mbn"],
        )
        .pick_file()
        .map_or(Action::None, Action::Pick)
}

/// Odin's row on one line: the slot, then its file. All of it opens the picker.
fn file_row(outer: &mut Ui, key: &str, name: &str, help: &str, picked: Option<&Picked>) -> Action {
    let ui = &mut *outer;
    let c = colors(ui);
    let mut action = Action::None;
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    let wide = rect.expand2(vec2(8.0, 0.0));
    if response.hovered() {
        ui.painter().rect_filled(wide, 5.0, c.side);
    }
    if response.has_focus() {
        let ring = Stroke::new(2.0, c.accent);
        ui.painter()
            .rect_stroke(wide, 5.0, ring, egui::StrokeKind::Inside);
    } else {
        ui.painter()
            .hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, c.line));
    }
    let file = picked.map(Picked::name);
    let spoken = format!("{key}, {}", file.as_deref().unwrap_or("choose a file"));
    response.widget_info(|| WidgetInfo::labeled(egui::accesskit::Role::Button, true, &spoken));

    let usable = picked.is_some_and(|p| !matches!(p.contents, Contents::Bad(_)));
    ui.painter().text(
        rect.left_center(),
        Align2::LEFT_CENTER,
        key,
        FontId::new(if key.len() > 4 { 12.0 } else { 14.0 }, bold()),
        if usable { c.accent } else { c.text },
    );
    let mut inner = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect.with_min_x(rect.left() + 78.0))
            .layout(Layout::right_to_left(Align::Center)),
    );
    let ui = &mut inner;
    ui.spacing_mut().item_spacing.x = 6.0;
    let quiet_label = |ui: &mut Ui, text: RichText| {
        ui.add(egui::Label::new(text).truncate().selectable(false));
    };
    match picked {
        None => {
            quiet_label(ui, RichText::new("Choose").size(13.0).color(c.accent));
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                quiet_label(ui, RichText::new(name));
                quiet_label(ui, weak(ui, help));
            });
        }
        Some(p) => {
            if icon_button(ui, Icon::Cross, &format!("Remove the {key} file")).clicked() {
                action = Action::Remove;
            }
            let (mark, color, text) = match &p.contents {
                Contents::Reading => (None, c.weak, "Checking...".into()),
                Contents::Package { verified, images } => {
                    let total = size(images.iter().map(|i| i.bytes).sum());
                    if *verified {
                        (Some(Icon::Check), c.good, format!("Checksum OK, {total}"))
                    } else {
                        (Some(Icon::Warning), c.warn, format!("No checksum, {total}"))
                    }
                }
                Contents::Raw { bytes } => (None, c.weak, format!("Not checked, {}", size(*bytes))),
                Contents::Bad(_) => (Some(Icon::Cross), c.bad, "Can't be used".into()),
            };
            quiet_label(ui, weak(ui, text));
            if let Some(m) = mark {
                icon_label(ui, m, color, 14.0);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                quiet_label(ui, RichText::new(p.name()));
            });
        }
    }
    // The remove button sits on top and wins its own clicks.
    if matches!(action, Action::None) && response.clicked() {
        action = browse();
    }
    if let Some(Picked {
        contents: Contents::Bad(why),
        ..
    }) = picked
    {
        let ui = &mut *outer;
        ui.add_space(4.0);
        ui.label(RichText::new(plain(why)).size(13.0).color(c.bad));
    }
    action
}

/// A warning, with a tick box when it needs an answer.
fn notice(ui: &mut Ui, text: &str, consent: Option<&mut bool>) -> Option<egui::Response> {
    let c = colors(ui);
    egui::Frame::new()
        .fill(c.warn_ground)
        .corner_radius(5.0)
        .inner_margin(egui::Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                icon_label(ui, Icon::Warning, c.warn, 15.0);
                match consent {
                    Some(yes) => Some(ui.checkbox(yes, text)),
                    None => {
                        ui.add(egui::Label::new(text).wrap());
                        None
                    }
                }
            })
            .inner
        })
        .inner
}

/// The plan, and the same list again as it is written.
fn rows_ui(ui: &mut Ui, rows: &[Row], current: Option<usize>, part: f32) {
    let c = colors(ui);
    for (i, row) in rows.iter().enumerate() {
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), 29.0), Sense::hover());
        let p = ui
            .painter()
            .with_clip_rect(rect.expand2(vec2(8.0, 0.0)).intersect(ui.clip_rect()));
        let y = rect.center().y;
        let state = match current {
            None => "waiting",
            Some(n) if i < n => "written",
            Some(n) if i == n => "writing",
            _ => "waiting",
        };
        if state == "writing" {
            let wide = rect.expand2(vec2(8.0, 0.0));
            p.rect_filled(wide, 5.0, c.side);
            let mut bar = wide;
            bar.set_width(wide.width() * part);
            p.rect_filled(bar, 5.0, c.accent.gamma_multiply(0.2));
            // Keep the current row in view on long lists.
            response.scroll_to_me(None);
        } else {
            p.hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, c.line));
        }
        let mut x = rect.left();
        if current.is_some() || rows.iter().any(|r| r.risky) {
            let (mark, color) = match state {
                _ if current.is_none() && row.risky => (Icon::Warning, c.warn),
                "written" => (Icon::Check, c.good),
                "writing" => (Icon::Right, c.accent),
                _ => (Icon::Dot, c.weak),
            };
            icon(
                ui,
                Rect::from_center_size(pos2(x + 8.0, y), vec2(16.0, 16.0)),
                mark,
                color,
            );
            x += 28.0;
        }
        p.text(
            pos2(x, y),
            Align2::LEFT_CENTER,
            &row.partition,
            FontId::new(14.0, bold()),
            c.text,
        );
        let middle = rect.left() + rect.width() * 0.42;
        p.text(
            pos2(middle, y),
            Align2::LEFT_CENTER,
            &row.image,
            FontId::proportional(13.0),
            c.weak,
        );
        let right = pos2(rect.right(), y);
        p.text(
            right,
            Align2::RIGHT_CENTER,
            size(row.bytes),
            FontId::proportional(13.0),
            c.weak,
        );
        let spoken = format!(
            "{}, {}, {}, {state}",
            row.partition,
            row.image,
            size(row.bytes)
        );
        response
            .widget_info(|| WidgetInfo::labeled(egui::accesskit::Role::ListItem, true, &spoken));
    }
}

/// In a large window the content keeps a readable width, in the middle.
fn column(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    const WIDEST: f32 = 900.0;
    let side = ((ui.available_width() - WIDEST) / 2.0).floor();
    if side <= 0.0 {
        content(ui);
        return;
    }
    let gaps = ui.spacing().item_spacing;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(side);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing = gaps;
            ui.set_width(WIDEST);
            content(ui);
        });
    });
}

fn step(ui: &mut Ui, n: usize, text: &str) {
    let c = colors(ui);
    ui.horizontal_top(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(22.0, 20.0), Sense::hover());
        ui.painter().text(
            rect.left_center(),
            Align2::LEFT_CENTER,
            format!("{n}."),
            FontId::new(15.0, bold()),
            c.accent,
        );
        ui.add(egui::Label::new(text).wrap());
    });
    ui.add_space(4.0);
}

/// Whether an entry starts with text or with a 30 high control: each has its own
/// way of lining up with the name.
#[derive(PartialEq)]
enum Line {
    Text,
    Control,
}

/// A name on the left and what belongs to it on the right, like the slots.
fn entry(ui: &mut Ui, name: &str, first_line: Line, content: impl FnOnce(&mut Ui)) {
    let line = Stroke::new(1.0, colors(ui).line);
    let shown = ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let (rect, _) = ui.allocate_exact_size(vec2(150.0, 30.0), Sense::hover());
        let mut left = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        left.label(strong(name, 14.0));
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
            if first_line == Line::Text {
                ui.add_space(3.0);
            }
            ui.set_max_width(ui.available_width().min(470.0));
            content(ui);
        });
    });
    let rect = shown.response.rect;
    let y = rect.bottom() + 11.0;
    ui.painter().hline(ui.max_rect().x_range(), y, line);
    ui.add_space(13.0);
}

fn show_folder(dir: &std::path::Path) -> std::io::Result<()> {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(program)
        .arg(dir)
        .spawn()
        .map(drop)
}

fn guide(ui: &mut Ui) {
    for (name, text, more) in [
        (
            "Get the firmware",
            "Download it for your exact model. Add the zip as it is, or the BL, AP, CP and CSC files from inside.",
            "",
        ),
        (
            "Download Mode",
            "Turn the device off. Hold both volume buttons while you plug in the USB cable, then press Volume Up.",
            "If it's on with USB debugging, connect it and OdinRS can restart it for you. With the buttons: press Volume Up briefly. On the warning screen, holding Volume Up can unlock the bootloader, which erases the device. Buttons differ on some models.",
        ),
        (
            "Add and start",
            "Drop the files anywhere in this window and press Start. You'll see exactly what will be written before anything happens.",
            "There are two CSC files. HOME_CSC keeps your data. CSC erases it.",
        ),
        (
            "Back up first",
            "With the device on, Back up copies its partitions to this computer. You choose which. This needs root. Restore writes them back in one go.",
            "It doesn't include photos, apps or other personal files.",
        ),
        (
            "Stuck?",
            "To leave Download Mode, press Exit Download Mode. If the device doesn't answer, hold Volume Down and Power for about 10 seconds.",
            "",
        ),
    ] {
        entry(ui, name, Line::Text, |ui| {
            ui.label(text);
            if !more.is_empty() {
                ui.label(weak(ui, more));
            }
        });
    }
}
