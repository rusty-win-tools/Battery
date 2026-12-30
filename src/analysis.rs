use crate::report::{Period, Reading, Report};
use chrono::{NaiveDate, Timelike};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    Ac,
    Battery,
    Unspecified,
    Drain,
}

#[derive(Debug, Clone)]
pub struct Interval {
    pub begin: Reading,
    pub end: Reading,
    pub seconds: i64,
    pub source: Source,
    pub state: String,
}

impl Interval {
    fn new(begin: Reading, end: Reading, source: Source, state: String) -> Option<Self> {
        let elapsed = if let Some((a, b)) = begin.utc.zip(end.utc) {
            b - a
        } else {
            end.local? - begin.local?
        };
        let seconds = elapsed.num_seconds();
        if !(1..=86400).contains(&seconds) {
            return None;
        }
        Some(Self {
            begin,
            end,
            seconds,
            source,
            state,
        })
    }
    pub fn delta(&self) -> Option<i64> {
        Some(i64::from(self.end.charge?) - i64::from(self.begin.charge?))
    }
    pub fn on_battery(&self) -> bool {
        matches!(self.source, Source::Battery | Source::Drain)
    }
    pub fn charging(&self) -> bool {
        self.source == Source::Ac && self.delta().is_some_and(|v| v > 0)
    }
    pub fn label(&self) -> &'static str {
        match self.source {
            Source::Ac if self.charging() => "AC · net gain",
            Source::Ac => "AC",
            Source::Battery => "Battery",
            Source::Drain => "Energy drain",
            Source::Unspecified => "Unknown power",
        }
    }
}

pub struct Analysis {
    pub report: Report,
    pub intervals: Vec<Interval>,
    pub runs: Vec<Run>,
    pub gaps: usize,
    pub drain_fallback: bool,
}

pub struct Run {
    pub summary: Interval,
    pub parts: std::ops::Range<usize>,
}

fn sessions(intervals: &[Interval]) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    for (i, s) in intervals.iter().enumerate() {
        if let Some(prev) = runs.last_mut()
            && matches!(s.source, Source::Ac | Source::Battery)
            && prev.summary.source == s.source
            && prev.summary.end == s.begin
        {
            prev.summary.end = s.end;
            prev.summary.seconds += s.seconds;
            prev.parts.end = i + 1;
        } else {
            runs.push(Run {
                summary: s.clone(),
                parts: i..i + 1,
            });
        }
    }
    runs
}

impl Analysis {
    pub fn new(report: Report) -> Self {
        let mut intervals = vec![];
        let mut gaps = 0;
        for pair in report.samples.windows(2) {
            let sample = &pair[0];
            let source = match sample.ac {
                Some(true) => Source::Ac,
                Some(false) => Source::Battery,
                None => Source::Unspecified,
            };
            if let Some(segment) =
                Interval::new(sample.start, pair[1].start, source, sample.state.clone())
            {
                intervals.push(segment);
            } else {
                gaps += 1;
            }
        }
        // EnergyDrains often covers the same time as RecentUsage. Never add both to an estimate.
        let drain_fallback = !report.drains.is_empty()
            && !intervals
                .iter()
                .any(|s| s.on_battery() && s.delta().is_some());
        if drain_fallback {
            for d in &report.drains {
                if let Some(segment) =
                    Interval::new(d.start, d.end, Source::Drain, "EnergyDrains".to_owned())
                {
                    intervals.push(segment);
                } else {
                    gaps += 1;
                }
            }
        }
        if drain_fallback {
            intervals.sort_by_key(|s| s.begin.time());
        }
        let runs = sessions(&intervals);
        Self {
            report,
            intervals,
            runs,
            gaps,
            drain_fallback,
        }
    }

    pub fn nights(&self, from: u32, to: u32) -> Vec<Night> {
        let mut nights = BTreeMap::new();
        for (i, s) in self.intervals.iter().enumerate() {
            let (Some(a), Some(b), Some(delta)) = (s.begin.local, s.end.local, s.delta()) else {
                continue;
            };
            if !s.on_battery() || a >= b {
                continue;
            }
            let night = if a.hour() >= from {
                a.date()
            } else if a.hour() < to {
                let Some(prev) = a.date().pred_opt() else {
                    continue;
                };
                prev
            } else {
                continue;
            };
            let Some(cutoff) = night.succ_opt().and_then(|d| d.and_hms_opt(to, 0, 0)) else {
                continue;
            };
            if b > cutoff {
                continue;
            }
            let n = nights.entry(night).or_insert_with(|| Night {
                date: night,
                seconds: 0,
                loss: 0,
                pp: Some(0.),
                ids: vec![],
                overlaps: 0,
            });
            if let Some(&j) = n.ids.last()
                && self.intervals[j].end.time() > a
            {
                n.overlaps += 1;
                continue;
            }
            n.seconds += s.seconds;
            n.loss -= delta;
            n.pp =
                n.pp.and_then(|total| Some(total + s.begin.percent()? - s.end.percent()?));
            n.ids.push(i);
        }
        nights.into_values().collect()
    }
}

pub struct Night {
    pub date: NaiveDate,
    pub seconds: i64,
    pub loss: i64,
    pub pp: Option<f64>,
    pub ids: Vec<usize>,
    pub overlaps: usize,
}

impl Night {
    pub fn rate(&self) -> f64 {
        self.loss as f64 * 3600. / self.seconds as f64
    }
}

pub fn trend(periods: &[Period]) -> Option<(&Period, &Period, i64)> {
    let mut start: Option<&Period> = None;
    let mut end = None;
    let mut design = None;
    for p in periods {
        if p.changed || (design.is_some() && p.design.is_some() && design != p.design) {
            start = None;
            end = None;
            design = None;
        }
        design = p.design.or(design);
        if p.full.is_some() {
            start.get_or_insert(p);
            end = Some(p);
        }
    }
    let (a, b) = (start?, end?);
    (a.date != b.date).then_some((a, b, i64::from(b.full?) - i64::from(a.full?)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::parse;

    const REPORT: &str = r#"<BatteryReport xmlns="http://schemas.microsoft.com/battery/2012">
    <ReportInformation><LocalScanTime>2026-01-30T08:05:13</LocalScanTime></ReportInformation>
    <Batteries><Battery><Manufacturer>Sample</Manufacturer><DesignCapacity>60000</DesignCapacity><FullChargeCapacity>45000</FullChargeCapacity><SerialNumber>DO-NOT-STORE</SerialNumber></Battery>
    <Battery DesignCapacity="20000" FullChargeCapacity="19000" /></Batteries>
    <RecentUsage>
    <UsageEntry Timestamp="2026-01-30T03:00:00Z" LocalTimestamp="2026-01-29T22:00:00" EntryType="Active" Ac="true" ChargeCapacity="20000" FullChargeCapacity="64000"/>
    <UsageEntry Timestamp="2026-01-30T04:00:00Z" LocalTimestamp="2026-01-29T23:00:00" EntryType="ConnectedStandby" Ac="false" ChargeCapacity="32000" FullChargeCapacity="64000"/>
    <UsageEntry Timestamp="2026-01-30T10:00:00Z" LocalTimestamp="2026-01-30T05:00:00"><Ac>0</Ac><ChargeCapacity>28800</ChargeCapacity><FullChargeCapacity>64000</FullChargeCapacity></UsageEntry>
    <UsageEntry Timestamp="2026-01-30T14:00:00Z" LocalTimestamp="2026-01-30T09:00:00" ChargeCapacity="23000"/>
    </RecentUsage>
    <History>
      <HistoryEntry LocalStartDate="2025-05-01" DesignCapacity="30000" FullChargeCapacity="22000"/>
      <HistoryEntry LocalStartDate="2025-12-01" BatteryChanged="true" DesignCapacity="80000" FullChargeCapacity="67500"/>
      <HistoryEntry LocalStartDate="2026-01-01" DesignCapacity="80000" FullChargeCapacity="64000"/>
    </History>
    <EnergyDrains><EnergyDrain LocalStartTimestamp="2026-01-29T23:00:00" LocalEndTimestamp="2026-01-30T05:00:00" StartChargeCapacity="32000" EndChargeCapacity="28800"/></EnergyDrains>
    </BatteryReport>"#;

    #[test]
    fn health_is_weighted_and_trend_resets_at_replacement() {
        let r = parse(REPORT).unwrap();
        assert_eq!(r.health(), Some(80.));
        assert_eq!(trend(&r.history).unwrap().2, -3500);
        let json = serde_json::to_string(&r).unwrap();
        assert!(!json.contains("DO-NOT-STORE"));
        assert_eq!(parse(&json).unwrap().history.len(), 3);
    }

    #[test]
    fn reports_power_mix_only_when_both_durations_have_known_units() {
        let r = parse(r#"<BatteryReport><History>
            <HistoryEntry StartDate="2026-01-01" ActiveAcTime="P1DT3H" ActiveDcTime="09:00:00" CsAcTime="PT0S" CsDcTime="PT0S"/>
            <HistoryEntry StartDate="2026-01-02" ActiveAcTime="1234" ActiveDcTime="PT30M"/>
        </History></BatteryReport>"#).unwrap();
        assert_eq!(r.history[0].active.share(), Some(75.));
        assert_eq!(r.history[0].standby.share(), None);
        assert_eq!(r.history[1].active.hours(), None);
    }

    #[test]
    fn measured_change_not_just_charger_status_and_no_night_interpolation() {
        let a = Analysis::new(parse(REPORT).unwrap());
        assert!(a.intervals[0].charging());
        assert_eq!(a.intervals[0].delta(), Some(12000));
        let nights = a.nights(21, 8);
        assert_eq!(
            (nights[0].seconds, nights[0].loss, nights[0].pp),
            (21600, 3200, Some(5.))
        );
        assert_eq!(nights[0].date.to_string(), "2026-01-29");
        assert!(a.nights(21, 4).is_empty());
        assert!(!a.drain_fallback);
    }

    #[test]
    fn contiguous_power_sessions_preserve_state_changes_and_split_at_gaps() {
        let a = Analysis::new(parse(&REPORT.replace("Ac=\"false\"", "Ac=\"true\"")).unwrap());
        assert_eq!(a.runs.len(), 2);
        assert_eq!(a.runs[0].parts, 0..2);
        assert_eq!(a.runs[0].summary.delta(), Some(8800));
        assert_eq!(a.runs[0].summary.seconds, 7 * 3600);
        let mut intervals = a.intervals;
        intervals[1].begin.charge = None;
        assert_eq!(sessions(&intervals).len(), 3);
    }

    #[test]
    fn no_false_zero_from_unknown_capacity_or_unplugged_data() {
        let r = parse(r#"<BatteryReport><Batteries><Battery FullChargeCapacity="4294967295" DesignCapacity="0" /></Batteries>
          <EnergyDrains><Drain StartTimestamp="2026-01-01T21:00:00Z" EndTimestamp="2026-01-02T03:00:00Z" StartChargeCapacity="5000" EndChargeCapacity="0"/></EnergyDrains></BatteryReport>"#).unwrap();
        let a = Analysis::new(r);
        assert!(a.report.health().is_none());
        assert_eq!(a.intervals[0].delta(), Some(-5000));
        assert!(a.nights(21, 8).is_empty());
        assert!(parse("<html/>").is_err());
        assert!(parse("<BatteryReport/>").is_err());
        assert!(parse("<!DOCTYPE t SYSTEM 'invalid'><BatteryReport/>").is_err());
    }
}
