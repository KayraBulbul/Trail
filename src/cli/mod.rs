use std::{
    env,
    io::{self, Read},
    path::Path,
    process::ExitCode,
};

use clap::{Args, Parser, Subcommand, ValueEnum};
use rusqlite::Connection;
use serde::Serialize;

use crate::{
    core::{
        hook::{self, HookEvent, HookPayload, HookResult},
        plan::{PlanEdit, edit_plan, plan},
        project::{CoreError, init_project, list_projects, resolve_project},
        status,
        update::add_update,
    },
    database::sqlite,
    mcp, update,
};

mod hooks;
mod output;

/// Trail allows devs to organise their projects and leave themselves notes/updates so they can
/// pick up where they left off. Run `trail` with no command to open the TUI.
#[derive(Parser)]
#[command(name = "trail", disable_version_flag = true)]
pub struct Cli {
    /// Print version information.
    #[arg(short, long)]
    pub version: bool,

    /// Print JSON instead of text, for agents and scripts.
    #[arg(long, global = true)]
    pub json: bool,

    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Subcommand)]
pub enum Command {
    /// Show this folder's project, its latest update, its plan, and git info.
    Status {
        #[command(flatten)]
        target: Target,
    },
    /// Show the most recent updates, newest first.
    Log {
        #[command(flatten)]
        target: Target,
        /// How many updates to show.
        #[arg(short = 'n', long, default_value_t = 5)]
        count: usize,
    },
    /// Write a new update. Records the current git branch and commit.
    Add {
        #[command(flatten)]
        target: Target,
        /// A short title for the update.
        #[arg(long)]
        title: String,
        /// What you worked on. Pass `-` to read it from stdin.
        #[arg(long)]
        body: String,
        /// What to do next. Defaults to "None".
        #[arg(long)]
        next: Option<String>,
        /// Plan items this update finished, by id: `--done 3,5`.
        #[arg(long, value_delimiter = ',')]
        done: Vec<i64>,
    },
    /// Show the plan: the work still to do. Subcommands change it.
    Plan {
        /// Use the project with this name instead of the one for the current folder.
        #[arg(short, long, global = true)]
        project: Option<String>,
        /// Include done and dropped items.
        #[arg(long)]
        all: bool,
        #[command(subcommand)]
        action: Option<PlanAction>,
    },
    /// List all projects.
    Projects,
    /// Register the current folder as a project.
    Init {
        /// The project name. Defaults to the folder name.
        #[arg(long)]
        name: Option<String>,
    },
    /// Print instructions to paste into an AGENTS.md or CLAUDE.md.
    Agents,
    /// Handle a Claude Code or Codex lifecycle hook (reads hook JSON from stdin).
    Hook {
        /// Event name override when not present in the stdin JSON.
        #[arg(value_enum, ignore_case = true)]
        event: Option<HookEventArg>,
    },
    /// Install, remove, or print Claude Code and Codex hooks.
    Hooks {
        #[command(subcommand)]
        action: HooksAction,
    },
    /// Run an MCP server on stdin/stdout, for AI agents that support MCP.
    Mcp,
    /// Install the latest version.
    Update,
}

#[derive(Subcommand)]
pub enum HooksAction {
    /// Install Trail hooks into Claude Code and/or Codex user config.
    Install {
        /// Which agent to configure. Defaults to both.
        #[arg(value_enum, default_value_t = HooksTargetArg::All)]
        target: HooksTargetArg,
    },
    /// Remove Trail hooks from Claude Code and/or Codex user config.
    Uninstall {
        /// Which agent to remove hooks from. Defaults to both.
        #[arg(value_enum, default_value_t = HooksTargetArg::All)]
        target: HooksTargetArg,
    },
    /// Print the hook JSON configuration without editing any files.
    Print {
        /// Which agent to print config instructions for. Defaults to both.
        #[arg(value_enum, default_value_t = HooksTargetArg::All)]
        target: HooksTargetArg,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum HooksTargetArg {
    All,
    Claude,
    Codex,
}

impl HooksTargetArg {
    fn targets(self) -> &'static [hooks::HookTarget] {
        match self {
            Self::All => &[hooks::HookTarget::Claude, hooks::HookTarget::Codex],
            Self::Claude => &[hooks::HookTarget::Claude],
            Self::Codex => &[hooks::HookTarget::Codex],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum HookEventArg {
    #[value(alias = "SessionStart")]
    SessionStart,
    #[value(alias = "Stop")]
    Stop,
}

impl From<HookEventArg> for HookEvent {
    fn from(arg: HookEventArg) -> Self {
        match arg {
            HookEventArg::SessionStart => HookEvent::SessionStart,
            HookEventArg::Stop => HookEvent::Stop,
        }
    }
}

#[derive(Subcommand)]
pub enum PlanAction {
    /// Add items to the end of the plan, one per argument.
    Add {
        #[arg(required = true)]
        items: Vec<String>,
    },
    /// Mark items done, by id.
    Done {
        #[arg(required = true, value_delimiter = ',')]
        ids: Vec<i64>,
    },
    /// Drop items that won't be done, by id. Say why in your next update.
    Drop {
        #[arg(required = true, value_delimiter = ',')]
        ids: Vec<i64>,
    },
}

/// Which project a command applies to.
#[derive(Args)]
pub struct Target {
    /// Use the project with this name instead of the one for the current folder.
    #[arg(short, long)]
    pub project: Option<String>,
}

pub fn print_version() {
    println!("Trail Version: {}", env!("CARGO_PKG_VERSION"));
    if let Ok(Some(latest)) = update::updater::cached_update() {
        println!("{}", update::updater::update_available_line(&latest));
    }
}

/// What `trail agents` prints: instructions for an AGENTS.md or CLAUDE.md.
pub const AGENTS_SNIPPET: &str = include_str!("agents.md");

pub fn run(command: Command, json: bool) -> Result<ExitCode, Box<dyn std::error::Error>> {
    match command {
        Command::Update => {
            if let Some(pm) = update::updater::current_package_manager() {
                println!("{}", pm.self_update_message());
                return Ok(ExitCode::SUCCESS);
            }
            match update::updater::check_update()
                .map_err(|error| format!("Couldn't check for updates: {error}"))?
            {
                Some(release) => update::updater::install_update(release)?,
                None => println!("Trail is up to date (v{}).", env!("CARGO_PKG_VERSION")),
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Agents => {
            print!("{AGENTS_SNIPPET}");
            Ok(ExitCode::SUCCESS)
        }
        Command::Hook { event } => {
            let Ok(conn) = sqlite::create_database() else {
                return Ok(ExitCode::SUCCESS);
            };
            let Ok(cwd) = env::current_dir() else {
                return Ok(ExitCode::SUCCESS);
            };
            if let Some(text) = execute_hook(
                &conn,
                &cwd,
                hook::default_state_dir().as_deref(),
                event.map(Into::into),
                &mut io::stdin().lock(),
            ) {
                println!("{text}");
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Hooks { action } => {
            let (output, had_error) = run_hooks_action(action, json);
            if !output.is_empty() {
                println!("{output}");
            }
            if had_error {
                Ok(ExitCode::FAILURE)
            } else {
                Ok(ExitCode::SUCCESS)
            }
        }
        Command::Mcp => {
            let conn = sqlite::create_database()?;
            let cwd = env::current_dir()?;
            mcp::serve(&conn, &cwd, io::stdin().lock(), io::stdout().lock())?;
            Ok(ExitCode::SUCCESS)
        }
        command => {
            let conn = sqlite::create_database()?;
            let cwd = env::current_dir()?;
            match execute(&conn, &cwd, command, json, &mut io::stdin().lock()) {
                Ok(output) => {
                    println!("{output}");
                    if !json && let Ok(Some(latest)) = update::updater::cached_update() {
                        eprintln!("{}", update::updater::update_available_line(&latest));
                    }
                    Ok(ExitCode::SUCCESS)
                }
                Err(error) => {
                    eprintln!("error: {}", error_message(&error));
                    Ok(ExitCode::FAILURE)
                }
            }
        }
    }
}

/// Runs a command that works on the database and returns what to print.
/// Separate from `run` so tests can pass their own database, folder, and stdin.
fn execute(
    conn: &Connection,
    cwd: &Path,
    command: Command,
    json: bool,
    stdin: &mut impl Read,
) -> Result<String, CoreError> {
    Ok(match command {
        Command::Status { target } => {
            let project = resolve_project(conn, cwd, target.project.as_deref())?;
            let status = status::status(conn, &project)?;
            if json {
                to_json(&status)
            } else {
                output::status(&status)
            }
        }
        Command::Log { target, count } => {
            let project = resolve_project(conn, cwd, target.project.as_deref())?;
            let updates = status::log(conn, &project, count)?;
            if json {
                to_json(&updates)
            } else {
                output::log(&updates)
            }
        }
        Command::Add {
            target,
            title,
            body,
            next,
            done,
        } => {
            // Find the project first, so a wrong folder fails before waiting on stdin.
            let project = resolve_project(conn, cwd, target.project.as_deref())?;
            let body = if body == "-" {
                let mut text = String::new();
                stdin.read_to_string(&mut text)?;
                text.trim_end().to_string()
            } else {
                body
            };
            let update = add_update(conn, &project, &title, &body, next.as_deref(), &done)?;
            if json {
                to_json(&update)
            } else {
                output::added(&project.name, &update, &done)
            }
        }
        Command::Plan {
            project,
            all,
            action,
        } => {
            let project = resolve_project(conn, cwd, project.as_deref())?;
            let edit = match &action {
                None => {
                    let items = plan(conn, &project, all)?;
                    return Ok(if json {
                        to_json(&items)
                    } else {
                        output::plan(&items)
                    });
                }
                Some(PlanAction::Add { items }) => PlanEdit {
                    add: items,
                    ..PlanEdit::default()
                },
                Some(PlanAction::Done { ids }) => PlanEdit {
                    done: ids,
                    ..PlanEdit::default()
                },
                Some(PlanAction::Drop { ids }) => PlanEdit {
                    drop: ids,
                    ..PlanEdit::default()
                },
            };
            let changed = edit_plan(conn, &project, &edit)?;
            if json {
                to_json(&changed)
            } else {
                output::plan_changed(&changed)
            }
        }
        Command::Projects => {
            let projects = list_projects(conn)?;
            if json {
                to_json(&projects)
            } else {
                output::projects(&projects)
            }
        }
        Command::Init { name } => {
            let init = init_project(conn, cwd, name.as_deref())?;
            if json {
                to_json(&init)
            } else {
                output::init(&init)
            }
        }
        Command::Update
        | Command::Agents
        | Command::Hook { .. }
        | Command::Hooks { .. }
        | Command::Mcp => {
            unreachable!("handled in run, not a one-shot command")
        }
    })
}

#[derive(Serialize)]
struct HookActionReport {
    target: &'static str,
    path: Option<String>,
    status: &'static str,
    error: Option<String>,
}

/// Runs `trail hooks <action>` across every requested target without aborting early on
/// a single target's failure. Returns `(stdout_text, had_error)`.
fn run_hooks_action(action: HooksAction, json: bool) -> (String, bool) {
    match action {
        HooksAction::Print { target } => {
            let snippet = hooks::snippet_json();
            if json {
                return (snippet, false);
            }
            let destinations: Vec<String> = target
                .targets()
                .iter()
                .map(|t| {
                    let path = t
                        .config_path()
                        .map(|p| output::tilde(&p.to_string_lossy()))
                        .unwrap_or_default();
                    format!("{} ({path})", t.label())
                })
                .collect();
            let mut out = format!("Add to {}:\n\n{snippet}", destinations.join(" and "));
            if target.targets().contains(&hooks::HookTarget::Codex) {
                out.push_str("\n\nIn Codex, run `/hooks` once to review and trust the new hooks.");
            }
            (out, false)
        }
        HooksAction::Install { target } => {
            let mut lines = Vec::new();
            let mut reports = Vec::new();
            let mut codex_installed = false;
            let mut had_error = false;
            for t in target.targets() {
                match t.config_path() {
                    Err(err) => {
                        had_error = true;
                        lines.push(format!("{}: error: {err}", t.label()));
                        reports.push(HookActionReport {
                            target: t.id(),
                            path: None,
                            status: "error",
                            error: Some(err),
                        });
                    }
                    Ok(path) => {
                        let raw_path = path.to_string_lossy().into_owned();
                        let display = output::tilde(&raw_path);
                        match hooks::install_file(&path) {
                            Ok(hooks::InstallOutcome::Installed) => {
                                lines.push(format!("{}: installed hooks in {display}", t.label()));
                                if *t == hooks::HookTarget::Codex {
                                    codex_installed = true;
                                }
                                reports.push(HookActionReport {
                                    target: t.id(),
                                    path: Some(raw_path),
                                    status: "installed",
                                    error: None,
                                });
                            }
                            Ok(hooks::InstallOutcome::AlreadyInstalled) => {
                                lines.push(format!(
                                    "{}: hooks already installed in {display}",
                                    t.label()
                                ));
                                reports.push(HookActionReport {
                                    target: t.id(),
                                    path: Some(raw_path),
                                    status: "already_installed",
                                    error: None,
                                });
                            }
                            Err(err) => {
                                had_error = true;
                                lines.push(format!("{}: error: {err}", t.label()));
                                reports.push(HookActionReport {
                                    target: t.id(),
                                    path: Some(raw_path),
                                    status: "error",
                                    error: Some(err),
                                });
                            }
                        }
                    }
                }
            }
            if json {
                return (to_json(&reports), had_error);
            }
            if codex_installed {
                lines.push("In Codex, run `/hooks` once to review and trust the new hooks.".into());
            }
            (lines.join("\n"), had_error)
        }
        HooksAction::Uninstall { target } => {
            let mut lines = Vec::new();
            let mut reports = Vec::new();
            let mut had_error = false;
            for t in target.targets() {
                match t.config_path() {
                    Err(err) => {
                        had_error = true;
                        lines.push(format!("{}: error: {err}", t.label()));
                        reports.push(HookActionReport {
                            target: t.id(),
                            path: None,
                            status: "error",
                            error: Some(err),
                        });
                    }
                    Ok(path) => {
                        let raw_path = path.to_string_lossy().into_owned();
                        let display = output::tilde(&raw_path);
                        match hooks::uninstall_file(&path) {
                            Ok(hooks::UninstallOutcome::Removed) => {
                                lines.push(format!("{}: removed hooks from {display}", t.label()));
                                reports.push(HookActionReport {
                                    target: t.id(),
                                    path: Some(raw_path),
                                    status: "removed",
                                    error: None,
                                });
                            }
                            Ok(hooks::UninstallOutcome::NotInstalled) => {
                                lines.push(format!(
                                    "{}: no Trail hooks found in {display}",
                                    t.label()
                                ));
                                reports.push(HookActionReport {
                                    target: t.id(),
                                    path: Some(raw_path),
                                    status: "not_installed",
                                    error: None,
                                });
                            }
                            Err(err) => {
                                had_error = true;
                                lines.push(format!("{}: error: {err}", t.label()));
                                reports.push(HookActionReport {
                                    target: t.id(),
                                    path: Some(raw_path),
                                    status: "error",
                                    error: Some(err),
                                });
                            }
                        }
                    }
                }
            }
            if json {
                return (to_json(&reports), had_error);
            }
            (lines.join("\n"), had_error)
        }
    }
}

#[derive(Serialize)]
struct HookBlockOutput {
    decision: &'static str,
    reason: String,
}

fn execute_hook(
    conn: &Connection,
    cwd: &Path,
    state_dir: Option<&Path>,
    event: Option<HookEvent>,
    stdin: &mut impl Read,
) -> Option<String> {
    let mut raw = Vec::new();
    if stdin.read_to_end(&mut raw).is_err() {
        return None;
    }
    let payload: HookPayload = if raw.iter().all(u8::is_ascii_whitespace) {
        HookPayload::default()
    } else {
        serde_json::from_slice(&raw).ok()?
    };

    match hook::handle_hook(conn, cwd, state_dir, event, &payload) {
        HookResult::Silent => None,
        HookResult::SessionContext(status) => Some(output::hook_session_context(&status)),
        HookResult::Block {
            project_name,
            open_plan_ids,
        } => {
            let body = HookBlockOutput {
                decision: "block",
                reason: output::hook_block_reason(&project_name, &open_plan_ids),
            };
            Some(serde_json::to_string(&body).expect("hook block output always serializes"))
        }
    }
}

fn to_json(value: &impl Serialize) -> String {
    serde_json::to_string_pretty(value).expect("output types always serialize")
}

/// The error text, plus what to do about it where that's obvious.
fn error_message(error: &CoreError) -> String {
    match error {
        CoreError::NoProjects => {
            format!("{error}. Run `trail init` to create one, or pass --project <name>.")
        }
        CoreError::NameNotFound => format!("{error}. Run `trail projects` to list them."),
        _ => error.to_string(),
    }
}

#[cfg(test)]
mod tests;
