#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod analysis;
mod desk;
mod plot;
mod report;
mod views;

use analysis::Analysis;
use desk::Desk;
use pulse_ui::{Palette, Shell, body, eframe, egui::*, header, primary, small};
use std::{path::PathBuf, sync::Arc};

const TABS: &[(&str, &str)] = &[
    ("\u{e83f}", "Health"),
    ("\u{e9d2}", "Capacity"),
    ("\u{e945}", "Sessions"),
    ("\u{e708}", "Overnight"),
    ("\u{e946}", "Report guide"),
];

fn main() {
    pulse_ui::run("Battery", |_, shell| Battery {
        shell,
        desk: Desk::default(),
        data: None,
        origin: String::new(),
        view: views::View::new(),
    });
}

enum Done {
    Loaded(Arc<Analysis>, String),
    Saved(PathBuf),
}

struct Battery {
    shell: Shell,
    desk: Desk<Done>,
    data: Option<Arc<Analysis>>,
    origin: String,
    view: views::View,
}

impl Battery {
    fn generate(&mut self, ctx: &Context) {
        let dir = self.shell.dir.clone();
        self.desk
            .start(ctx, "Asking Windows for a battery report…", move |work| {
                let r = report::collect(work, &dir)?;
                work.step("Analyzing charge readings…")?;
                let data = Arc::new(Analysis::new(r));
                work.check()?;
                Ok(Some(Done::Loaded(data, "This PC".into())))
            });
    }

    fn open(&mut self, ctx: &Context, path: Option<PathBuf>) {
        self.desk
            .start(ctx, "Opening a battery report…", move |work| {
                let Some(path) = desk::pick(path, &["xml", "json"]) else {
                    return Ok(None);
                };
                work.step("Checking report format…")?;
                let r = report::parse(&desk::read(&path)?)?;
                work.step("Analyzing charge readings…")?;
                let data = Arc::new(Analysis::new(r));
                work.check()?;
                Ok(Some(Done::Loaded(
                    data,
                    format!(
                        "Imported · {}",
                        path.file_name().unwrap_or_default().to_string_lossy()
                    ),
                )))
            });
    }

    fn export(&mut self, ctx: &Context) {
        if let Some(data) = self.data.clone() {
            self.desk
                .start(ctx, "Preparing a portable report…", move |work| {
                    let bytes = serde_json::to_vec_pretty(&data.report)?;
                    Ok(desk::export(work, "Battery-report.json", &bytes)?.map(Done::Saved))
                });
        }
    }

    fn welcome(&mut self, ui: &mut Ui, t: Palette) {
        pulse_ui::panel(ui, t, |ui| {
            ui.label(pulse_ui::section(
                "How much charge can your battery still hold?",
            ));
            ui.label("Read Windows’ battery report to see capacity loss, charging sessions and measured overnight changes. Nothing runs in the background between scans.");
            ui.horizontal_wrapped(|ui| {
                if primary(ui, t, "Generate on this PC").clicked() {
                    self.generate(ui.ctx());
                }
                if ui.button("Open report…").clicked() {
                    self.open(ui.ctx(), None);
                }
            });
            ui.label(small(t, "Or drop a powercfg XML report or Battery JSON file here. Generated XML is removed after use. Export to keep a copy of the measurements."));
        });
        views::guide(ui, t, None);
    }
}

impl eframe::App for Battery {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        if let Some(done) = self.desk.poll(ctx) {
            match done {
                Done::Loaded(data, origin) => {
                    self.data = Some(data);
                    self.origin = origin;
                    self.view = views::View::new();
                    self.shell.notice("Battery report ready");
                }
                Done::Saved(path) => self.shell.notice(format!("Saved {}", path.display())),
            }
        }
        if self.view.detail.is_none() {
            desk::shortcuts(ctx, &mut self.view.page, TABS.len());
            let files = pulse_ui::dropped(ctx);
            if !files.is_empty() && (self.desk.busy() || files.len() != 1) {
                self.shell
                    .notice("Drop one report when the current task finishes.");
            } else if !self.desk.busy() {
                if let Some(file) = files.first() {
                    self.open(ctx, Some(file.clone()));
                } else if desk::key(ctx, Key::O) {
                    self.open(ctx, None);
                } else if desk::key(ctx, Key::E) {
                    self.export(ctx);
                } else if desk::key(ctx, Key::R) || ctx.input(|i| i.key_pressed(Key::F5)) {
                    self.generate(ctx);
                }
            }
        }
        self.shell.nav(
            ctx,
            &mut self.view.page,
            TABS,
            "F5   Generate\nCtrl+O   Open\nCtrl+E   Export\nCtrl+1–5   Views",
        );
        let t = self.shell.t;
        body(t).show(ctx, |ui| {
            header(ui, TABS[self.view.page].1, |ui| {
                ui.add_enabled_ui(!self.desk.busy(), |ui| {
                    if primary(ui, t, "Generate")
                        .on_hover_text("Generate on this PC  ·  F5")
                        .clicked()
                    {
                        self.generate(ctx);
                    }
                    if ui.button("Open…").clicked() {
                        self.open(ctx, None);
                    }
                    if ui
                        .add_enabled(self.data.is_some(), Button::new("Export JSON…"))
                        .clicked()
                    {
                        self.export(ctx);
                    }
                });
            });
            self.desk.status(ui, t);
            ScrollArea::vertical()
                .id_salt(("page", self.view.page))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if let Some(data) = &self.data {
                        let time = data
                            .report
                            .scan
                            .map(|d| format!("   ·   Scanned {} local", d.format("%Y-%m-%d %H:%M")))
                            .unwrap_or_default();
                        let text = format!(
                            "{}{time}   ·   {} readings   ·   {} periods",
                            self.origin,
                            data.report.samples.len(),
                            data.report.history.len()
                        );
                        ui.add(Label::new(small(t, &text)).truncate())
                            .on_hover_text(text);
                        self.view.show(ui, t, data);
                    } else if self.view.page == 4 {
                        views::guide(ui, t, None);
                    } else {
                        ui.add_enabled_ui(!self.desk.busy(), |ui| self.welcome(ui, t));
                    }
                });
        });
        if let Some(data) = &self.data {
            self.view.inspect(ctx, t, data);
        }
        self.shell.finish(ctx);
    }
}
