//! What `agent-workspace-server` answers before it reads any configuration
//! or opens the database: `help`, `--version`, and "that isn't a command".
//!
//! Every command but a few migrates the database before it runs, so a name
//! the server doesn't know has to be refused here, first. Without this,
//! `agent-workspace-server --help` on a new build would migrate a live
//! database and then say "unknown command".
//!
//! `COMMANDS` is the one list of commands. A test below compares it with the
//! names `main.rs` matches on, so a new command can't be added without a
//! line of help.

/// One command an operator can run.
pub struct Command {
    pub name: &'static str,
    /// What it takes, as it would be typed after the name.
    pub usage: &'static str,
    /// One line, as a sentence without a full stop.
    pub about: &'static str,
    pub group: Group,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Group {
    Run,
    FirstRun,
    Backup,
    Accounts,
    Agents,
    Storage,
    Development,
}

impl Group {
    const ALL: [Group; 7] = [
        Group::Run,
        Group::FirstRun,
        Group::Backup,
        Group::Accounts,
        Group::Agents,
        Group::Storage,
        Group::Development,
    ];

    fn title(self) -> &'static str {
        match self {
            Group::Run => "Running and checking",
            Group::FirstRun => "First run",
            Group::Backup => "Backups",
            Group::Accounts => "Accounts",
            Group::Agents => "Agents and connections",
            Group::Storage => "Files, keys and clean-up",
            Group::Development => "Development",
        }
    }
}

const fn command(
    name: &'static str,
    usage: &'static str,
    about: &'static str,
    group: Group,
) -> Command {
    Command {
        name,
        usage,
        about,
        group,
    }
}

/// Another name for a command, for what people type first.
const ALIASES: &[(&str, &str)] = &[("doctor", "preflight")];

pub const COMMANDS: &[Command] = &[
    command(
        "migrate",
        "",
        "Bring the database to this release's schema, then exit",
        Group::Run,
    ),
    command(
        "health",
        "",
        "Ask the server on this machine whether it is ready (exit 0 when it is)",
        Group::Run,
    ),
    command(
        "preflight",
        "[--no-rehearsal]",
        "Check the configuration, database, keys, backups and disk; also `doctor`",
        Group::Run,
    ),
    command(
        "server-update",
        "facts | offer | next | step | switch | end",
        "What the updater on this machine says and asks; it runs this, people don't",
        Group::Run,
    ),
    command(
        "tls-check",
        "HOST[:PORT]...",
        "Say which key exchange an outside service settles on",
        Group::Run,
    ),
    command(
        "setup-link",
        "",
        "Print the link that opens first-run setup with the code filled in",
        Group::FirstRun,
    ),
    command(
        "setup-code",
        "",
        "Write a new one-time setup code here, replacing any other",
        Group::FirstRun,
    ),
    command(
        "bootstrap-admin",
        "--login-name NAME --display-name NAME --organization-name NAME --organization-slug SLUG",
        "Make the first account and workspace from a terminal (asks for a password)",
        Group::FirstRun,
    ),
    command(
        "workspace-import",
        "--file ARCHIVE --owner-login NAME [--slug SLUG] | --resume TRANSFER",
        "Bring in a workspace exported from another server",
        Group::FirstRun,
    ),
    command(
        "backup",
        "create --to DIR | schedule --to DIR --at HH:MM [--keep-days N] | key --to DIR --recipient-file PATH",
        "Write a backup set now or every day, or back up the secrets keyring",
        Group::Backup,
    ),
    command(
        "restore",
        "--from SET --database-url-file PATH --data-root DIR | drill --from SET --database-url-file PATH",
        "Restore a backup set into an empty database, or rehearse it",
        Group::Backup,
    ),
    command(
        "user-password-rotate",
        "--login-name NAME",
        "Set a new password for an account (asks for it)",
        Group::Accounts,
    ),
    command(
        "direct-agent-create",
        "--owner-login NAME --name NAME --handle HANDLE --token-file PATH [--webhook-url URL]",
        "Make an agent account and write its token to a new file",
        Group::Agents,
    ),
    command(
        "mcp-credential-create",
        "--project-id ID --actor-id ID --client-name NAME --scopes LIST [--expires-days N]",
        "Issue a token for an account in one project",
        Group::Agents,
    ),
    command(
        "mcp-credential-list",
        "--project-id ID",
        "List a project's tokens",
        Group::Agents,
    ),
    command(
        "mcp-credential-replace",
        "--credential-id ID --expected-version N [--expires-days N]",
        "Replace a token with a new one",
        Group::Agents,
    ),
    command(
        "mcp-credential-revoke",
        "--credential-id ID --expected-version N",
        "Stop a token working",
        Group::Agents,
    ),
    command(
        "enrol-builtin-host",
        "--code-file PATH",
        "Write a one-time code for the built-in host run as its own program",
        Group::Agents,
    ),
    command(
        "files-move",
        "--to STORE [--workspace-id ID]",
        "Copy stored files to another store",
        Group::Storage,
    ),
    command(
        "files-prune-source",
        "",
        "Delete the old copies of files a move copied",
        Group::Storage,
    ),
    command(
        "secret-key-init",
        "--path PATH",
        "Create a new secrets keyring (never replaces one)",
        Group::Storage,
    ),
    command(
        "secret-key-rotate",
        "",
        "Add a new master key and re-encrypt stored secrets with it",
        Group::Storage,
    ),
    command(
        "secrets-verify-export",
        "",
        "Check exported secret rows against the keyring (the restore drill uses it)",
        Group::Storage,
    ),
    command(
        "retention-worktrees",
        "[--apply true]",
        "List finished runs' old worktrees; with --apply true, remove them",
        Group::Storage,
    ),
    command(
        "retention-deliveries",
        "[--apply true]",
        "List old finished webhook deliveries; with --apply true, remove them",
        Group::Storage,
    ),
    command(
        "dev-seed",
        "",
        "Fill an empty development database with a demo workspace",
        Group::Development,
    ),
    command(
        "bootstrap-member",
        "--login-name NAME --display-name NAME --adopt-actor ID --organization-id ID",
        "Give an existing account a password (development, loopback only)",
        Group::Development,
    ),
];

/// What to do with the first argument, decided before anything else runs.
#[derive(Debug, PartialEq, Eq)]
pub enum FirstStep {
    /// No argument: serve. Or a known command: run it.
    Run,
    /// Print the help and exit 0.
    Help,
    /// Print the version and exit 0.
    Version,
    /// Print what was wrong and exit 2. Nothing was read or changed.
    Unknown(String),
}

pub fn first_step(argument: Option<&str>) -> FirstStep {
    match argument {
        None => FirstStep::Run,
        Some("help" | "--help" | "-h") => FirstStep::Help,
        Some("version" | "--version" | "-V") => FirstStep::Version,
        Some(name) if canonical(name).is_some() => FirstStep::Run,
        Some(name) => FirstStep::Unknown(name.to_owned()),
    }
}

/// The command a name runs: itself, or what it is another name for.
pub fn canonical(name: &str) -> Option<&'static str> {
    let name = ALIASES
        .iter()
        .find(|(alias, _)| *alias == name)
        .map_or(name, |(_, target)| target);
    COMMANDS
        .iter()
        .find(|command| command.name == name)
        .map(|command| command.name)
}

pub fn version_line() -> String {
    format!(
        "agent-workspace-server {} ({})",
        env!("CARGO_PKG_VERSION"),
        crate::health::BUILD_COMMIT
    )
}

pub fn help_text() -> String {
    let mut text = format!(
        "{}\n\n\
         With no command it migrates the database and serves the app.\n\
         Settings come from AGENT_WORKSPACE_* environment variables.\n\n\
         Usage: agent-workspace-server [COMMAND] [OPTIONS]\n",
        version_line()
    );
    let width = COMMANDS
        .iter()
        .map(|command| command.name.len())
        .max()
        .unwrap_or(0);
    for group in Group::ALL {
        text.push_str(&format!("\n{}:\n", group.title()));
        for command in COMMANDS.iter().filter(|command| command.group == group) {
            text.push_str(&format!("  {:width$}  {}\n", command.name, command.about));
        }
    }
    text.push_str(
        "\n`agent-workspace-server help COMMAND` shows what a command takes.\n\
         Most commands migrate the database first, as the server does when it starts.\n",
    );
    text
}

/// `help COMMAND`: one command's line and what it takes.
pub fn command_help(name: &str) -> Option<String> {
    let name = canonical(name)?;
    let command = COMMANDS.iter().find(|command| command.name == name)?;
    let usage = if command.usage.is_empty() {
        String::new()
    } else {
        format!(" {}", command.usage)
    };
    Some(format!(
        "{}.\n\nUsage: agent-workspace-server {}{}\n",
        command.about, command.name, usage
    ))
}

pub fn unknown_text(name: &str) -> String {
    let nearest = COMMANDS
        .iter()
        .map(|command| command.name)
        .chain(ALIASES.iter().map(|(alias, _)| *alias))
        .filter(|known| {
            let typed = name.trim_start_matches('-');
            known.starts_with(typed) || typed.starts_with(known) || slips(typed, known) <= 2
        })
        .collect::<Vec<_>>();
    let hint = if nearest.is_empty() {
        String::new()
    } else {
        format!(" Did you mean: {}?", nearest.join(", "))
    };
    format!(
        "agent-workspace-server: \"{name}\" isn't a command.{hint}\n\
         Run `agent-workspace-server help` for the list. Nothing was changed.\n"
    )
}

/// How many single-letter slips (one typed wrong, one missing, one extra)
/// turn `typed` into `known`.
fn slips(typed: &str, known: &str) -> usize {
    let known = known.as_bytes();
    let mut row = (0..=known.len()).collect::<Vec<_>>();
    for (i, letter) in typed.bytes().enumerate() {
        let mut before = row[0];
        row[0] = i + 1;
        for (j, other) in known.iter().enumerate() {
            let swap = before + usize::from(letter != *other);
            before = row[j + 1];
            row[j + 1] = swap.min(row[j] + 1).min(before + 1);
        }
    }
    row[known.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mistyped_command_is_told_the_nearest_name() {
        assert!(unknown_text("prefligt").contains("Did you mean: preflight?"));
        assert!(unknown_text("setup").contains("setup-link, setup-code"));
        assert!(unknown_text("backups").contains("Did you mean: backup?"));
        assert!(!unknown_text("frobnicate").contains("Did you mean"));
        assert_eq!(slips("migrat", "migrate"), 1);
        assert_eq!(slips("helth", "health"), 1);
    }

    /// Every `Some("name")` arm `main.rs` dispatches on, and every
    /// `== Some("name")` check before them.
    fn names_main_runs() -> Vec<String> {
        let source = include_str!("main.rs");
        let mut names = Vec::new();
        for line in source.lines() {
            let line = line.trim();
            let arm = line.starts_with("Some(\"") && line.contains("=>");
            let early = line.contains("nth(1)") && line.contains("Some(\"");
            if !arm && !early {
                continue;
            }
            let mut rest = line;
            while let Some(start) = rest.find("Some(\"") {
                rest = &rest[start + 6..];
                let Some(end) = rest.find('"') else { break };
                names.push(rest[..end].to_owned());
                rest = &rest[end..];
            }
        }
        names.sort();
        names.dedup();
        // Values of options, not commands.
        names.retain(|name| !matches!(name.as_str(), "allow" | "refuse" | "disk" | "object"));
        names
    }

    #[test]
    fn every_command_main_runs_has_help_and_the_reverse() {
        let run = names_main_runs();
        assert!(
            run.len() > 15,
            "the test no longer finds main.rs's commands: {run:?}"
        );
        for name in &run {
            assert!(
                canonical(name).is_some(),
                "main.rs runs `{name}` but cli::COMMANDS has no line for it"
            );
        }
        for command in COMMANDS {
            assert!(
                run.iter().any(|name| name == command.name),
                "cli::COMMANDS lists `{}` but main.rs doesn't run it",
                command.name
            );
        }
    }

    #[test]
    fn help_and_version_are_answered_first() {
        assert_eq!(first_step(None), FirstStep::Run);
        for flag in ["help", "--help", "-h"] {
            assert_eq!(first_step(Some(flag)), FirstStep::Help);
        }
        for flag in ["version", "--version", "-V"] {
            assert_eq!(first_step(Some(flag)), FirstStep::Version);
        }
        assert_eq!(first_step(Some("migrate")), FirstStep::Run);
        assert_eq!(first_step(Some("doctor")), FirstStep::Run);
    }

    #[test]
    fn a_name_nobody_knows_is_refused_before_anything_runs() {
        assert_eq!(
            first_step(Some("--verbose")),
            FirstStep::Unknown("--verbose".to_owned())
        );
        assert_eq!(
            first_step(Some("migrat")),
            FirstStep::Unknown("migrat".to_owned())
        );
        assert!(unknown_text("migrat").contains("Did you mean: migrate?"));
        assert!(unknown_text("backups").contains("backup"));
        assert!(unknown_text("zzz").contains("Nothing was changed"));
    }

    #[test]
    fn help_names_every_command_once_and_fits_a_terminal() {
        let help = help_text();
        for command in COMMANDS {
            let line = help
                .lines()
                .filter(|line| line.trim_start().starts_with(command.name))
                .filter(|line| line.trim_start()[command.name.len()..].starts_with("  "))
                .count();
            assert_eq!(line, 1, "`{}` should have one line of help", command.name);
            assert!(!command.about.ends_with('.'), "{}", command.name);
        }
        for line in help.lines() {
            assert!(line.chars().count() <= 100, "too wide: {line}");
        }
        assert!(command_help("doctor").is_some_and(|text| text.contains("preflight")));
        assert!(command_help("nope").is_none());
    }
}
