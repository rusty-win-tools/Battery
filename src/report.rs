use crate::desk::{Work, read};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, NaiveDate, NaiveDateTime};
use roxmltree::{Document, Node, ParsingOptions};
use serde::{Deserialize, Serialize};
use std::path::Path;

const FORMAT: &str = "rusty.battery/1";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    format: String,
    pub scan: Option<NaiveDateTime>,
    pub packs: Vec<Pack>,
    pub history: Vec<Period>,
    pub samples: Vec<Sample>,
    pub drains: Vec<Drain>,
    pub skipped: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pack {
    pub maker: String,
    pub chemistry: String,
    pub relative: bool,
    pub cycles: Option<u32>,
    pub full: Option<u32>,
    pub design: Option<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Period {
    pub date: NaiveDate,
    pub end: Option<NaiveDate>,
    pub full: Option<u32>,
    pub design: Option<u32>,
    pub changed: bool,
    pub cycles: Option<u32>,
    #[serde(default)]
    pub active: Usage,
    #[serde(default)]
    pub standby: Usage,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Usage {
    pub ac: Option<u32>,
    pub dc: Option<u32>,
}

impl Usage {
    pub fn hours(self) -> Option<(f64, f64)> {
        Some((f64::from(self.ac?) / 3600., f64::from(self.dc?) / 3600.))
    }
    pub fn share(self) -> Option<f64> {
        let (ac, dc) = self.hours()?;
        let total = ac + dc;
        if total == 0. {
            return None;
        }
        Some(100. * ac / total)
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Reading {
    pub utc: Option<NaiveDateTime>,
    pub local: Option<NaiveDateTime>,
    pub charge: Option<u32>,
    pub full: Option<u32>,
}

impl Reading {
    pub fn time(&self) -> NaiveDateTime {
        self.local.or(self.utc).expect("validated reading")
    }
    pub fn percent(&self) -> Option<f64> {
        ratio(self.charge, self.full)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sample {
    pub state: String,
    pub ac: Option<bool>,
    pub start: Reading,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Drain {
    pub start: Reading,
    pub end: Reading,
}

pub fn ratio(amount: Option<u32>, total: Option<u32>) -> Option<f64> {
    Some(f64::from(amount?) * 100. / f64::from(total.filter(|&v| v != 0)?))
}

fn value<'a>(n: Node<'a, '_>, name: &str) -> Option<&'a str> {
    n.attributes()
        .find(|a| a.name().eq_ignore_ascii_case(name))
        .map(|a| a.value())
        .or_else(|| {
            n.children()
                .find(|c| c.is_element() && c.tag_name().name().eq_ignore_ascii_case(name))
                .and_then(|c| c.text())
        })
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

fn number(node: Node<'_, '_>, name: &str) -> Option<u32> {
    value(node, name)?
        .parse::<u32>()
        .ok()
        .filter(|v| *v != u32::MAX)
}

fn capacity(node: Node<'_, '_>, name: &str) -> Option<u32> {
    number(node, name).filter(|v| *v > 0)
}

fn flag(v: Option<&str>) -> Option<bool> {
    match v?.to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "ac" => Some(true),
        "0" | "false" | "no" | "dc" | "battery" => Some(false),
        _ => None,
    }
}

fn timestamp(s: &str, utc: bool) -> Option<NaiveDateTime> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Some(if utc {
            dt.naive_utc()
        } else {
            dt.naive_local()
        });
    }
    let s = s.trim_end_matches('Z');
    NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%.f")
        .ok()
        .or_else(|| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f").ok())
}

fn date(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(s.get(..10)?, "%Y-%m-%d").ok()
}

// Windows reports can use ISO durations or clock strings. A bare number has no safe unit.
fn seconds(s: &str) -> Option<u32> {
    let numeric = |s: &str| s.parse::<f64>().ok().filter(|n| n.is_finite() && *n >= 0.);
    let total = if let Some(rest) = s.strip_prefix('P') {
        let (days, rest) = if let Some((days, rest)) = rest.split_once('D') {
            (numeric(days)?, rest)
        } else {
            (0., rest)
        };
        if rest.is_empty() {
            let total = days * 86400.;
            return (s.ends_with('D') && total <= f64::from(u32::MAX))
                .then_some(total.round() as u32);
        }
        let mut rest = rest.strip_prefix('T')?;
        if rest.is_empty() {
            return None;
        }
        let mut sum = days * 86400.;
        for (key, scale) in [('H', 3600.), ('M', 60.), ('S', 1.)] {
            if let Some((part, tail)) = rest.split_once(key) {
                sum += numeric(part)? * scale;
                rest = tail;
            }
        }
        if !rest.is_empty() {
            return None;
        }
        sum
    } else {
        let mut parts = s.split(':');
        let h = parts.next()?.parse::<u32>().ok()?;
        let m = parts.next()?.parse::<u32>().ok()?;
        let sec = numeric(parts.next()?)?;
        if parts.next().is_some() || m >= 60 || sec >= 60. {
            return None;
        }
        f64::from(h) * 3600. + f64::from(m) * 60. + sec
    };
    (total <= f64::from(u32::MAX)).then_some(total.round() as u32)
}

fn reading(n: Node<'_, '_>, prefix: &str) -> Option<Reading> {
    let utc = value(n, &format!("{prefix}Timestamp")).and_then(|s| timestamp(s, true));
    let local = value(n, &format!("Local{prefix}Timestamp")).and_then(|s| timestamp(s, false));
    local.or(utc)?;
    Some(Reading {
        local,
        utc,
        charge: number(n, &format!("{prefix}ChargeCapacity")),
        full: capacity(n, &format!("{prefix}FullChargeCapacity")),
    })
}

fn xml(text: &str) -> Result<Report> {
    let doc = Document::parse_with_options(
        text,
        ParsingOptions {
            nodes_limit: 400_000,
            ..Default::default()
        },
    )
    .context("Invalid battery XML. Choose powercfg /batteryreport /xml, not the HTML version")?;
    let root = doc.root_element();
    ensure!(
        root.tag_name().name().eq_ignore_ascii_case("BatteryReport"),
        "Expected a Windows BatteryReport XML document or a Battery JSON export."
    );
    let mut report = Report {
        format: FORMAT.to_owned(),
        scan: None,
        packs: vec![],
        history: vec![],
        samples: vec![],
        drains: vec![],
        skipped: 0,
    };
    for section in root.children().filter(Node::is_element) {
        let rows = section.children().filter(Node::is_element);
        match section.tag_name().name().to_ascii_lowercase().as_str() {
            "reportinformation" => {
                report.scan = value(section, "LocalScanTime").and_then(|s| timestamp(s, false));
            }
            "batteries" | "installedbatteries" => {
                for row in rows {
                    report.packs.push(Pack {
                        maker: value(row, "Manufacturer").unwrap_or_default().to_owned(),
                        chemistry: value(row, "Chemistry").unwrap_or_default().to_owned(),
                        cycles: number(row, "CycleCount"),
                        full: capacity(row, "FullChargeCapacity"),
                        design: capacity(row, "DesignCapacity"),
                        relative: flag(value(row, "RelativeCapacity")).unwrap_or(false),
                    });
                }
            }
            "history" | "batterycapacityhistory" | "capacityhistory" => {
                for row in rows {
                    let Some(start) = value(row, "LocalStartDate")
                        .or_else(|| value(row, "StartDate"))
                        .and_then(date)
                    else {
                        report.skipped += 1;
                        continue;
                    };
                    report.history.push(Period {
                        date: start,
                        end: value(row, "LocalEndDate")
                            .or_else(|| value(row, "EndDate"))
                            .and_then(date),
                        full: capacity(row, "FullChargeCapacity"),
                        design: capacity(row, "DesignCapacity"),
                        changed: flag(value(row, "BatteryChanged")).unwrap_or(false),
                        cycles: number(row, "CycleCount"),
                        active: Usage {
                            ac: value(row, "ActiveAcTime").and_then(seconds),
                            dc: value(row, "ActiveDcTime").and_then(seconds),
                        },
                        standby: Usage {
                            ac: value(row, "CsAcTime").and_then(seconds),
                            dc: value(row, "CsDcTime").and_then(seconds),
                        },
                    });
                }
            }
            "recentusage" => {
                for row in rows {
                    if let Some(start) = reading(row, "") {
                        report.samples.push(Sample {
                            start,
                            ac: flag(value(row, "Ac").or_else(|| value(row, "PowerSource"))),
                            state: value(row, "EntryType").unwrap_or("Unspecified").to_owned(),
                        });
                    } else {
                        report.skipped += 1;
                    }
                }
            }
            "energydrains" => {
                for row in rows {
                    if let (Some(start), Some(end)) = (reading(row, "Start"), reading(row, "End")) {
                        report.drains.push(Drain { start, end });
                    } else {
                        report.skipped += 1;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(report)
}

pub fn parse(input: &str) -> Result<Report> {
    let text = input.trim_start_matches('\u{feff}').trim();
    let mut report: Report = if text.starts_with('{') {
        serde_json::from_str(text).context("Invalid Battery JSON export")?
    } else {
        xml(text)?
    };
    ensure!(report.format == FORMAT, "Unsupported Battery file version.");
    ensure!(
        !report.packs.is_empty()
            || !report.history.is_empty()
            || !report.samples.is_empty()
            || !report.drains.is_empty(),
        "No battery records found. Windows may not detect a battery. Try another report."
    );
    ensure!(
        report.packs.len() <= 32
            && report.history.len() <= 8192
            && report.samples.len() + report.drains.len() <= 24000,
        "Too many records. Choose a report covering a shorter period."
    );
    ensure!(
        report
            .packs
            .iter()
            .all(|p| p.maker.len() <= 256 && p.chemistry.len() <= 128)
            && report.samples.iter().all(|s| s.state.len() <= 128),
        "Unexpectedly long battery description"
    );
    for r in report
        .samples
        .iter()
        .map(|s| s.start)
        .chain(report.drains.iter().flat_map(|d| [d.start, d.end]))
    {
        ensure!(
            r.local.is_some() || r.utc.is_some(),
            "Missing sample timestamp"
        );
    }
    report.history.sort_by_key(|h| h.date);
    if report.samples.iter().all(|s| s.start.utc.is_some()) {
        report.samples.sort_by_key(|s| s.start.utc);
    } else {
        report.samples.sort_by_key(|s| s.start.time());
    }
    Ok(report)
}

pub fn collect(work: &Work, dir: &Path) -> Result<Report> {
    let folder = tempfile::Builder::new().prefix("scan-").tempdir_in(dir)?;
    work.command(
        "powercfg.exe",
        &["/batteryreport", "/output", "battery.xml", "/xml"],
        Some(folder.path()),
        45,
    )
    .context("Unable to generate a battery report. Try opening a previously saved XML report.")?;
    work.step("Reading battery history…")?;
    let result = parse(
        &read(&folder.path().join("battery.xml"))
            .context("Windows did not return a readable battery report")?,
    );
    folder
        .close()
        .context("Windows could not remove the working report from the app folder")?;
    result
}

impl Report {
    pub fn unit(&self) -> &'static str {
        if self.packs.iter().any(|p| p.relative) {
            "units"
        } else {
            "mWh"
        }
    }

    pub fn health(&self) -> Option<f64> {
        if self.packs.is_empty() || (self.packs.len() > 1 && self.packs.iter().any(|p| p.relative))
        {
            return None;
        }
        let mut full = 0u64;
        let mut design = 0u64;
        for pack in &self.packs {
            full += u64::from(pack.full.filter(|v| *v > 0)?);
            design += u64::from(pack.design.filter(|v| *v > 0)?);
        }
        Some(100. * full as f64 / design as f64)
    }
}
