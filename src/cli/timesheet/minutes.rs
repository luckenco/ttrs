//! Round only for display. Independent clock rounding can turn a quick task
//! into zero minutes, overlap the next task, or change the sum of the rows.
use std::collections::BTreeMap;

use jiff::Timestamp;

use super::{Error, Row, Segment, core_error};

pub(super) const US: i128 = 60_000_000;

pub(super) fn format(minutes: i128) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

fn choices(time: Timestamp) -> std::ops::RangeInclusive<i128> {
    let us = i128::from(time.as_microsecond());
    us.div_euclid(US)..=-(-us).div_euclid(US)
}

#[derive(Clone, Copy)]
struct Step {
    start: i128,
    stop: i128,
    previous: usize,
}

// For each possible (minutes so far, end clock), keep the best path only.
// Prefer visible entries, then minimize squared start, end and duration errors.
// Bound running drift to half a billing increment so work stays linear even
// on very long reports. The final sum must match the exact whole minutes.
fn reconcile(segments: &[Segment<'_>]) -> Vec<Step> {
    let mut paths = Vec::new();
    let mut states = BTreeMap::from([((0, i128::MIN), ((0usize, 0i128), 0))]);
    let mut elapsed = 0;
    let mut previous_stop = None;
    for segment in segments {
        elapsed += segment.elapsed_us();
        let mut next = BTreeMap::new();
        for start in choices(segment.start) {
            for stop in choices(segment.stop) {
                if stop < start {
                    continue;
                }
                let a = start * US - i128::from(segment.start.as_microsecond());
                let b = stop * US - i128::from(segment.stop.as_microsecond());
                let error = a * a + b * b + (b - a).pow(2);
                for (&(minutes, last), &((zeros, cost), previous)) in &states {
                    if start < last && previous_stop.is_some_and(|t| t <= segment.start) {
                        continue;
                    }
                    let sum = minutes + stop - start;
                    if (sum * US - elapsed).abs() > 15 * US {
                        continue;
                    }
                    let score = (zeros + usize::from(stop == start), cost + error);
                    let step = Step {
                        start,
                        stop,
                        previous,
                    };
                    let best = next.entry((sum, stop)).or_insert_with(|| {
                        paths.push(step);
                        (score, paths.len() - 1)
                    });
                    if score < best.0 {
                        best.0 = score;
                        paths[best.1] = step;
                    }
                }
            }
        }
        states = next;
        previous_stop = Some(segment.stop);
    }
    let (_, mut index) = states
        .into_iter()
        .filter(|((minutes, _), _)| *minutes == elapsed / US)
        .map(|(_, value)| value)
        .min_by_key(|(score, _)| *score)
        .expect("whole minutes can be distributed across the report");
    let mut steps = Vec::with_capacity(segments.len());
    for _ in segments {
        let step = paths[index];
        steps.push(step);
        index = step.previous;
    }
    steps.reverse();
    steps
}

fn clock(segment: &Segment<'_>, minute: i128) -> Result<String, Error> {
    let time = Timestamp::from_microsecond((minute * US) as i64).map_err(core_error)?;
    if time == segment.tomorrow {
        return Ok("24:00".into());
    }
    Ok(time
        .to_zoned(segment.project.billing_timezone().clone())
        .strftime("%H:%M")
        .to_string())
}

pub(super) fn display<'a>(segments: &'a [Segment<'_>]) -> Result<Vec<Row<'a>>, Error> {
    segments
        .iter()
        .zip(reconcile(segments))
        .map(|(segment, step)| {
            Ok(Row {
                project: segment.project.name(),
                agreement: segment.agreement,
                timezone: segment
                    .project
                    .billing_timezone()
                    .iana_name()
                    .expect("project uses an IANA zone"),
                date: segment.date,
                scope: &segment.scope,
                from: clock(segment, step.start)?,
                to: clock(segment, step.stop)?,
                duration: format(step.stop - step.start),
            })
        })
        .collect()
}
