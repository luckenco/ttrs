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
    let (client_id, project_id) = match target {
        TimesheetTarget::Client(name) => (Some(app::resolve_client(tracker, &name)?.id()), None),
        TimesheetTarget::Project(name) => {
            let project = app::resolve_project(tracker, &name)?;
            (Some(project.client()), Some(project.id()))
        }
        TimesheetTarget::All => (None, None),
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
        let mut segments = Vec::new();
        let mut entries = 0;
        let projects = view.projects.iter().filter(|p| p.client() == client.id());
        for project in projects.clone().filter(|p| {
            project_id.is_none_or(|id| id == p.id())
                && p.archived_on().is_none_or(|day| day >= month)
        }) {
            let zone = project.billing_timezone();
            let begin = midnight(month, zone)?;
            let end = midnight(next, zone)?;
            for agreement in view
                .agreements
                .iter()
                .filter(|a| a.project() == project.id() && a.effective_on() < next)
            {
                let work = tracker.entries(agreement.id()).map_err(core_error)?;
                let read = tracker.last_stamp().expect("entries set a read stamp");
                if read.authority != stamp.authority || read.revision != stamp.revision {
                    return Err(Error::runtime(
                        "work changed during export; rerun the command",
                    ));
                }
                for entry in work {
                    let start = entry.started_at().max(begin);
                    let stop = entry.ended_at().min(end);
                    if start < stop {
                        entries += 1;
                        split_days(
                            &mut segments,
                            project,
                            agreement.name(),
                            entry.scope(),
                            start,
                            stop,
                        )?;
                    }
                }
            }
        }
        if segments.is_empty() {
            continue;
        }
        segments.sort_by_key(|row| (row.date, row.start));
        let days = segments.chunk_by(|a, b| a.date == b.date).count();
        let elapsed: i128 = segments.iter().map(Segment::elapsed_us).sum();
        let day_minutes = days as i128 * minutes::US;
        let half_hour = 30 * minutes::US;
        let mut number = format!("{period} / {}", client.name());
        let mut filename = format!("{period}_{}", client_files[client.name()]);
        if project_id.is_some() {
            let name = segments[0].project.name();
            let project_files = file_parts(projects.map(model::Project::name));
            number.push_str(" / ");
            number.push_str(name);
            filename.push_str("__");
            filename.push_str(&project_files[name]);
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
            rows: minutes::display(&segments)?,
            days,
            entries,
            total: minutes::format(elapsed / minutes::US),
            average: minutes::format((elapsed + day_minutes / 2) / day_minutes),
            billable: minutes::format((elapsed + half_hour / 2) / half_hour * 30),
        };
        render(&sheet, &template, output, &filename)?;
        generated = true;
    }
    if !generated {
        app::line(format_args!("No completed work for {period}."))?;
    }
    Ok(())
}

// Include all siblings, even for a single export, so the batch and individual
// commands agree. Reserve "__" for the client/project boundary and "~" for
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
        if part.is_empty() || part.len() > 100 || counts[&part.to_lowercase()] > 1 {
            part.truncate(part.floor_char_boundary(100));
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
        sheet.client,
        sheet.total,
        sheet.billable
    ))
}
