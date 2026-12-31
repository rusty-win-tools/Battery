use anyhow::{Context, Result, bail, ensure};
use rusty_battery_engine::{
    analysis::{Analysis, Interval, Source, trend},
    desk,
    report::{self, Period, Reading, Report, ratio},
};
use serde_json::{Value, json};
use std::{
    cmp::Reverse,
    os::windows::fs::MetadataExt,
    path::{Component, Path},
    sync::Arc,
    thread::{self, JoinHandle},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_REPARSE_POINT, GetDriveTypeW,
};
use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

#[derive(Default)]
pub struct Engine {
    analysis: Option<Analysis>,
    generation: Option<Generation>,
}

struct Generation {
    work: Arc<desk::Work>,
    worker: JoinHandle<Result<Report>>,
}

impl Drop for Engine {
    fn drop(&mut self) {
        if let Some(job) = self.generation.take() {
            job.work.cancel();
            let _ = job.worker.join();
        }
    }
}

fn input(request: &Value) -> Result<&Path> {
    let path = match request.get("inputs") {
        None => &request["path"],
        Some(Value::Array(items)) if items.len() == 1 && request["path"].is_null() => &items[0],
        _ => bail!("Choose exactly one Battery XML or JSON report."),
    };
    Ok(Path::new(
        path.as_str().context("Choose a local report file.")?,
    ))
}

fn open(file: &Path) -> Result<Report> {
    let mut current = file
        .ancestors()
        .last()
        .context("Choose a local file.")?
        .to_owned();
    for part in file.components().skip(2) {
        let Component::Normal(name) = part else {
            bail!("Choose a direct path to a local file.")
        };
        current.push(name);
        let info = std::fs::symlink_metadata(&current)?;
        ensure!(
            info.file_attributes() & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_REPARSE_POINT) == 0,
            "Copy this report out of links or offline folders first."
        );
    }
    let body = desk::read(file)?;
    let json = file
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("json"));
    ensure!(
        body.trim_start().starts_with(if json { '{' } else { '<' }),
        "The report contents do not match the extension."
    );
    report::parse(&body)
}

fn status(s: &SYSTEM_POWER_STATUS) -> Value {
    let installed = (s.BatteryFlag != 255).then_some(s.BatteryFlag & 128 == 0);
    let present = installed != Some(false);
    let level = (present && s.BatteryLifePercent <= 100).then_some(s.BatteryLifePercent);
    let charging = (installed == Some(true)).then_some(s.BatteryFlag & 8 != 0);
    let remaining = (present && s.ACLineStatus == 0 && s.BatteryLifeTime != u32::MAX)
        .then_some(s.BatteryLifeTime);
    json!({
        "installed": installed, "level": level, "charging": charging, "remaining": remaining,
        "source": match s.ACLineStatus { 0 => "On battery", 1 => "Plugged in", _ => "Power source unknown" },
        "saver": match s.SystemStatusFlag { 0 => "Off", 1 => "On", _ => "Unknown" }
    })
}

fn timestamp(r: Reading) -> String {
    format!(
        "{}{}",
        r.time().format("%Y-%m-%d %H:%M:%S"),
        if r.local.is_none() { " UTC" } else { "" }
    )
}

fn change(periods: &[Period]) -> Value {
    trend(periods).map_or(Value::Null, |(a, b, delta)| {
        json!({
            "begin":a.date, "end":b.date, "delta":delta,
            "percent":a.full.filter(|v| *v != 0).map(|n| delta as f64 * 100. / f64::from(n))
        })
    })
}

fn overview(a: &Analysis) -> Value {
    let report = &a.report;
    let measured = a
        .runs
        .iter()
        .filter(|r| r.summary.source == Source::Ac && r.summary.delta().is_some())
        .count();
    let gains = a.runs.iter().filter(|r| r.summary.charging()).count();
    json!({
        "health":report.health(), "unit":report.unit(), "trend":change(&report.history),
        "scan":report.scan.map(|s| s.format("%Y-%m-%d %H:%M").to_string()),
        "packs":report.packs.iter().map(|p| json!({"pack":p, "health":ratio(p.full,p.design)})).collect::<Vec<_>>(),
        "charge":report.samples.iter().rev().take(42).map(|s| json!({
            "when":timestamp(s.start), "percent":s.start.percent(), "state":s.state
        })).collect::<Vec<_>>(),
        "gaps":a.gaps, "skipped":report.skipped, "fallback":a.drain_fallback,
        "samples":report.samples.len(), "periods":report.history.len(), "sessions":a.runs.len(),
        "drains":report.drains.len(),"intervals":a.intervals.len(),
        "gains":gains, "measured":measured
    })
}

fn page(items: impl ExactSizeIterator<Item = Value>, request: &Value) -> Value {
    let total = items.len();
    let start = request["offset"].as_u64().unwrap_or(0) as usize;
    let rows = items.skip(start).take(100).collect::<Vec<_>>();
    json!({"total":total, "rows":rows})
}

fn periods(a: &Analysis, request: &Value) -> Value {
    let history = &a.report.history;
    let days = request["days"]
        .as_i64()
        .filter(|v| *v > 0)
        .unwrap_or(i64::MAX);
    let start = history.last().map_or(0, |latest| {
        history.partition_point(|p| (latest.date - p.date).num_days() >= days)
    });
    let selected = &history[start..];
    let rows = selected.iter().rev().map(|p| json!({
        "period":p, "health":ratio(p.full,p.design), "active_share":p.active.share(), "standby_share":p.standby.share(),
        "active_hours":p.active.hours(),"standby_hours":p.standby.hours()
    }));
    let mut result = page(rows, request);
    result["trend"] = change(selected);
    result
}

fn interval(i: &Interval) -> Value {
    json!({
        "begin":timestamp(i.begin), "end":timestamp(i.end), "state":i.state, "power":i.label(),
        "seconds":i.seconds, "delta":i.delta(), "rate":i.delta().map(|n|n as f64*3600./i.seconds as f64),
        "before":i.begin.charge, "after":i.end.charge,
        "from_pct":i.begin.percent(), "to_pct":i.end.percent()
    })
}

fn sessions(a: &Analysis, request: &Value) -> Value {
    let grouped = request["grouped"].as_bool().unwrap_or(true);
    let query = request["query"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let n = if grouped {
        a.runs.len()
    } else {
        a.intervals.len()
    };
    let mut selected = (0..n)
        .rev()
        .filter_map(|i| {
            let (s, parts, start) = if grouped {
                let run = &a.runs[i];
                (
                    &run.summary,
                    &a.intervals[run.parts.clone()],
                    run.parts.start,
                )
            } else {
                (&a.intervals[i], &a.intervals[i..=i], i)
            };
            let power = match request["power"].as_str() {
                Some("gain") => s.charging(),
                Some("ac") => s.source == Source::Ac,
                Some("battery") => s.on_battery(),
                Some("unknown") => s.source == Source::Unspecified,
                _ => true,
            };
            let matched = query.is_empty()
                || parts.iter().any(|p| {
                    p.state.to_lowercase().contains(&query)
                        || timestamp(p.begin).to_lowercase().contains(&query)
                });
            (power && matched).then_some((s, parts, start))
        })
        .collect::<Vec<_>>();
    match request["order"].as_str() {
        Some("duration") => selected.sort_by_key(|(s, ..)| Reverse(s.seconds)),
        Some("loss") => selected.sort_by_key(|(s, ..)| s.delta().unwrap_or(i64::MAX)),
        Some("gain") => selected.sort_by_key(|(s, ..)| Reverse(s.delta())),
        _ => {}
    }
    page(
        selected.into_iter().map(|(s, parts, start)| {
            let mut row = interval(s);
            row["count"] = json!(parts.len());
            row["ids"] = json!((start..start + parts.len()).collect::<Vec<_>>());
            row["parts"] = json!(parts.iter().take(32).map(interval).collect::<Vec<_>>());
            row
        }),
        request,
    )
}

fn nights(a: &Analysis, request: &Value) -> Result<Value> {
    let from = request["from"].as_u64().unwrap_or(21);
    let to = request["to"].as_u64().unwrap_or(8);
    ensure!(
        (17..=23).contains(&from) && (1..=12).contains(&to),
        "Choose an evening and morning hour."
    );
    let rows = a.nights(from as u32, to as u32).into_iter().rev().map(|n| {
        json!({
            "date":n.date, "seconds":n.seconds, "loss":n.loss, "points":n.pp, "rate":n.rate(),
            "overlaps":n.overlaps, "count":n.ids.len(), "ids":n.ids,
            "parts":n.ids.iter().take(32).map(|i| interval(&a.intervals[*i])).collect::<Vec<_>>()
        })
    });
    Ok(page(rows, request))
}

impl Engine {
    fn install(&mut self, report: Report) -> Value {
        let a = Analysis::new(report);
        let summary = overview(&a);
        self.analysis = Some(a);
        summary
    }

    fn finish_generation(&mut self) -> Result<Value> {
        let job = self
            .generation
            .take()
            .context("No generation is running.")?;
        let report = job
            .worker
            .join()
            .map_err(|_| anyhow::anyhow!("Generation stopped unexpectedly."))?;
        if job.work.cancelled() {
            return Ok(json!({"cancelled":true}));
        }
        Ok(self.install(report?))
    }

    pub fn handle(&mut self, request: &Value) -> Result<Value> {
        let op = request["op"].as_str().context("Choose an operation.")?;
        let path = || -> Result<&Path> {
            let file = if op == "open" {
                input(request)?
            } else {
                Path::new(request["path"].as_str().context("Choose a file.")?)
            };
            ensure!(crate::store::local(file), "Choose a file on a local drive.");
            let root = [
                file.as_os_str().as_encoded_bytes()[0] as u16,
                b':' as u16,
                b'\\' as u16,
                0,
            ];
            ensure!(
                matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 5 | 6),
                "Choose a local file, not a network location."
            );
            ensure!(
                file.extension().is_some_and(
                    |e| e.eq_ignore_ascii_case("xml") || e.eq_ignore_ascii_case("json")
                ),
                "Choose a battery XML report or Battery JSON file."
            );
            Ok(file)
        };
        match op {
            "cancel" => {
                if let Some(job) = &self.generation {
                    job.work.cancel();
                }
                return Ok(json!(self.generation.is_some()));
            }
            "progress" => {
                let job = self
                    .generation
                    .as_ref()
                    .context("No generation is running.")?;
                if !job.worker.is_finished() {
                    return Ok(json!({"phase":job.work.phase()}));
                }
                return self.finish_generation();
            }
            "generate" | "open" | "export" if self.generation.is_some() => {
                bail!("Wait for generation or cancel it first.")
            }
            "status" => {
                let mut s = SYSTEM_POWER_STATUS::default();
                ensure!(
                    unsafe { GetSystemPowerStatus(&mut s) } != 0,
                    "Windows did not provide current power status."
                );
                return Ok(status(&s));
            }
            "open" => {
                let report = open(path()?)?;
                return Ok(self.install(report));
            }
            "generate" => {
                let dir = crate::data_dir()?;
                let work = Arc::new(desk::Work::default());
                let token = Arc::clone(&work);
                let worker = thread::Builder::new()
                    .name("Battery history".into())
                    .spawn(move || report::collect(&token, &dir))?;
                self.generation = Some(Generation { work, worker });
                return Ok(json!({"phase":"Starting battery report…"}));
            }
            _ => {}
        }
        let a = self
            .analysis
            .as_ref()
            .context("Generate or open a report on Health first.")?;
        match op {
            "periods" => Ok(periods(a, request)),
            "sessions" => Ok(sessions(a, request)),
            "nights" => nights(a, request),
            "parts" => {
                let ids = request["ids"]
                    .as_array()
                    .context("Choose a session or night.")?;
                ensure!((1..=32).contains(&ids.len()), "Choose a page of intervals.");
                let items = ids
                    .iter()
                    .map(|id| {
                        let id = id.as_u64().context("Invalid interval number.")? as usize;
                        Ok(interval(
                            a.intervals
                                .get(id)
                                .context("The report changed. Select a session again.")?,
                        ))
                    })
                    .collect::<Result<Vec<_>>>()?;
                Ok(Value::Array(items))
            }
            "export" => {
                let bytes = serde_json::to_vec_pretty(&a.report)?;
                desk::save_json(path()?, &bytes, request["replace"] == true)?;
                Ok(json!(true))
            }
            _ => bail!("Unknown Battery operation"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handoff_does_not_replace_the_active_report_on_invalid_input() -> Result<()> {
        let report = report::parse(
            r#"<BatteryReport><History><P StartDate="2025-01-01" FullChargeCapacity="1200"/></History></BatteryReport>"#,
        )?;
        let mut engine = Engine::default();
        engine.install(report);
        for inputs in [
            json!([]),
            json!(["C:\\one.xml", "C:\\two.xml"]),
            json!(["\\\\other\\report.xml"]),
            json!(["C:\\report.html"]),
        ] {
            assert!(
                engine
                    .handle(&json!({"op":"open","inputs":inputs}))
                    .is_err()
            );
        }
        assert_eq!(engine.handle(&json!({"op":"periods"}))?["total"], 1);
        Ok(())
    }

    #[test]
    fn cancelled_generation_never_replaces_current_capacity_history() -> Result<()> {
        let report = report::parse(
            r#"<BatteryReport><History><P StartDate="2025-01-01" FullChargeCapacity="1200"/></History></BatteryReport>"#,
        )?;
        let mut engine = Engine::default();
        engine.install(report);
        let work = Arc::new(desk::Work::default());
        let worker = thread::spawn(|| {
            report::parse(
                r#"<BatteryReport><History><P StartDate="2026-01-01" FullChargeCapacity="4000"/></History></BatteryReport>"#,
            )
        });
        engine.generation = Some(Generation { work, worker });
        assert_eq!(engine.handle(&json!({"op":"cancel"}))?, true);
        assert_eq!(engine.finish_generation()?["cancelled"], true);
        let view = engine.handle(&json!({"op":"periods"}))?;
        assert_eq!(view["rows"][0]["period"]["full"], 1200);
        Ok(())
    }

    #[test]
    fn unknown_charge_and_missing_pack_do_not_look_empty_or_charging() {
        for flag in [255, 128] {
            let s = SYSTEM_POWER_STATUS {
                BatteryFlag: flag,
                BatteryLifePercent: 255,
                BatteryLifeTime: u32::MAX,
                ..Default::default()
            };
            let value = status(&s);
            assert!(
                value["level"].is_null()
                    && value["remaining"].is_null()
                    && value["charging"].is_null()
            );
        }
    }

    #[test]
    fn filter_matches_a_state_inside_a_combined_run_and_reports_the_same_night() {
        let report = report::parse(r#"<BatteryReport><RecentUsage>
            <E LocalTimestamp="2026-08-01T22:00:00" EntryType="Active" Ac="false" ChargeCapacity="2000"/>
            <E LocalTimestamp="2026-08-01T23:00:00" EntryType="Standby" Ac="false" ChargeCapacity="1800"/>
            <E LocalTimestamp="2026-08-02T03:00:00" Ac="true" ChargeCapacity="1500"/>
            </RecentUsage></BatteryReport>"#).unwrap();
        let mut engine = Engine::default();
        engine.install(report);
        let grouped = engine
            .handle(&json!({"op":"sessions","query":"stand","power":"battery"}))
            .unwrap();
        assert_eq!(grouped["rows"][0]["delta"], -500);
        assert_eq!(grouped["rows"][0]["parts"][1]["delta"], -300);
        let nights = engine
            .handle(&json!({"op":"nights","from":22,"to":4}))
            .unwrap();
        assert_eq!(nights["rows"][0]["rate"], 100.);
        assert!(engine.handle(&json!({"op":"nights","from":1})).is_err());
    }

    #[test]
    fn hours_require_both_durations_and_interval_pages_preserve_gaps() -> Result<()> {
        let doc = report::parse(
            r#"<BatteryReport><History>
            <P StartDate="2025-10-01" ActiveAcTime="PT2H" ActiveDcTime="PT30M" CsDcTime="PT5M"/>
            </History><RecentUsage>
            <E LocalTimestamp="2025-10-01T23:00:00" Ac="false" ChargeCapacity="4000"/>
            <E LocalTimestamp="2025-10-01T23:30:00" Ac="true" ChargeCapacity="3800"/>
            <E LocalTimestamp="2025-10-02T01:00:00" Ac="false" ChargeCapacity="4900"/>
            <E LocalTimestamp="2025-10-02T02:00:00" Ac="true" ChargeCapacity="4700"/>
            </RecentUsage></BatteryReport>"#,
        )?;
        let mut engine = Engine::default();
        engine.install(doc);
        let view = engine.handle(&json!({"op":"periods"}))?;
        assert_eq!(view["rows"][0]["active_hours"], json!([2., 0.5]));
        assert!(view["rows"][0]["standby_hours"].is_null());
        let nights = engine.handle(&json!({"op":"nights"}))?;
        let parts = engine.handle(&json!({"op":"parts","ids":nights["rows"][0]["ids"]}))?;
        assert_eq!(parts[0]["rate"], -400.);
        assert_eq!(parts[1]["rate"], -200.);
        assert!(engine.handle(&json!({"op":"parts","ids":[3]})).is_err());
        Ok(())
    }

    #[test]
    fn capacity_filter_is_relative_to_report_not_wall_clock() {
        let doc = report::parse(
            r#"<BatteryReport><History>
            <P StartDate="2024-01-01" FullChargeCapacity="5000"/>
            <P StartDate="2024-02-01" FullChargeCapacity="4100"/>
            <P StartDate="2024-02-15" FullChargeCapacity="4000"/>
            </History></BatteryReport>"#,
        )
        .unwrap();
        let result = periods(&Analysis::new(doc), &json!({"days":30}));
        assert_eq!(result["total"], 2);
        assert_eq!(result["trend"]["delta"], -100);
    }
}
