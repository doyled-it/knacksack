use clap::{ArgAction, ArgGroup, Parser, Subcommand, ValueEnum, builder::Styles, error::ErrorKind};
use std::fmt::Write as _;

use crate::{
    manifest::DependencySpec,
    output::{colour::ColorChoice, sanitize, theme::Theme, width::wrap},
    sync::edit::{Add, Operation},
};

fn parse_agent(name: &str) -> Result<crate::agents::Agent, &'static str> {
    use crate::agents::Agent;
    match name {
        "claude" => Ok(Agent::Claude),
        "codex" => Ok(Agent::Codex),
        _ => Err("expected claude or codex"),
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Globals {
    pub quiet: bool,
    pub verbose: u8,
    pub json: bool,
    pub locked: bool,
    pub no_sandbox: bool,
    pub global: bool,
    pub color: ColorChoice,
}

#[derive(Parser)]
#[command(
    version,
    propagate_version = true,
    after_help = "Examples:\n  ks add superpowers\n  ks sync --locked\n\nDocs:\n  https://github.com/doyled-it/knacksack"
)]
pub(crate) struct Cli {
    /// Use the global installation.
    #[arg(short, long, global = true)]
    pub(crate) global: bool,

    /// Hide status messages.
    #[arg(short, long, global = true)]
    pub(crate) quiet: bool,

    /// Show more detail. Repeat to increase verbosity.
    #[arg(short, long, global = true, action = ArgAction::Count)]
    pub(crate) verbose: u8,

    /// Emit machine-readable output.
    #[arg(long, global = true)]
    pub(crate) json: bool,

    /// Require the lockfile to stay unchanged.
    #[arg(long, global = true)]
    pub(crate) locked: bool,

    /// Generate plugin copies without sandbox wrappers during sync and install.
    #[arg(long, global = true)]
    pub(crate) no_sandbox: bool,

    /// Control when to use color.
    #[arg(long, global = true, value_enum, default_value = "auto")]
    pub(crate) color: ColorChoice,

    #[command(subcommand)]
    pub(crate) command: Command,
}

impl Cli {
    pub(crate) fn globals(&self) -> Globals {
        Globals {
            quiet: self.quiet,
            verbose: self.verbose,
            json: self.json,
            locked: self.locked,
            no_sandbox: self.no_sandbox,
            global: self.global,
            color: self.color,
        }
    }

    pub(crate) fn validate(self, command: &mut clap::Command) -> Result<Self, clap::Error> {
        // Check the conflict after clap propagates flags across command levels.
        if self.quiet && self.verbose > 0 {
            return Err(command.error(
                ErrorKind::ArgumentConflict,
                "the argument '--quiet' cannot be used with '--verbose'",
            ));
        }
        if self.no_sandbox
            && !matches!(
                self.command,
                Command::Add(_)
                    | Command::Adopt(_)
                    | Command::Remove { .. }
                    | Command::Sync { .. }
                    | Command::Update { .. }
                    | Command::Doctor { fix: true, .. }
            )
        {
            return Err(command.error(
                ErrorKind::ArgumentConflict,
                "--no-sandbox is only available on add, adopt, remove, sync, update and doctor --fix",
            ));
        }
        if let Command::Add(args) = &self.command
            && args.pkg.len() != 1
            && (args.git.is_some()
                || args.subdir.is_some()
                || args.registry.is_some()
                || args.path.is_some()
                || args.rev.is_some()
                || args.branch.is_some()
                || args.tag.is_some())
        {
            let mut example = Operation::Add(Add {
                specs: &args.pkg[..1],
                overrides: &args.overrides(),
            })
            .invocation(false);
            if self.global {
                example.insert_str("ks".len(), " -g");
            }
            let example = sanitize::text(&example);
            let help = Theme::coloured(0).paint(Theme::help_label(), "help");
            return Err(command.error(
                ErrorKind::ArgumentConflict,
                format!(
                    "source and pin options require exactly one package\n  {help}: run one command per package, for example `{example}`"
                ),
            ));
        }
        Ok(self)
    }
}

/// Render the top-level command groups with a shared description column.
pub(crate) fn grouped_help(command: clap::Command, styles: Styles, width: usize) -> clap::Command {
    let mut commands = command.clone();
    commands.build();
    let mut children: Vec<_> = commands
        .get_subcommands()
        .filter(|child| !child.is_hide_set())
        .collect();
    children.sort_by_key(|child| (child.get_display_order(), child.get_name()));
    let longest = children
        .iter()
        .map(|child| child.get_name().len())
        .max()
        .unwrap_or(0);
    let column = longest + 4;
    let stacked = width < column * 2;
    let indent = " ".repeat(if stacked { 4 } else { column });
    let header = styles.get_header();
    let literal = styles.get_literal();
    let mut groups = String::new();
    for heading in ["Install", "Author", "Housekeeping"] {
        writeln!(groups, "{header}{heading}:{header:#}").unwrap();
        for child in children
            .iter()
            .filter(|child| help_section(child.get_name()) == heading)
        {
            let name = child.get_name();
            write!(groups, "  {literal}{name}{literal:#}").unwrap();
            let about = child
                .get_about()
                .map(ToString::to_string)
                .unwrap_or_default();
            let lines = wrap(&about, width, &indent, &indent);
            if stacked {
                writeln!(groups).unwrap();
                writeln!(groups, "{}", lines.join("\n")).unwrap();
            } else if let Some((first, rest)) = lines.split_first() {
                writeln!(groups, "{}", &first[2 + name.len()..]).unwrap();
                for line in rest {
                    writeln!(groups, "{line}").unwrap();
                }
            }
        }
        writeln!(groups).unwrap();
    }
    command.help_template(format!(
        "{{usage-heading}} {{usage}}\n\n{groups}\
         {header}Options:{header:#}\n{{options}}{{after-help}}"
    ))
}

fn help_section(name: &str) -> &'static str {
    match name {
        "new" | "check" | "version" | "release" | "publish" | "yank" | "unyank" | "marketplace" => {
            "Author"
        }
        "self" | "cache" | "completions" | "help" => "Housekeeping",
        _ => "Install",
    }
}

#[derive(clap::Args)]
#[command(group(ArgGroup::new("source").args(["git", "marketplace", "registry", "path"])),
          group(ArgGroup::new("pin").args(["rev", "branch", "tag"])))]
pub(crate) struct AddArgs {
    /// Package names with optional semver requirements.
    ///
    /// Several packages can share one marketplace.
    #[arg(required = true, value_name = "SPEC", value_parser = crate::sync::edit::parse_spec)]
    pub pkg: Vec<(String, Option<semver::VersionReq>)>,
    /// Read from this Git repository.
    #[arg(long, value_name = "URL")]
    pub git: Option<String>,
    /// Read the package from this repository subdirectory.
    #[arg(long)]
    pub subdir: Option<String>,
    /// Read all packages from one marketplace, or declare it with ALIAS=URL.
    #[arg(long, value_name = "ALIAS[=URL]")]
    pub marketplace: Option<String>,
    /// Read the full registry package name.
    #[arg(long, value_name = "OWNER/NAME")]
    pub registry: Option<String>,
    /// Read from this local directory.
    #[arg(long)]
    pub path: Option<String>,
    /// Pin this commit.
    #[arg(long)]
    pub rev: Option<String>,
    /// Track this branch.
    #[arg(long)]
    pub branch: Option<String>,
    /// Pin this tag.
    #[arg(long)]
    pub tag: Option<String>,
    /// Exclude a part from every package. Use hook:<event> (snake_case), mcp:<name>,
    /// lsp:<name>, monitor:<name>, module:<path>, or setting:<name>.
    /// For containers, use skills/<name>, commands/<name>, agents/<name>,
    /// hooks, commands, or agents.
    /// Repeat to exclude more parts.
    #[arg(long, value_name = "PART")]
    pub without: Vec<String>,
    /// Record the target agents for every package.
    #[arg(long, value_delimiter = ',', value_parser = parse_agent)]
    pub agent: Vec<crate::agents::Agent>,
    /// Confirm the listed executable parts without a prompt.
    #[arg(long)]
    pub trust: bool,
    /// Skip the online registry safety check for locked packages.
    #[arg(long)]
    pub skip_registry_check: bool,
}

impl AddArgs {
    pub(crate) fn overrides(&self) -> DependencySpec {
        DependencySpec {
            git: self.git.clone(),
            subdir: self.subdir.clone(),
            marketplace: self.marketplace.clone(),
            registry: self.registry.clone(),
            path: self.path.clone(),
            rev: self.rev.clone(),
            branch: self.branch.clone(),
            tag: self.tag.clone(),
            without: self.without.clone(),
            agents: self.agent.clone(),
            ..Default::default()
        }
    }
}

#[derive(clap::Args)]
pub(crate) struct AdoptArgs {
    /// Show planned manifest edits and blocked plugins.
    #[arg(long)]
    pub dry_run: bool,
    /// Confirm the adoption and any displayed version changes.
    #[arg(long)]
    pub yes: bool,
    /// Confirm the executable parts listed by sync.
    #[arg(long)]
    pub trust: bool,
    /// Consider native installs only on this agent.
    #[arg(long, value_parser = parse_agent)]
    pub agent: Option<crate::agents::Agent>,
    /// Allow removal from the project's shared Claude Code settings.
    #[arg(long)]
    pub remove_project_scope: bool,
    /// Native plugin names or name@marketplace keys.
    #[arg(value_name = "PLUGIN")]
    pub plugins: Vec<String>,
}

#[derive(Subcommand)]
pub(crate) enum Command {
    /// Create a package manifest
    Init,
    /// Add a package to the manifest, then lock and sync
    Add(AddArgs),
    /// Remove a package from the manifest, then lock and sync
    Remove {
        #[arg(required = true)]
        pkg: Vec<String>,
        /// Limit this run to the selected agents.
        #[arg(long, value_delimiter = ',', value_parser = parse_agent)]
        agent: Vec<crate::agents::Agent>,
        /// Confirm the listed executable parts without a prompt.
        #[arg(long)]
        trust: bool,
        /// Skip the online registry safety check for locked packages.
        #[arg(long)]
        skip_registry_check: bool,
    },
    /// Make the installed set match the lock
    Sync {
        /// Limit this run to the selected agents.
        #[arg(long, value_delimiter = ',', value_parser = parse_agent, value_name = "AGENT")]
        agent: Vec<crate::agents::Agent>,
        /// Show the planned steps without applying them.
        #[arg(long)]
        dry_run: bool,
        /// Confirm the executable parts listed by this sync without a prompt.
        #[arg(long)]
        trust: bool,
        /// Skip the online registry safety check for locked packages.
        #[arg(long)]
        skip_registry_check: bool,
    },
    /// Resolve dependencies and write the lockfile
    Lock {
        /// Refetch missing remote package trees from the existing lock.
        #[arg(long)]
        restore_cache: bool,
        /// Skip the online registry safety check for locked packages.
        #[arg(long)]
        skip_registry_check: bool,
    },
    /// Update one package or all packages in the lockfile
    Update {
        pkg: Option<String>,
        /// Show the prospective changes without applying them.
        #[arg(long)]
        dry_run: bool,
        /// Confirm the listed executable parts without a prompt.
        #[arg(long)]
        trust: bool,
        /// Skip the online registry safety check for locked packages.
        #[arg(long)]
        skip_registry_check: bool,
        /// Limit this run to the selected agents.
        #[arg(long, value_delimiter = ',', value_parser = parse_agent)]
        agent: Vec<crate::agents::Agent>,
    },
    /// Show packages with newer versions available
    Outdated,
    /// Show the dependency tree
    Tree,
    /// Explain why a package is in the dependency tree
    Why { pkg: String },
    /// List installed packages
    List,
    /// Search the registry by package name
    Search { query: String },
    /// Show verified package details
    Info {
        pkg: String,
        /// Show a package from the current lock
        #[arg(long)]
        local: bool,
    },
    /// Check managed installations, native plugins and stale state
    Doctor {
        /// Repair managed installations and offer to remove stale project state
        #[arg(long)]
        fix: bool,
        /// Skip registry checks and use cached trees for repairs
        #[arg(long)]
        offline: bool,
        /// Confirm stale project state removal
        #[arg(long, requires = "fix")]
        yes: bool,
    },
    /// Bring existing installations under knacksack management
    Adopt(AdoptArgs),
    /// Scaffold a skill, plugin or marketplace
    #[command(group(ArgGroup::new("kind").required(true).args(["skill", "plugin", "marketplace"])))]
    New {
        #[arg(long)]
        skill: bool,
        #[arg(long)]
        plugin: bool,
        #[arg(long)]
        marketplace: bool,
        /// Create a standalone skill package, even inside a plugin or marketplace
        #[arg(long, requires = "skill", conflicts_with_all = ["plugin", "marketplace"])]
        standalone: bool,
        name: Option<String>,
    },
    /// Validate the package or marketplace in the current directory
    Check {
        /// Verify marketplace Git sources and pins against advertised refs
        #[arg(long)]
        remote: bool,
        /// Report new or changed lock approvals since this Git ref
        #[arg(long, value_name = "git-ref")]
        against: Option<String>,
    },
    /// Bump or set the package version
    Version {
        /// Choose major, minor, patch, or an exact SemVer greater than the current version
        #[arg(value_name = "major|minor|patch|version", value_parser = VersionChange::parse)]
        change: VersionChange,
        /// Select a listed plugin from the marketplace
        #[arg(long)]
        plugin: Option<String>,
        /// Show the version change without writing files
        #[arg(long)]
        dry_run: bool,
    },
    /// Create a release for the current package version
    Release(ReleaseOptions),
    /// Publish a tagged package to the registry
    Publish {
        /// Select an existing local tag for this package version
        #[arg(long)]
        tag: Option<String>,
        /// Print the request without contacting the registry
        #[arg(long)]
        dry_run: bool,
    },
    /// Yank a published registry version
    Yank {
        pkg: String,
        #[arg(id = "package_version", value_name = "VERSION")]
        version: semver::Version,
        /// Explain why the version is being yanked
        #[arg(long)]
        reason: Option<String>,
    },
    /// Restore a version after an ordinary yank
    Unyank {
        pkg: String,
        #[arg(id = "package_version", value_name = "VERSION")]
        version: semver::Version,
    },
    /// Manage a marketplace
    #[command(subcommand)]
    Marketplace(MarketplaceCommand),
    /// Manage the knacksack installation
    #[command(name = "self", subcommand)]
    SelfManagement(SelfCommand),
    /// Manage cached package data
    #[command(subcommand)]
    Cache(CacheCommand),
    /// Print a completion script for a shell
    ///
    /// One script covers both `ks` and `knacksack`. Add the install line for your shell to its
    /// startup file; the commands reference lists them.
    Completions {
        /// The shell to print the script for.
        #[arg(value_enum, value_name = "SHELL")]
        shell: clap_complete::Shell,
    },
    /// Start an executable part with its declared powers.
    #[command(hide = true)]
    Exec(ExecArgs),
    /// Show sample status and diagnostic output
    #[command(name = "__style-demo", hide = true)]
    StyleDemo,
}

#[derive(clap::Args)]
#[command(group(ArgGroup::new("launch").args(["command_b64", "argv"]).required(true)))]
pub(crate) struct ExecArgs {
    #[arg(long)]
    pub powers: String,
    #[arg(long)]
    pub part: String,
    #[arg(long)]
    pub blocking: bool,
    #[arg(long)]
    pub command_b64: Option<String>,
    #[arg(long, requires = "command_b64")]
    pub expand_agent_tokens: bool,
    #[arg(long)]
    pub plugin_dir: Option<std::path::PathBuf>,
    #[arg(last = true, num_args = 1..)]
    pub argv: Vec<std::ffi::OsString>,
}

#[derive(clap::Args)]
pub(crate) struct ReleaseOptions {
    /// Select a listed plugin from the marketplace
    #[arg(long)]
    pub(crate) plugin: Option<String>,
    /// Set the release notes
    #[arg(long)]
    pub(crate) notes: Option<String>,
    /// Select the hosting service for the chosen remote
    #[arg(long, value_enum)]
    pub(crate) host: Option<ReleaseHost>,
    /// Create only the local annotated tag
    #[arg(long)]
    pub(crate) no_push: bool,
    /// Check prerequisites and print the planned commands
    #[arg(long)]
    pub(crate) dry_run: bool,
}

#[derive(Clone, Copy, Eq, PartialEq, ValueEnum)]
pub(crate) enum ReleaseHost {
    Github,
    Gitlab,
}

#[derive(Clone)]
pub(crate) enum VersionChange {
    Major,
    Minor,
    Patch,
    Exact(semver::Version),
}

impl VersionChange {
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "major" => Ok(Self::Major),
            "minor" => Ok(Self::Minor),
            "patch" => Ok(Self::Patch),
            _ => semver::Version::parse(value)
                .map(Self::Exact)
                .map_err(|error| {
                    format!("expected major, minor, patch, or an exact SemVer ({error})")
                }),
        }
    }
}

#[derive(Subcommand)]
pub(crate) enum MarketplaceCommand {
    /// Build the marketplace catalog
    Build {
        /// Check generated files without writing them.
        #[arg(long)]
        check: bool,
    },
}

#[derive(Subcommand)]
pub(crate) enum SelfCommand {
    /// Update knacksack to the latest version
    Update {
        /// Report whether an update is available without installing it
        #[arg(long)]
        check: bool,
    },
}

#[derive(Subcommand)]
pub(crate) enum CacheCommand {
    /// Remove cached package data
    ///
    /// Packages are fetched again from their sources the next time a command needs them.
    /// That needs the network, and the source must still exist. Installed plugins are not
    /// affected.
    Clean {
        /// Report what would be removed and how much space it would free.
        #[arg(long)]
        dry_run: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::{Cli, ColorChoice};
    use clap::{CommandFactory, Parser};

    #[test]
    fn visible_subcommands_describe_themselves() {
        fn check(command: &clap::Command) {
            for child in command
                .get_subcommands()
                .filter(|child| !child.is_hide_set())
            {
                let about = child
                    .get_about()
                    .map(ToString::to_string)
                    .unwrap_or_default();
                assert!(
                    !about.trim().is_empty() && about.len() < 70 && !about.ends_with('.'),
                    "{} needs a short description: {about:?}",
                    child.get_name(),
                );
                check(child);
            }
        }

        check(&Cli::command());
    }

    #[test]
    fn globals_capture_parsed_options() {
        let cli = Cli::try_parse_from([
            "ks", "sync", "-vv", "--json", "--locked", "-g", "--color", "always",
        ])
        .unwrap()
        .validate(&mut Cli::command())
        .unwrap();
        let globals = cli.globals();
        assert!(!globals.quiet);
        assert_eq!(globals.verbose, 2);
        assert!(globals.json);
        assert!(globals.locked);
        assert!(globals.global);
        assert_eq!(globals.color, ColorChoice::Always);

        let cli = Cli::try_parse_from(["ks", "sync", "-q"]).unwrap();
        let globals = cli.globals();
        assert!(globals.quiet);
        assert_eq!(globals.verbose, 0);
        assert!(!globals.json);
        assert!(!globals.locked);
        assert!(!globals.global);
        assert_eq!(globals.color, ColorChoice::Auto);
    }

    #[test]
    fn marketplace_alias_and_declaration_accept_several_specs() {
        for marketplace in ["team", "team=https://example.org/team/skills"] {
            Cli::try_parse_from(["ks", "add", "--marketplace", marketplace, "a@^1", "b"])
                .unwrap()
                .validate(&mut Cli::command())
                .unwrap();
        }
    }

    #[test]
    fn other_source_and_pin_options_require_one_spec() {
        use clap::error::ErrorKind;

        for (flag, value) in [
            ("--git", "https://example.org/team/skills"),
            ("--subdir", "plugins/a"),
            ("--registry", "team/a"),
            ("--path", "./plugins/a"),
            ("--rev", "abc"),
            ("--branch", "main"),
            ("--tag", "v1.0.0"),
        ] {
            for marketplace in [
                None,
                Some("team"),
                Some("team=https://example.org/team/skills"),
            ] {
                let mut args = vec!["ks", "add", "a", "b", flag, value];
                if let Some(marketplace) = marketplace {
                    args.extend(["--marketplace", marketplace]);
                }
                let Err(error) =
                    Cli::try_parse_from(&args).and_then(|cli| cli.validate(&mut Cli::command()))
                else {
                    panic!("accepted {args:?}");
                };
                assert_eq!(error.kind(), ErrorKind::ArgumentConflict, "{args:?}");
            }
        }
    }
}
