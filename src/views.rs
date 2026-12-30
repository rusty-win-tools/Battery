use crate::{
    analysis::{Analysis, Interval, Source, trend},
    desk::{metrics, pages},
    plot::{Point, bars},
    report::{Reading, Usage, ratio},
};
use pulse_ui::{Palette, badge, egui::*, empty, panel, property, row, section, small};
use std::cmp::Reverse;

fn pct(n: Option<f64>) -> String {
    n.map(|v| format!("{v:.1}%"))
        .unwrap_or_else(|| "Unknown".into())
}
fn energy(n: Option<u32>, unit: &str) -> String {
    n.map(|v| format!("{v} {unit}"))
        .unwrap_or_else(|| "—".into())
}
fn change(s: &Interval, unit: &str) -> String {
    s.delta()
        .map(|v| format!("{v:+} {unit}"))
        .unwrap_or_else(|| "—".into())
}
fn duration(s: i64) -> String {
    if s < 60 {
        format!("{s} s")
    } else {
        format!("{} h {:02} m", s / 3600, s / 60 % 60)
    }
}
fn time(r: Reading) -> String {
    format!(
        "{}{}",
        r.time().format("%Y-%m-%d %H:%M"),
        if r.local.is_none() { " UTC" } else { "" }
    )
}
fn usage_text(u: Usage) -> String {
    let clock = |seconds: Option<u32>| {
        seconds
            .map(|n| duration(i64::from(n)))
            .unwrap_or_else(|| "—".into())
    };
    format!(
        "AC {}   ·   Battery {}   ·   AC share {}",
        clock(u.ac),
        clock(u.dc),
        pct(u.share())
    )
}
fn labels(ui: &mut Ui, names: &[&str], widths: &[f32], t: Palette, header: bool) -> Response {
    let cells = names
        .iter()
        .zip(widths)
        .map(|(&s, &w)| (s, w, Align::Min))
        .collect::<Vec<_>>();
    row(ui, t, &cells, header, false)
}

pub enum Detail {
    Session(usize),
    Run(usize),
    Period(usize),
    Night(usize),
}

pub struct View {
    pub page: usize,
    pub detail: Option<Detail>,
    window: usize,
    history_plot: usize,
    power: usize,
    grouped: bool,
    search: String,
    order: usize,
    night_start: u32,
    night_end: u32,
    offsets: [usize; 3],
}

impl View {
    pub fn new() -> Self {
        Self {
            page: 0,
            detail: None,
            window: 0,
            history_plot: 0,
            power: 0,
            grouped: true,
            search: String::new(),
            order: 0,
            night_start: 21,
            night_end: 8,
            offsets: [0; 3],
        }
    }

    pub fn show(&mut self, ui: &mut Ui, t: Palette, a: &Analysis) {
        match self.page {
            0 => self.health(ui, t, a),
            1 => self.capacity(ui, t, a),
            2 => self.sessions(ui, t, a),
            3 => self.nights(ui, t, a),
            _ => guide(ui, t, Some(a)),
        }
    }

    fn health(&mut self, ui: &mut Ui, t: Palette, a: &Analysis) {
        let r = &a.report;
        let unit = r.unit();
        let health = r.health();
        let net = trend(&r.history)
            .map(|(_, _, d)| format!("{d:+} {unit}"))
            .unwrap_or_else(|| "—".into());
        let measured_ac = a
            .runs
            .iter()
            .filter(|r| r.summary.source == Source::Ac && r.summary.delta().is_some())
            .count();
        let gains = a.runs.iter().filter(|r| r.summary.charging()).count();
        metrics(
            ui,
            t,
            &[
                ("Capacity health", pct(health), "Full ÷ design · installed"),
                ("Historical change", net, "Latest comparable span"),
                (
                    "AC sessions gaining charge",
                    if measured_ac > 0 {
                        format!("{gains} of {measured_ac}")
                    } else {
                        "—".into()
                    },
                    "Measured AC sessions",
                ),
            ],
        );
        panel(ui, t, |ui| {
            ui.label(section("Installed batteries"));
            if r.packs.is_empty() {
                ui.label("No installed batteries listed. Historical readings may be from a previous pack.");
            }
            for (i, p) in r.packs.iter().enumerate() {
                let h = ratio(p.full, p.design);
                ui.horizontal_wrapped(|ui| {
                    badge(ui, t, &format!("Pack {}", i + 1));
                    ui.strong(format!("{}  {}", p.maker, p.chemistry));
                    ui.label(pct(h));
                });
                if let Some(v) = h {
                    pulse_ui::meter(ui, t, (v / 100.) as f32, t.accent);
                }
                let units = if p.relative { "units" } else { "mWh" };
                ui.label(small(
                    t,
                    format!(
                        "Full charge  {}     ·     Design  {}     ·     Cycles  {}",
                        energy(p.full, units),
                        energy(p.design, units),
                        p.cycles
                            .map(|c| c.to_string())
                            .unwrap_or_else(|| "not reported".into())
                    ),
                ));
            }
            ui.label(match health {
                Some(v) if v > 100. => "Above nominal design. Manufacturing variation or an updated gauge estimate can cause this; the meter stops at design capacity.".to_owned(),
                Some(v) => format!("The current full-charge estimate is {:.1}% below design. This describes capacity, not today’s charge level or a prediction of remaining battery life.", 100. - v),
                None => "Health requires non-zero full and design values for every pack. Relative-capacity packs cannot be combined with other packs.".to_owned(),
            });
        });
        panel(ui, t, |ui| {
            ui.label(section("Recent charge level"));
            let start = r.samples.len().saturating_sub(42);
            let points: Vec<_> = r.samples[start..]
                .iter()
                .map(|s| Point {
                    label: s.start.time().format("%b %d · %H:%M").to_string(),
                    value: s.start.percent(),
                    extra: None,
                    hint: format!(
                        "{}   ·   {}\n{}   ·   {}",
                        time(s.start),
                        s.state,
                        pct(s.start.percent()),
                        energy(s.start.charge, unit)
                    ),
                })
                .collect();
            ui.label(small(t, "Last 42 readings · charge as % of full · equal spacing · dots mean missing capacity"));
            if let Some(i) = bars(ui, t, &points, "%") {
                let reading = r.samples[start + i].start;
                if let Some(index) = a
                    .intervals
                    .iter()
                    .position(|s| s.begin == reading || s.end == reading)
                {
                    self.detail = Some(Detail::Session(index));
                } else {
                    self.page = 2;
                }
            }
            ui.horizontal_wrapped(|ui| {
                if ui.button("See capacity history").clicked() {
                    self.page = 1;
                }
                if ui.button("Explore sessions").clicked() {
                    self.page = 2;
                }
                if ui.button("Review nights").clicked() {
                    self.page = 3;
                }
            });
        });
    }

    fn capacity(&mut self, ui: &mut Ui, t: Palette, a: &Analysis) {
        let history = &a.report.history;
        let Some(last) = history.last() else {
            empty(
                ui,
                t,
                "\u{e9d2}",
                "No capacity history",
                "Try a report with several days of use. A single installed capacity cannot establish a trend.",
            );
            return;
        };
        let unit = a.report.unit();
        ui.horizontal_wrapped(|ui| {
            for (i, s) in ["All history", "Last year", "Last 90 days", "Last 30 days"]
                .iter()
                .enumerate()
            {
                if ui.selectable_value(&mut self.window, i, *s).changed() {
                    self.offsets[0] = 0;
                }
            }
        });
        let span = [i64::MAX, 365, 90, 30][self.window];
        let offset = history.partition_point(|p| (last.date - p.date).num_days() >= span);
        let periods = &history[offset..];
        panel(ui, t, |ui| {
            ui.label(section("Full-charge estimate"));
            if let Some((a, b, d)) = trend(periods) {
                ui.label(format!(
                    "{d:+} {unit}   ·   {} to {}   ·   {} days",
                    a.date,
                    b.date,
                    (b.date - a.date).num_days()
                ));
                if let Some(first) = a.full.filter(|n| *n > 0) {
                    let percent = 100. * d as f64 / f64::from(first);
                    ui.label(small(t, format!("{percent:+.1}% relative to the first estimate in this span. This is an observed change, not a forecast.")));
                }
            } else {
                ui.label("Need two dated estimates with comparable design capacity.");
            }
            ui.label(small(t, "Change restarts at a reported replacement or design change. Ranges end at the latest history date. Windows may group days or weeks."));
            let shift = periods.len().saturating_sub(60);
            if history
                .iter()
                .any(|p| p.active.hours().is_some() || p.standby.hours().is_some())
            {
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut self.history_plot, 0, "Capacity");
                    ui.selectable_value(&mut self.history_plot, 1, "Active use");
                    ui.selectable_value(&mut self.history_plot, 2, "Connected standby");
                });
            }
            if self.history_plot != 0 {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(t.series[0], "AC");
                    ui.colored_label(t.series[1], "Battery");
                    ui.label(small(
                        t,
                        "Hours per period · Both durations required · AC is not proof of charging",
                    ));
                });
            }
            let points: Vec<_> = periods[shift..]
                .iter()
                .map(|p| {
                    let label = p.date.to_string();
                    if self.history_plot != 0 {
                        let usage = if self.history_plot == 1 {
                            p.active
                        } else {
                            p.standby
                        };
                        let pair = usage.hours();
                        return Point {
                            label,
                            value: pair.map(|v| v.0),
                            extra: pair.map(|v| v.1),
                            hint: format!("{}\n{}", p.date, usage_text(usage)),
                        };
                    }
                    Point {
                        label,
                        value: p.full.map(f64::from),
                        extra: None,
                        hint: format!(
                            "{}   ·   {}\nFull {}   ·   Design {}",
                            p.date,
                            pct(ratio(p.full, p.design)),
                            energy(p.full, unit),
                            energy(p.design, unit)
                        ),
                    }
                })
                .collect();
            if let Some(i) = bars(
                ui,
                t,
                &points,
                if self.history_plot == 0 {
                    unit
                } else {
                    "hours"
                },
            ) {
                self.detail = Some(Detail::Period(offset + shift + i));
            }
            ui.label(small(t, "Last 60 periods in view, oldest first. Dots are unknown. Gauge estimates can rise as well as fall."));
        });
        let widths = [0.25, 0.25, 0.25, 0.25];
        let range = pages(ui, t, &mut self.offsets[0], periods.len(), 12);
        labels(
            ui,
            &["Period start", "Full charge", "Design", "Health"],
            &widths,
            t,
            true,
        );
        for n in range {
            let i = history.len() - n - 1;
            let p = &history[i];
            if labels(
                ui,
                &[
                    &p.date.to_string(),
                    &energy(p.full, unit),
                    &energy(p.design, unit),
                    &pct(ratio(p.full, p.design)),
                ],
                &widths,
                t,
                false,
            )
            .clicked()
            {
                self.detail = Some(Detail::Period(i));
            }
        }
    }

    fn sessions(&mut self, ui: &mut Ui, t: Palette, a: &Analysis) {
        let unit = a.report.unit();
        if a.intervals.is_empty() {
            empty(
                ui,
                t,
                "\u{e945}",
                "No timed sessions",
                "At least two distinct readings within 24 hours, or an EnergyDrains interval, are required.",
            );
            return;
        }
        ui.horizontal_wrapped(|ui| {
            for (value, text) in [(true, "Power sessions"), (false, "Individual intervals")] {
                if ui
                    .selectable_value(&mut self.grouped, value, text)
                    .changed()
                {
                    self.offsets[1] = 0;
                }
            }
        });
        if self.grouped {
            ui.label(small(t, "Continuous AC or battery use joins readings across state changes. Open a session to see its individual intervals."));
        }
        ui.horizontal_wrapped(|ui| {
            for (i, text) in ["All", "AC gain", "All AC", "On battery", "Unknown"]
                .iter()
                .enumerate()
            {
                if ui.selectable_value(&mut self.power, i, *text).changed() {
                    self.offsets[1] = 0;
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            if pulse_ui::search(ui, &mut self.search, "Date or state · Ctrl+F", 250.).changed() {
                self.offsets[1] = 0;
            }
            if ui.button("Clear").clicked() {
                self.search.clear();
                self.power = 0;
                self.offsets[1] = 0;
            }
            let orders = [
                "Newest first",
                "Longest first",
                "Largest losses",
                "Largest gains",
            ];
            ComboBox::from_id_salt("session order")
                .selected_text(orders[self.order])
                .show_ui(ui, |ui| {
                    for (i, text) in orders.iter().enumerate() {
                        if ui.selectable_value(&mut self.order, i, *text).changed() {
                            self.offsets[1] = 0;
                        }
                    }
                });
        });
        let q = self.search.to_lowercase();
        let count = if self.grouped {
            a.runs.len()
        } else {
            a.intervals.len()
        };
        let mut matched: Vec<_> = (0..count)
            .map(|i| {
                (
                    i,
                    if self.grouped {
                        &a.runs[i].summary
                    } else {
                        &a.intervals[i]
                    },
                )
            })
            .rev()
            .filter(|(i, s)| {
                let include = match self.power {
                    1 => s.charging(),
                    2 => s.source == Source::Ac,
                    3 => s.on_battery(),
                    4 => s.source == Source::Unspecified,
                    _ => true,
                };
                include
                    && (q.is_empty()
                        || s.state.to_lowercase().contains(&q)
                        || time(s.begin).contains(&q)
                        || (self.grouped
                            && a.intervals[a.runs[*i].parts.clone()].iter().any(|part| {
                                part.state.to_lowercase().contains(&q)
                                    || time(part.begin).contains(&q)
                            })))
            })
            .collect();
        match self.order {
            1 => matched.sort_by_key(|(_, s)| Reverse(s.seconds)),
            2 => matched.sort_by_key(|(_, s)| s.delta().unwrap_or(i64::MAX)),
            3 => matched.sort_by_key(|(_, s)| Reverse(s.delta())),
            _ => {}
        }
        ui.label(small(t, format!("{} matches · Power and state at the first reading. AC gain requires a measured increase. Times are report-local unless marked UTC.", matched.len())));
        if matched.is_empty() {
            empty(
                ui,
                t,
                "\u{e721}",
                "No matches",
                "Clear the filter or try another power source.",
            );
            return;
        }
        let range = pages(ui, t, &mut self.offsets[1], matched.len(), 12);
        let widths = [0.31, 0.26, 0.19, 0.24];
        labels(
            ui,
            &["Started", "Power", "Elapsed", "Net change"],
            &widths,
            t,
            true,
        );
        for &(i, s) in &matched[range] {
            if labels(
                ui,
                &[
                    &time(s.begin),
                    s.label(),
                    &duration(s.seconds),
                    &change(s, unit),
                ],
                &widths,
                t,
                false,
            )
            .on_hover_text(&s.state)
            .clicked()
            {
                self.detail = Some(if self.grouped {
                    Detail::Run(i)
                } else {
                    Detail::Session(i)
                });
            }
        }
    }

    fn nights(&mut self, ui: &mut Ui, t: Palette, a: &Analysis) {
        let unit = a.report.unit();
        ui.horizontal_wrapped(|ui| {
            ui.label("Local night");
            for (prefix, value, range) in [
                ("From ", &mut self.night_start, 17..=23),
                ("Until ", &mut self.night_end, 1..=12),
            ] {
                if ui
                    .add(
                        DragValue::new(value)
                            .range(range)
                            .prefix(prefix)
                            .suffix(":00"),
                    )
                    .changed()
                {
                    self.offsets[2] = 0;
                }
            }
        });
        let nights = a.nights(self.night_start, self.night_end);
        ui.label(small(t, "Only measured on-battery intervals entirely within this window. No interpolation, assumed sleep or extrapolation across missing hours. A negative loss means a net gain."));
        if nights.is_empty() {
            empty(
                ui,
                t,
                "\u{e708}",
                "No eligible overnight readings",
                "Widen the hours, or generate a report after an unplugged night. Windows must supply local timestamps and both energy readings.",
            );
            return;
        }
        let start = nights.len().saturating_sub(30);
        panel(ui, t, |ui| {
            ui.label(section("Net drain per observed hour"));
            let points: Vec<_> = nights[start..]
                .iter()
                .map(|n| Point {
                    label: n.date.to_string(),
                    value: Some(n.rate().max(0.)),
                    extra: None,
                    hint: format!(
                        "{}   ·   {} observed\n{:.1} {unit}/h   ·   {} {unit} loss",
                        n.date,
                        duration(n.seconds),
                        n.rate(),
                        n.loss
                    ),
                })
                .collect();
            if let Some(i) = bars(ui, t, &points, &format!("{unit}/h")) {
                self.detail = Some(Detail::Night(start + i));
            }
            ui.label(small(t, "Up to 30 measured nights. Only positive loss draws a bar. Compare nights with similar observed duration and activity."));
        });
        let range = pages(ui, t, &mut self.offsets[2], nights.len(), 10);
        let widths = [0.24, 0.23, 0.27, 0.26];
        labels(
            ui,
            &["Night of", "Observed", "Net loss", "Loss / hour"],
            &widths,
            t,
            true,
        );
        for n in range {
            let i = nights.len() - 1 - n;
            let x = &nights[i];
            if labels(
                ui,
                &[
                    &x.date.to_string(),
                    &duration(x.seconds),
                    &format!("{} {unit}", x.loss),
                    &format!("{:.1} {unit}", x.rate()),
                ],
                &widths,
                t,
                false,
            )
            .clicked()
            {
                self.detail = Some(Detail::Night(i));
            }
        }
    }

    pub fn inspect(&mut self, ctx: &Context, t: Palette, a: &Analysis) {
        let Some(detail) = &self.detail else { return };
        let unit = a.report.unit();
        let modal = Modal::new("detail".into()).frame(pulse_ui::card(t)).show(ctx, |ui| {
            ui.set_width(500.);
            ScrollArea::vertical().max_height(ctx.content_rect().height() - 160.).show(ui, |ui| {
                match *detail {
                    Detail::Session(i) | Detail::Run(i) => {
                        let run = matches!(detail, Detail::Run(_)).then(|| &a.runs[i]);
                        let s = run.map_or_else(|| &a.intervals[i], |r| &r.summary);
                        ui.label(section(format!("{}   ·   {}", s.label(), duration(s.seconds))));
                        property(ui, t, "State at start", &s.state);
                        for (label, reading) in [("From", s.begin), ("To", s.end)] {
                            property(ui, t, label, &time(reading));
                            property(ui, t, "Charge", &format!("{}   ·   {}", energy(reading.charge, unit), pct(reading.percent())));
                        }
                        property(ui, t, "Net change", &change(s, unit));
                        if let Some(d) = s.delta() { property(ui, t, "Average change", &format!("{:+.1} {unit}/h", d as f64 * 3600. / s.seconds as f64)); }
                        if let Some(r) = run {
                            ui.label(section(format!("{} observed intervals", r.parts.len())));
                            let parts = &a.intervals[r.parts.clone()];
                            ScrollArea::vertical().id_salt("session-parts").max_height(155.).show_rows(ui, 36., parts.len(), |ui, range| {
                                for p in &parts[range] {
                                    let line = format!("{}   ·   {}   ·   {}   ·   {}", time(p.begin), duration(p.seconds), change(p, unit), p.state);
                                    ui.add_sized([ui.available_width(), 36.], Label::new(&line).truncate()).on_hover_text(line);
                                }
                            });
                        }
                        ui.label(small(t, "An interval links two observations. Net change includes use and gauge adjustments, not charger wattage. UTC elapsed time is preferred over local time."));
                    }
                    Detail::Period(i) => {
                        let p = &a.report.history[i];
                        ui.label(section(format!("Period starting {}", p.date)));
                        if let Some(end) = p.end { property(ui, t, "End date", &end.to_string()); }
                        property(ui, t, "Design", &energy(p.design, unit));
                        property(ui, t, "Estimated full", &energy(p.full, unit));
                        property(ui, t, "Health", &pct(ratio(p.full, p.design)));
                        if let Some(c) = p.cycles { property(ui, t, "Cycle count", &c.to_string()); }
                        for (name, u) in [("Active use", p.active), ("Connected standby", p.standby)] {
                            if u.ac.is_some() || u.dc.is_some() {
                                ui.strong(name);
                                ui.label(usage_text(u));
                            }
                        }
                        if p.changed { ui.colored_label(t.warning, "Windows recorded a battery change."); }
                    }
                    Detail::Night(i) => {
                        let nights = a.nights(self.night_start, self.night_end);
                        let n = &nights[i];
                        ui.label(section(format!("Night of {}   ·   {} observed", n.date, duration(n.seconds))));
                        ui.label(format!("Net loss: {} {unit}   ·   {:.1} {unit}/h", n.loss, n.rate()));
                        if let Some(p) = n.pp { ui.label(format!("{p:.2} percentage points lost across included intervals")); }
                        if n.overlaps > 0 { ui.colored_label(t.warning, format!("{} overlapping intervals excluded", n.overlaps)); }
                        ScrollArea::vertical().id_salt("night_list").max_height(210.).show_rows(ui, 36., n.ids.len(), |ui, range| {
                            for &i in &n.ids[range] {
                                let s = &a.intervals[i];
                                let label = format!("{} – {}   ·   {}   ·   {}", s.begin.time().format("%H:%M"), s.end.time().format("%H:%M"), change(s, unit), s.state);
                                ui.add_sized([ui.available_width(), 36.], Label::new(&label).truncate()).on_hover_text(label);
                            }
                        });
                    }
                }
            });
            ui.button("Close   ·   Esc").clicked()
        });
        if modal.inner || modal.should_close() {
            self.detail = None;
        }
    }
}

pub fn guide(ui: &mut Ui, t: Palette, analysis: Option<&Analysis>) {
    if let Some(a) = analysis {
        panel(ui, t, |ui| {
            ui.label(section("Coverage"));
            ui.label(format!("{} installed packs   ·   {} energy drain records   ·   {} skipped rows   ·   {} invalid or long gaps", a.report.packs.len(), a.report.drains.len(), a.report.skipped, a.gaps));
            if a.drain_fallback {
                ui.label("Using EnergyDrains for measured battery intervals because RecentUsage lacked usable on-battery pairs.");
            }
            if a.report.unit() == "units" {
                ui.colored_label(t.warning, "Relative capacity reported. Units may not equal mWh; compare only like-for-like readings.");
            }
        });
    }
    for (name, description) in [
        (
            "Start with a report",
            "Generate uses Windows powercfg /batteryreport /xml. Open accepts this XML (not the HTML report) or a Battery JSON export. Generating or opening replaces the in-memory view only after success.",
        ),
        (
            "Read the evidence",
            "Health compares installed full and design capacities. History uses Windows periods; replacement flags or a changed design reset trends. Sessions join continuous AC or battery intervals of up to 24 hours each. Overnight includes active time, not just sleep.",
        ),
        (
            "When a value is missing",
            "A dash or dot means Windows did not supply a usable value. Firmware, policy, desktops without batteries and short reporting windows can limit coverage. Use Open with a saved report if generation fails.",
        ),
        (
            "Private by default",
            "No network or background collector. Export includes capacity, manufacturer, chemistry and dated activity, not computer name or battery serial. Treat reports as private.",
        ),
        (
            "Keyboard",
            "F5 or Ctrl+R generate  ·  Ctrl+O open  ·  Ctrl+E export  ·  Ctrl+1–5 views  ·  Ctrl+F filter sessions  ·  Tab then Enter select  ·  Esc close  ·  Ctrl+B sidebar",
        ),
    ] {
        panel(ui, t, |ui| {
            ui.label(section(name));
            ui.label(description);
        });
    }
}
