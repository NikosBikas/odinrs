//! What the window shows.

use std::path::PathBuf;

use eframe::egui::{
    self, Align, Align2, Color32, FontId, Layout, Rect, RichText, Sense, Stroke, Ui, WidgetInfo,
    pos2, vec2,
};

use super::widgets::{
    AMBER, BLUE, BLUE_DEEP, GREEN, Icon, RED, SLATE, bold, colors, icon, icon_button, icon_label,
    primary, quiet, secondary, strong, tabs, weak,
};
use super::{App, Contents, Mode, Picked, RISKS, Risk, SLOTS, Stage, Tab, stem};
use crate::job::{CANT_OPEN, Row};
use crate::plan::{Slot, is_device_data};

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
        match &self.stage {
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
                0 => band(
                    SLATE,
                    Icon::Plug,
                    "No device",
                    "Connect it with a USB cable and put it in Download Mode.".into(),
                ),
                1 => {
                    let port = devices
                        .port
                        .map(|p| format!(" on {}", p.trim_start_matches("/dev/")));
                    band(
                        BLUE,
                        Icon::Plug,
                        "Device connected",
                        format!("In Download Mode{}", port.unwrap_or_default()),
                    )
                }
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

    pub(super) fn draw(&mut self, ui: &mut Ui) {
        self.header(ui);
        let c = colors(ui);
        if let Some(tab) = self.tab {
            egui::Panel::right("side")
                .exact_size(232.0)
                .resizable(false)
                .show_separator_line(false)
                .frame(egui::Frame::new().fill(c.side).inner_margin(16.0))
                .show(ui, |ui| self.side(ui, tab));
        }
        egui::Panel::bottom("actions")
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(c.ground)
                    .inner_margin(egui::Margin::symmetric(20, 14)),
            )
            .show(ui, |ui| self.actions(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(c.ground))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        egui::Frame::new()
                            .inner_margin(egui::Margin::symmetric(20, 14))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                self.main(ui);
                            });
                    });
            });
    }

    /// One line that says where the whole job is. Writing fills its lower edge.
    fn header(&mut self, ui: &mut Ui) {
        let status = self.status();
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
                        right: 12,
                        top: 10,
                        bottom: 10,
                    }),
            )
            .show(ui, |ui| {
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.spacing_mut().button_padding.x = 8.0;
                    for (tab, name) in [
                        (Tab::Options, "Options"),
                        (Tab::Log, "Log"),
                        (Tab::Guide, "Guide"),
                    ] {
                        let on = self.tab == Some(tab);
                        if quiet(ui, name, on).clicked() {
                            self.tab = (!on).then_some(tab);
                        }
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
                                WidgetInfo::labeled(egui::accesskit::Role::Status, true, &spoken)
                            });
                        });
                    });
                });
            });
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

    fn side(&mut self, ui: &mut Ui, tab: Tab) {
        match tab {
            Tab::Guide => guide(ui),
            Tab::Options => self.options(ui),
            Tab::Log => {
                if self.log.is_empty() {
                    ui.label(weak(
                        ui,
                        "Each step appears here once you start. You can copy it if you need help.",
                    ));
                    return;
                }
                let text = self.log.join("\n");
                if secondary(ui, "Copy log").clicked() {
                    ui.ctx().copy_text(text);
                }
                ui.add_space(6.0);
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for line in &self.log {
                            ui.add(
                                egui::Label::new(RichText::new(line).size(13.0))
                                    .selectable(true)
                                    .wrap(),
                            );
                        }
                    });
            }
        }
    }

    fn options(&mut self, ui: &mut Ui) {
        ui.checkbox(&mut self.restart, "Restart the device when finished");
        ui.add_space(14.0);
        let label = ui.label(strong("Check the model", 14.0));
        ui.add(
            egui::TextEdit::singleline(&mut self.model)
                .hint_text("SM-T220")
                .margin(vec2(8.0, 5.0)),
        )
        .labelled_by(label.id);
        ui.label(weak(
            ui,
            "Optional. Stops if the firmware's file name is for a different model.",
        ));
        ui.add_space(18.0);
        ui.label(strong("Never does", 14.0));
        ui.label(weak(ui, "OdinRS doesn't re-partition. Writing the bootloader or erasing data always asks first, next to the file that does it."));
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
                for note in notes {
                    ui.add_space(4.0);
                    ui.label(weak(ui, plain(note)));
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

    fn setup(&mut self, ui: &mut Ui) {
        let before = self.mode;
        tabs(
            ui,
            &mut self.mode,
            &[
                (Mode::Full, "Full firmware"),
                (Mode::Single, "One partition"),
            ],
        );
        if before != self.mode {
            self.selection_changed();
        }
        ui.add_space(14.0);
        if let Some(note) = &self.drop_note {
            notice(ui, note, None);
            ui.add_space(10.0);
        }
        match self.mode {
            Mode::Full => {
                for i in 0..SLOTS.len() {
                    self.slot(ui, i);
                }
                if self.slots.iter().all(Option::is_none) && self.tab.is_none() {
                    let accent = colors(ui).accent;
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.label(weak(
                            ui,
                            "Drop the files here, or choose each one. First time?",
                        ));
                        if ui
                            .link(RichText::new("Read the guide").size(13.0).color(accent))
                            .clicked()
                        {
                            self.tab = Some(Tab::Guide);
                        }
                    });
                }
            }
            Mode::Single => self.single(ui),
        }
        let ctx = ui.ctx().clone();
        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("drop"));
            let rect = ctx.content_rect();
            let p = ctx.layer_painter(layer);
            p.rect_filled(rect, 0.0, BLUE.gamma_multiply(0.92));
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
                    self.mode = Mode::Single;
                    self.choose_single(&ui.ctx().clone(), p.path);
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
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.set_min_height(30.0);
            match &self.stage {
                Stage::Setup => {
                    let blocker = self.blocker();
                    if primary(ui, "Start", BLUE, blocker.is_none()).clicked() {
                        self.start(&ctx);
                    }
                    if (self.slots.iter().any(Option::is_some) || self.single.is_some())
                        && secondary(ui, "Reset").clicked()
                    {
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
                    let color = if self.risks().is_empty() { BLUE } else { RED };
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
                    if primary(ui, "Done", BLUE, true).clicked() {
                        self.reset();
                    }
                }
                Stage::Stopped { .. } | Stage::Broken { .. } => {
                    if primary(ui, "Back to files", BLUE, true).clicked() {
                        self.stage = Stage::Setup;
                    }
                }
            }
        });
    }
}

enum Action {
    None,
    Pick(PathBuf),
    Remove,
}

fn browse() -> Action {
    rfd::FileDialog::new()
        .add_filter("Firmware", &["md5", "tar", "img", "bin", "lz4", "mbn"])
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

fn guide(ui: &mut Ui) {
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.label(strong("Get the firmware", 14.0));
        ui.label("Download it for your exact model and unzip it. You'll get files starting with BL, AP, CP and CSC.");
        ui.add_space(14.0);
        ui.label(strong("Enter Download Mode", 14.0));
        ui.label("Turn the device off. Hold both volume buttons while you plug in the USB cable, then press Volume Up.");
        ui.label(weak(ui, "Press it briefly. On the warning screen, holding Volume Up can unlock the bootloader, which erases the device. Buttons differ on some models."));
        ui.add_space(14.0);
        ui.label(strong("Add files and press Start", 14.0));
        ui.label("Drop the files anywhere in this window. You'll see exactly what will be written before anything happens.");
        ui.label(weak(ui, "There are two CSC files. HOME_CSC keeps your data. CSC erases it."));
        ui.add_space(14.0);
        ui.label(strong("Stuck in Download Mode?", 14.0));
        ui.label("Hold Volume Down and Power for about 10 seconds.");
    });
}
