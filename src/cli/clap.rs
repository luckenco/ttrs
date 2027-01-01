use std::path::PathBuf;

use clap::{ArgGroup, Args, Parser, Subcommand, error::ErrorKind};

use super::{Command, Error, Parse, TimesheetTarget, TrackingTarget};

#[derive(Parser)]
#[command(name = "tt", version, about = "Terminal time tracker")]
struct Cli {
    /// Select a backend without changing saved preferences.
    #[arg(long, global = true, value_enum)]
    backend: Option<super::backend::Selection>,
    #[command(subcommand)]
    command: Option<TopCommand>,
}

#[derive(Args)]
#[command(group(
    ArgGroup::new("target")
        .required(true)
        .args(["project", "agreement"])
))]
struct TargetArgs {
    /// Project name or id:<number>; uses its current agreement.
    #[arg(short, long, conflicts_with = "agreement")]
    project: Option<String>,
    /// Active agreement reference in id:<number> form.
    #[arg(short = 'a', long)]
    agreement: Option<String>,
}

impl TargetArgs {
    fn into_target(self) -> TrackingTarget {
        match (self.project, self.agreement) {
            (Some(project), None) => TrackingTarget::Project(project),
            (None, Some(agreement)) => TrackingTarget::Agreement(agreement),
            _ => unreachable!("clap enforces the tracking target"),
        }
    }
}

#[derive(Args)]
#[command(group(ArgGroup::new("selection").required(true).args(["client", "project", "agreement", "all"])))]
struct TimesheetArgs {
    /// Client name or id:<number>, across all projects.
    #[arg(short, long)]
    client: Option<String>,
    /// Project name or id:<number>, across all agreements.
    #[arg(short, long)]
    project: Option<String>,
    /// One agreement (id:<number>), including months with no completed work.
    #[arg(short, long)]
    agreement: Option<String>,
    /// All agreements with completed work.
    #[arg(long)]
    all: bool,
    /// YYYY-MM, or "previous" relative to the display timezone.
    #[arg(long, default_value = "previous")]
    month: String,
    /// Output directory. Regenerating a report replaces its PDF.
    #[arg(short, long, default_value = ".")]
    output: PathBuf,
}

#[derive(Args)]
struct AgreementTermsArgs {
    /// Hourly price, or a retainer's overage rate, with up to six decimal places.
    #[arg(long, visible_alias = "hourly-rate", required_unless_present = "fee")]
    rate: Option<String>,
    /// Fixed monthly base fee, with up to six decimal places.
    #[arg(long, requires = "included_hours", conflicts_with = "minimum_hours")]
    fee: Option<String>,
    /// Whole hours included in the monthly fee; not a hard cap.
    #[arg(long, requires = "fee")]
    included_hours: Option<String>,
    /// Three-letter uppercase currency code.
    #[arg(long)]
    currency: String,
    #[arg(long)]
    minimum_hours: Option<String>,
    #[arg(long)]
    maximum_hours: Option<String>,
    /// First local calendar day governed by these terms.
    #[arg(long)]
    effective_on: String,
}

#[derive(Subcommand)]
enum TopCommand {
    /// Explicit remote workspace administration.
    Workspace {
        #[command(subcommand)]
        command: WorkspaceCommand,
    },
    /// Resolve or retry an immutable journaled request.
    Request {
        #[command(subcommand)]
        command: RequestCommand,
    },
    /// Create or verify native and portable backups.
    Backup {
        #[command(subcommand)]
        command: BackupCommand,
    },
    /// Import or explicitly replace a native workspace (low-level maintenance).
    Restore {
        #[command(subcommand)]
        command: RestoreCommand,
    },
    /// Start a timer.
    Start {
        /// Project name or id:<number>.
        #[arg(short, long)]
        project: String,
        #[arg(short, long)]
        scope: String,
        #[arg(long)]
        at: Option<String>,
    },
    /// Stop a running timer.
    Stop {
        #[arg(long)]
        id: String,
        #[arg(long)]
        at: Option<String>,
    },
    /// Show running timers.
    Status,
    /// Cancel a running timer without recording completed time.
    Cancel {
        #[arg(long)]
        id: String,
        /// Confirm cancellation; no completed entry will be recorded.
        #[arg(long)]
        yes: bool,
    },
    /// Browse or delete completed entries, including historical work.
    Entry {
        #[command(subcommand)]
        command: EntryCommand,
    },
    /// Browse retainer budgets (YYYY-MM; defaults to the display month).
    Budget {
        #[arg(long)]
        month: Option<String>,
    },
    /// Export one monthly PDF per agreement using Typst.
    Timesheet(TimesheetArgs),
    /// Manage existing reservations. Add them with log.
    Plan {
        #[command(subcommand)]
        command: PlanCommand,
    },
    /// Log completed time or reserve planned time; future starts default to planned.
    Log {
        #[arg(long, value_enum)]
        kind: Option<EntryKind>,
        #[command(flatten)]
        target: TargetArgs,
        #[arg(short, long)]
        scope: String,
        #[arg(short, long)]
        from: String,
        #[arg(short = 'e', long = "to")]
        to: String,
    },
    /// Manage clients.
    Client {
        #[command(subcommand)]
        command: ClientCommand,
    },
    /// Manage service agreements.
    Agreement {
        #[command(subcommand)]
        command: AgreementCommand,
    },
    /// Manage projects.
    Project {
        #[command(subcommand)]
        command: ProjectCommand,
    },
    /// Manage configuration.
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
}

#[derive(Subcommand)]
enum BackupCommand {
    /// Native SQLite backup (--output required), or remote manifest publication (no output).
    Create {
        #[arg(long)]
        output: Option<PathBuf>,
    },
    /// Export a portable JSON snapshot; source must exist, output must not.
    Export {
        #[arg(long)]
        output: PathBuf,
    },
    /// Download a published manifest through the selected remote Worker.
    Download {
        manifest: String,
        #[arg(long)]
        output: PathBuf,
    },
    /// Verify a portable JSON file without opening a database.
    Verify { file: PathBuf },
}

#[derive(Subcommand)]
enum RestoreCommand {
    /// Stage a portable snapshot into an inactive remote target.
    Stage { file: PathBuf },
    /// Prepare and freeze a remote job up to report confirmation, without activation.
    Freeze { job: String },
    /// Download the whole immutable reviewed-loss report without replacing outputs.
    Report {
        job: String,
        #[arg(long)]
        output: PathBuf,
    },
    /// Activate only the exact reviewed remote report, with explicit confirmation.
    Activate {
        job: String,
        #[arg(long)]
        report: PathBuf,
        #[arg(long)]
        yes: bool,
    },
    /// Inspect a named remote restore job, or discover the current durable job.
    Status { job: Option<String> },
    /// Explicitly abort a remote job before its route flip (server guards concurrency).
    Abort { job: String },
    /// Import portable JSON into a nonexistent native database.
    Import { file: PathBuf },
    /// Destructively replace a closed native workspace from portable JSON.
    Replace {
        file: PathBuf,
        /// Confirm discarding work absent from the file; saves a final safety copy.
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum EntryCommand {
    /// Convert a wholly future completed log to a reservation, preserving its details.
    ConvertToPlan {
        #[arg(long)]
        id: String,
        #[arg(long)]
        yes: bool,
    },
    /// List completed entries, newest first.
    List {
        /// Agreement reference in id:<number> form; historical/archived terms are allowed.
        #[arg(long)]
        agreement: String,
    },
    /// Permanently delete a completed entry.
    Delete {
        #[arg(long)]
        id: String,
        /// Confirm irreversible deletion; estimates and recorded usage will change.
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, clap::ValueEnum)]
pub enum EntryKind {
    Completed,
    Planned,
}

#[derive(Subcommand)]
enum PlanCommand {
    List {
        #[arg(long)]
        agreement: String,
    },
    Cancel {
        #[arg(long)]
        id: String,
        #[arg(long)]
        yes: bool,
    },
    Reschedule {
        #[arg(long)]
        id: String,
        #[arg(long)]
        from: String,
        #[arg(long)]
        to: String,
        #[arg(long)]
        scope: Option<String>,
    },
    Complete {
        #[arg(long)]
        id: String,
        #[arg(long)]
        from: String,
        #[arg(long)]
        to: String,
        #[arg(long)]
        scope: Option<String>,
    },
}

#[derive(Subcommand)]
enum ClientCommand {
    /// Add a client.
    Add {
        #[arg(long)]
        name: String,
    },
    /// List clients.
    List,
}

#[derive(Subcommand)]
enum AgreementCommand {
    /// Replace a project's current agreement with immutable terms.
    Add {
        /// Project name or id:<number>.
        #[arg(long)]
        project: String,
        #[arg(long)]
        name: String,
        #[command(flatten)]
        terms: AgreementTermsArgs,
    },
    /// List service agreements.
    List {
        /// Client name or id:<number>.
        #[arg(long)]
        client: Option<String>,
        /// Include replaced agreements and agreements of archived projects.
        #[arg(long)]
        all: bool,
    },
}

#[derive(Subcommand)]
enum ProjectCommand {
    /// Add a project and its initial agreement atomically.
    Add {
        #[arg(long)]
        name: String,
        /// Client name or id:<number>.
        #[arg(long)]
        client: String,
        /// IANA timezone defining calendar-month boundaries.
        #[arg(long)]
        timezone: String,
        /// Initial agreement name.
        #[arg(long)]
        agreement: String,
        #[command(flatten)]
        terms: Box<AgreementTermsArgs>,
    },
    /// Lock a project after its final active calendar day.
    Archive {
        /// Project name or id:<number>.
        #[arg(long)]
        project: String,
        /// Final active date; defaults to today in the project timezone.
        #[arg(long)]
        on: Option<String>,
    },
    /// Restore an archived project and continuous commercial coverage.
    Unarchive {
        /// Project name or id:<number>.
        #[arg(long)]
        project: String,
    },
    /// List projects.
    List {
        /// Include archived projects.
        #[arg(long)]
        all: bool,
    },
}

#[derive(Subcommand)]
enum ConfigCommand {
    /// Select the saved backend; credentials are stored only as references.
    Backend {
        #[command(subcommand)]
        backend: BackendCommand,
    },
    /// Set a configuration value.
    Set {
        #[command(subcommand)]
        key: SetConfig,
    },
    /// Get a configuration value.
    Get {
        #[command(subcommand)]
        key: GetConfig,
    },
}

#[derive(Subcommand)]
enum WorkspaceCommand {
    Create,
}

#[derive(Subcommand)]
enum RequestCommand {
    /// List original unresolved journal keys without network or database access.
    List,
    Status {
        request: String,
    },
    Retry {
        request: String,
    },
}

#[derive(Subcommand)]
enum BackendCommand {
    Local,
    Remote {
        #[arg(long)]
        url: String,
        #[arg(long)]
        workspace: String,
        #[arg(
            long,
            required_unless_present = "credential_file",
            conflicts_with = "credential_file"
        )]
        credential_env: Option<String>,
        #[arg(
            long,
            required_unless_present = "credential_env",
            conflicts_with = "credential_env"
        )]
        credential_file: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum SetConfig {
    /// Set the IANA timezone.
    Timezone { timezone: String },
}

#[derive(Subcommand)]
enum GetConfig {
    /// Show the active timezone.
    Timezone,
}

pub fn parse_env() -> Result<Parse, Error> {
    parse(Cli::try_parse())
}

fn parse(result: Result<Cli, clap::Error>) -> Result<Parse, Error> {
    match result {
        Ok(cli) => Ok(Parse::Run(Box::new(cli.into()))),
        Err(info)
            if matches!(
                info.kind(),
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion
            ) =>
        {
            Ok(Parse::Print(info.to_string()))
        }
        Err(error) => Err(Error::usage(error.to_string())),
    }
}

impl From<Cli> for Command {
    fn from(cli: Cli) -> Self {
        let command = Self::from_command(cli.command);
        if let Some(backend) = cli.backend {
            return Self::WithBackend {
                backend,
                command: Box::new(command),
            };
        }
        command
    }
}

impl Command {
    fn from_command(command: Option<TopCommand>) -> Self {
        match command {
            Some(TopCommand::Workspace {
                command: WorkspaceCommand::Create,
            }) => Self::WorkspaceCreate,
            Some(TopCommand::Request {
                command: RequestCommand::List,
            }) => Self::RequestList,
            Some(TopCommand::Request {
                command: RequestCommand::Status { request },
            }) => Self::RequestStatus { request },
            Some(TopCommand::Request {
                command: RequestCommand::Retry { request },
            }) => Self::RequestRetry { request },
            Some(TopCommand::Config {
                command: ConfigCommand::Backend { backend },
            }) => match backend {
                BackendCommand::Local => Self::ConfigBackend {
                    backend: super::backend::Selection::Local,
                    url: None,
                    workspace: None,
                    credential_env: None,
                    credential_file: None,
                },
                BackendCommand::Remote {
                    url,
                    workspace,
                    credential_env,
                    credential_file,
                } => Self::ConfigBackend {
                    backend: super::backend::Selection::Remote,
                    url: Some(url),
                    workspace: Some(workspace),
                    credential_env,
                    credential_file,
                },
            },
            None => Self::Bare,
            Some(TopCommand::Backup { command }) => match command {
                BackupCommand::Create { output } => Self::BackupCreate { output },
                BackupCommand::Export { output } => Self::BackupExport { output },
                BackupCommand::Verify { file } => Self::BackupVerify { file },
                BackupCommand::Download { manifest, output } => {
                    Self::BackupDownload { manifest, output }
                }
            },
            Some(TopCommand::Restore { command }) => match command {
                RestoreCommand::Stage { file } => Self::RestoreStage { file },
                RestoreCommand::Freeze { job } => Self::RestoreFreeze { job },
                RestoreCommand::Report { job, output } => Self::RestoreReport { job, output },
                RestoreCommand::Activate { job, report, yes } => {
                    Self::RestoreActivate { job, report, yes }
                }
                RestoreCommand::Status { job } => Self::RestoreStatus { job },
                RestoreCommand::Abort { job } => Self::RestoreAbort { job },
                RestoreCommand::Import { file } => Self::RestoreImport { file },
                RestoreCommand::Replace { file, yes } => Self::RestoreReplace { file, yes },
            },
            Some(TopCommand::Start { project, scope, at }) => Self::Start { project, scope, at },
            Some(TopCommand::Stop { id, at }) => Self::Stop { id, at },
            Some(TopCommand::Status) => Self::Status,
            Some(TopCommand::Cancel { id, yes }) => Self::Cancel { id, yes },
            Some(TopCommand::Entry {
                command: EntryCommand::List { agreement },
            }) => Self::EntryList { agreement },
            Some(TopCommand::Entry {
                command: EntryCommand::Delete { id, yes },
            }) => Self::EntryDelete { id, yes },
            Some(TopCommand::Budget { month }) => Self::Budget { month },
            Some(TopCommand::Timesheet(args)) => Self::Timesheet {
                target: match (args.client, args.project, args.agreement) {
                    (Some(client), None, None) => TimesheetTarget::Client(client),
                    (None, Some(project), None) => TimesheetTarget::Project(project),
                    (None, None, Some(agreement)) => TimesheetTarget::Agreement(agreement),
                    (None, None, None) => TimesheetTarget::All,
                    _ => unreachable!("clap enforces one timesheet selection"),
                },
                month: args.month,
                output: args.output,
            },
            Some(TopCommand::Plan {
                command: PlanCommand::List { agreement },
            }) => Self::PlanList { agreement },
            Some(TopCommand::Plan {
                command: PlanCommand::Cancel { id, yes },
            }) => Self::PlanCancel { id, yes },
            Some(TopCommand::Plan {
                command:
                    PlanCommand::Reschedule {
                        id,
                        from,
                        to,
                        scope,
                    },
            }) => Self::PlanChange {
                id,
                from,
                to,
                scope,
                complete: false,
            },
            Some(TopCommand::Plan {
                command:
                    PlanCommand::Complete {
                        id,
                        from,
                        to,
                        scope,
                    },
            }) => Self::PlanChange {
                id,
                from,
                to,
                scope,
                complete: true,
            },
            Some(TopCommand::Entry {
                command: EntryCommand::ConvertToPlan { id, yes },
            }) => Self::EntryConvert { id, yes },
            Some(TopCommand::Log {
                kind,
                target,
                scope,
                from,
                to,
            }) => Self::Log {
                kind,
                target: target.into_target(),
                scope,
                from,
                to,
            },
            Some(TopCommand::Client {
                command: ClientCommand::Add { name },
            }) => Self::ClientAdd { name },
            Some(TopCommand::Client {
                command: ClientCommand::List,
            }) => Self::ClientList,
            Some(TopCommand::Agreement {
                command:
                    AgreementCommand::Add {
                        project,
                        name,
                        terms:
                            AgreementTermsArgs {
                                rate,
                                fee,
                                included_hours,
                                currency,
                                minimum_hours,
                                maximum_hours,
                                effective_on,
                            },
                    },
            }) => Self::AgreementAdd {
                project,
                name,
                rate,
                fee,
                included_hours,
                currency,
                minimum_hours,
                maximum_hours,
                effective_on,
            },
            Some(TopCommand::Agreement {
                command: AgreementCommand::List { client, all },
            }) => Self::AgreementList { client, all },
            Some(TopCommand::Project {
                command:
                    ProjectCommand::Add {
                        name,
                        client,
                        timezone,
                        agreement,
                        terms,
                    },
            }) => {
                let AgreementTermsArgs {
                    rate,
                    fee,
                    included_hours,
                    currency,
                    minimum_hours,
                    maximum_hours,
                    effective_on,
                } = *terms;
                Self::ProjectAdd {
                    name,
                    client,
                    agreement,
                    rate,
                    fee,
                    included_hours,
                    currency,
                    minimum_hours,
                    maximum_hours,
                    timezone,
                    effective_on,
                }
            }
            Some(TopCommand::Project {
                command: ProjectCommand::Archive { project, on },
            }) => Self::ProjectArchive { project, on },
            Some(TopCommand::Project {
                command: ProjectCommand::Unarchive { project },
            }) => Self::ProjectUnarchive { project },
            Some(TopCommand::Project {
                command: ProjectCommand::List { all },
            }) => Self::ProjectList { all },
            Some(TopCommand::Config {
                command:
                    ConfigCommand::Set {
                        key: SetConfig::Timezone { timezone },
                    },
            }) => Self::ConfigSetTimezone { timezone },
            Some(TopCommand::Config {
                command:
                    ConfigCommand::Get {
                        key: GetConfig::Timezone,
                    },
            }) => Self::ConfigGetTimezone,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_project_and_agreement_targets() {
        let project =
            Cli::try_parse_from(["tt", "start", "-p", "website", "-s", "Planning meeting"])
                .map(Command::from);
        assert!(matches!(
            project,
            Ok(Command::Start { project, .. }) if project == "website"
        ));

        let agreement = Cli::try_parse_from([
            "tt",
            "log",
            "--agreement",
            "id:1",
            "--scope",
            "Call",
            "--from",
            "0900",
            "--to",
            "1000",
        ])
        .map(Command::from);
        assert!(matches!(
            agreement,
            Ok(Command::Log {
                target: TrackingTarget::Agreement(agreement),
                ..
            }) if agreement == "id:1"
        ));
    }
}
