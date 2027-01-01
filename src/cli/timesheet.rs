use std::{
    borrow::Cow,
    collections::BTreeMap,
    fs,
    io::{BufWriter, Write},
    path::Path,
    process::Command,
};

use jiff::{Timestamp, civil::Date, tz::TimeZone};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tt::model;

use super::{Error, TimesheetTarget, app, app::core_error, backend::Backend};

mod minutes;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Settings {
    sender: Vec<String>,
    clients: BTreeMap<String, Vec<String>>,
}

#[derive(Serialize)]
struct Sheet<'a> {
    number: String,
    period: String,
    issued: Date,
    sender: &'a [String],
    client: &'a str,
    address: &'a [String],
    project: &'a str,
    agreement: &'a str,
    timezone: &'a str,
    rows: Vec<Row<'a>>,
    days: usize,
    entries: usize,
    total: String,
    average: String,
    billable: String,
}

struct Segment<'a> {
    project: &'a model::Project,
    agreement: &'a str,
    scope: String,
    date: Date,
    start: Timestamp,
    stop: Timestamp,
    tomorrow: Timestamp,
}

#[derive(Serialize)]
struct Row<'a> {
    project: &'a str,
    agreement: &'a str,
    timezone: &'a str,
    date: Date,
    scope: &'a str,
    from: String,
    to: String,
    duration: String,
}

pub(super) fn export(
    tracker: &Backend,
    target: TimesheetTarget,
    month: &str,
    output: &Path,
) -> Result<(), Error> {
    let (client_id, project_id, agreement_id) = match target {
        TimesheetTarget::Client(name) => {
            (Some(app::resolve_client(tracker, &name)?.id()), None, None)
        }
        TimesheetTarget::Project(name) => {
            let project = app::resolve_project(tracker, &name)?;
            (Some(project.client()), Some(project.id()), None)
        }
        TimesheetTarget::Agreement(reference) => {
            let agreement = app::resolve_agreement(tracker, &reference)?;
            (None, Some(agreement.project()), Some(agreement.id()))
        }
        TimesheetTarget::All => (None, None, None),
    };
    let view = tracker.overview().map_err(core_error)?;
    let stamp = tracker.last_stamp().expect("overview sets a read stamp");
    let issued = stamp.calculated_at.to_zoned(tracker.display_zone()).date();
    let month = parse_month(month, issued)?;
    let next = month.last_of_month().tomorrow().map_err(core_error)?;
    let config = app::config_home()?;
    let settings = match fs::read(config.join("timesheet.json")) {
        Ok(data) => serde_json::from_slice::<Settings>(&data)
            .map_err(|e| Error::usage(format!("timesheet.json: {e}")))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Settings::default(),
        Err(e) => return Err(core_error(e)),
    };
    let template = match fs::read_to_string(config.join("timesheet.typ")) {
        Ok(source) => Cow::Owned(source),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Cow::Borrowed(include_str!("timesheet.typ"))
        }
        Err(e) => return Err(core_error(e)),
    };

    let period = month.strftime("%Y-%m").to_string();
    let client_files = file_parts(view.clients.iter().map(model::Client::name));
    let mut generated = false;
    for client in &view.clients {
        if client_id.is_some_and(|id| id != client.id()) {
            continue;
        }
        let projects = view.projects.iter().filter(|p| p.client() == client.id());
        let project_files = file_parts(projects.clone().map(model::Project::name));
        for project in projects.filter(|p| {
            project_id.is_none_or(|id| id == p.id())
                && p.archived_on().is_none_or(|day| day >= month)
        }) {
            let zone = project.billing_timezone();
            let begin = midnight(month, zone)?;
            let end = midnight(next, zone)?;
            let mut agreements: Vec<_> = view
                .agreements
                .iter()
                .filter(|a| a.project() == project.id())
                .collect();
            agreements.sort_unstable_by_key(|a| a.effective_on());
            let agreement_files = file_parts(agreements.iter().map(|a| a.name()));
            let mut agreements = agreements.into_iter().peekable();
            while let Some(agreement) = agreements.next() {
                if agreement.effective_on() >= next {
                    break;
                }
                // Replacement terms take effect at the start of their billing day.
                if agreements.peek().is_some_and(|a| a.effective_on() <= month)
                    || agreement_id.is_some_and(|id| id != agreement.id())
                {
                    continue;
                }
                let mut work = tracker.entries(agreement.id()).map_err(core_error)?;
                let read = tracker.last_stamp().expect("entries set a read stamp");
                if read.authority != stamp.authority || read.revision != stamp.revision {
                    return Err(Error::runtime(
                        "work changed during export; rerun the command",
                    ));
                }
                work.retain(|entry| entry.started_at() < end && entry.ended_at() > begin);
                if work.is_empty() && agreement_id.is_none() {
                    continue;
                }
                let entries = work.len();
                let mut segments = Vec::with_capacity(entries);
                for entry in work {
                    split_days(
                        &mut segments,
                        project,
                        agreement.name(),
                        entry.scope(),
                        entry.started_at().max(begin),
                        entry.ended_at().min(end),
                    )?;
                }
                segments.sort_by_key(|row| row.start);
                let days = segments.chunk_by(|a, b| a.date == b.date).count();
                let elapsed: i128 = segments.iter().map(Segment::elapsed_us).sum();
                let day_minutes = days as i128 * minutes::US;
                let half_hour = 30 * minutes::US;
                let mut number = format!("{period} / {} / {}", client.name(), project.name());
                let mut filename = format!(
                    "{period}_{}__{}",
                    client_files[client.name()],
                    project_files[project.name()]
                );
                if agreement_files.len() > 1 {
                    number.push_str(" / ");
                    number.push_str(agreement.name());
                    filename.push_str("__");
                    filename.push_str(&agreement_files[agreement.name()]);
                }
                filename.push_str("_Timesheet.pdf");
                let sheet = Sheet {
                    number,
                    period: month.strftime("%B %Y").to_string(),
                    issued,
                    sender: &settings.sender,
                    client: client.name(),
                    address: settings
                        .clients
                        .get(client.name())
                        .map_or(&[], Vec::as_slice),
                    project: project.name(),
                    agreement: agreement.name(),
                    timezone: zone.iana_name().expect("project uses an IANA zone"),
                    rows: minutes::display(&segments)?,
                    days,
                    entries,
                    total: minutes::format(elapsed / minutes::US),
                    average: if days == 0 {
                        "-".into()
                    } else {
                        minutes::format((elapsed + day_minutes / 2) / day_minutes)
                    },
                    billable: minutes::format((elapsed + half_hour / 2) / half_hour * 30),
                };
                render(&sheet, &template, output, &filename)?;
                generated = true;
            }
        }
    }
    if !generated {
        app::line(format_args!("No completed work for {period}."))?;
    }
    Ok(())
}

// Include all siblings, even for a single export, so the batch and individual
// commands agree. Reserve "__" for component boundaries and "~" for
// names that would otherwise collide on a case-insensitive filesystem.
fn file_parts<'a>(names: impl Iterator<Item = &'a str>) -> BTreeMap<&'a str, String> {
    let mut counts = BTreeMap::new();
    let mut parts = BTreeMap::new();
    for name in names {
        let mut words = name
            .split(|c: char| !c.is_alphanumeric() && c != '-')
            .filter(|word| !word.is_empty());
        let mut part = words.next().unwrap_or_default().to_owned();
        for word in words {
            part.push('_');
            part.push_str(word);
        }
        *counts.entry(part.to_lowercase()).or_insert(0) += 1;
        parts.insert(name, part);
    }
    for (name, part) in &mut parts {
        // Three components with optional 13-byte suffixes must fit in 255 bytes.
        if part.is_empty() || part.len() > 63 || counts[&part.to_lowercase()] > 1 {
            part.truncate(part.floor_char_boundary(63));
            let digest = format!("{:x}", Sha256::digest(name.as_bytes()));
            part.push('~');
            part.push_str(&digest[..12]);
        }
    }
    parts
}

fn parse_month(value: &str, today: Date) -> Result<Date, Error> {
    if value == "previous" {
        return Ok(today
            .first_of_month()
            .yesterday()
            .map_err(core_error)?
            .first_of_month());
    }
    if value.len() == 7
        && let Ok(date) = format!("{value}-01").parse::<Date>()
    {
        return Ok(date);
    }
    Err(Error::usage("--month must be YYYY-MM or previous"))
}

fn midnight(date: Date, zone: &TimeZone) -> Result<Timestamp, Error> {
    zone.to_timestamp(date.at(0, 0, 0, 0)).map_err(core_error)
}

impl Segment<'_> {
    fn elapsed_us(&self) -> i128 {
        i128::from(self.stop.as_microsecond() - self.start.as_microsecond())
    }
}

// Split by local calendar day, but measure elapsed time on the absolute timeline.
fn split_days<'a>(
    segments: &mut Vec<Segment<'a>>,
    project: &'a model::Project,
    agreement: &'a str,
    scope: &str,
    mut start: Timestamp,
    end: Timestamp,
) -> Result<(), Error> {
    let zone = project.billing_timezone();
    while start < end {
        let local = start.to_zoned(zone.clone());
        let date = local.date();
        let tomorrow = midnight(date.tomorrow().map_err(core_error)?, zone)?;
        let stop = end.min(tomorrow);
        segments.push(Segment {
            project,
            agreement,
            scope: scope.to_owned(),
            date,
            start,
            stop,
            tomorrow,
        });
        start = stop;
    }
    Ok(())
}

fn render(sheet: &Sheet<'_>, template: &str, output: &Path, filename: &str) -> Result<(), Error> {
    let destination = output.join(filename);
    fs::create_dir_all(output).map_err(core_error)?;
    // Keep each client's data isolated. Never interpolate tracked text into Typst code.
    let temp = tempfile::tempdir().map_err(core_error)?;
    fs::write(temp.path().join("main.typ"), template).map_err(core_error)?;
    let mut data =
        BufWriter::new(fs::File::create(temp.path().join("sheet.json")).map_err(core_error)?);
    serde_json::to_writer(&mut data, sheet).map_err(core_error)?;
    data.flush().map_err(core_error)?;
    let pdf = tempfile::NamedTempFile::new_in(output).map_err(core_error)?;
    let status = Command::new("typst")
        .current_dir(temp.path())
        .args(["compile", "--format", "pdf", "main.typ", "-"])
        .stdout(pdf.reopen().map_err(core_error)?)
        .status()
        .map_err(|e| Error::runtime(format!("cannot run typst; install the Typst CLI: {e}")))?;
    if !status.success() {
        return Err(Error::runtime(format!("Typst failed for {}", sheet.number)));
    }
    pdf.persist(&destination).map_err(core_error)?;
    app::line(format_args!(
        "{} · {} · Total time {} · Billable time {}",
        destination.display(),
        sheet.agreement,
        sheet.total,
        sheet.billable
    ))
}
