use std::{fs, io, path::Path};

use serde_json::{Map, json};

use crate::{
    ExitCode, Globals,
    author::{
        check::{self, Findings},
        local_dependencies,
        package::{self, Selection},
    },
    cli::ReleaseOptions,
    manifest::{self, MarketplacePlugin},
    output::{diagnostic::Diagnostic, status::Status},
    source::{public_url, valid_git_tag},
};

use git::Git;
use host::Hosting;

pub(crate) mod git;
mod host;

pub(super) fn run(globals: &Globals, options: ReleaseOptions) -> ExitCode {
    crate::progress::phase("Checking release inputs", None);
    let result = (|| {
        let selected = package::select(options.plugin.as_deref())?;
        let plan = Plan::prepare(&selected, &options)?;
        Ok(plan.publish(globals, &selected.root, &options))
    })();
    result.unwrap_or_else(|diagnostic| super::report(globals, &diagnostic, None))
}

struct Plan {
    tag: String,
    head: String,
    remote: String,
    remote_url: String,
    resume: bool,
    create_tag: bool,
    hosting: Option<Hosting>,
}

impl Plan {
    fn prepare(selected: &Selection, options: &ReleaseOptions) -> Result<Self, Diagnostic> {
        let git = Git(&selected.root);
        let root = git.capture(
            &["rev-parse", "--show-toplevel"],
            "use a Git checkout or run git init and commit the package",
        )?;
        let tag = tag_name(selected, Path::new(&root))?;
        if !valid_git_tag(&tag) {
            return Err(failure(format!("invalid release tag `{tag}`"))
                .cause("the generated tag is not a valid Git ref name")
                .help("rename the package in ks.toml to avoid invalid Git ref syntax such as two consecutive dots"));
        }
        let reference = format!("refs/tags/{tag}");

        let head = git.capture(
            &["rev-parse", "--verify", "HEAD"],
            "run git add and git commit to record the package",
        )?;
        ensure_clean(&git)?;
        local_dependencies::check_release(&selected.root, Path::new(&root))?;
        ensure_check(&selected.root)?;
        let remote = git.remote()?;
        let tracking_prefix = format!("refs/remotes/{remote}/");
        let branches = git.capture(
            &["branch", "-r", "--contains", "HEAD", "--format=%(refname)"],
            "run git fetch and git push to publish the current commit",
        )?;
        if !branches
            .lines()
            .any(|branch| branch.starts_with(&tracking_prefix))
        {
            return Err(failure(format!(
                "HEAD is not contained in a tracking branch for `{remote}`"
            ))
            .help(format!(
                "run git push -u {remote} <branch>, or git fetch {remote} if HEAD is already pushed"
            )));
        }

        let remote_url = git.capture(
            &["remote", "get-url", "--push", "--", &remote],
            "run git remote -v and configure the branch upstream or origin",
        )?;
        let display_url = public_url(&remote_url);
        let hosting = if options.no_push {
            None
        } else {
            Some(Hosting::new(
                options.host,
                &display_url,
                &tag,
                options.notes.as_deref(),
                !selected.package.version.pre.is_empty(),
            )?)
        };
        let resume = !options.no_push && remote_tag_matches(&git, &remote_url, &reference, &head)?;
        let create_tag =
            !resume && needs_local_tag(&git, &tag, &reference, &head, options.no_push)?;
        Ok(Self {
            tag,
            head,
            remote,
            remote_url: display_url.into_owned(),
            resume,
            create_tag,
            hosting,
        })
    }

    fn publish(&self, globals: &Globals, root: &Path, options: &ReleaseOptions) -> ExitCode {
        let git = Git(root);
        let reference = format!("refs/tags/{}", self.tag);
        let refspec = format!("{reference}:{reference}");
        let tag_args = ["tag", "-a", &self.tag, &self.head, "-m", &self.tag];
        let push_args = ["push", "--no-follow-tags", "--", &self.remote, &refspec];
        let mut commands = Vec::new();
        if self.create_tag {
            commands.push(render_command("git", tag_args));
        }
        if !options.no_push && !self.resume {
            commands.push(render_command("git", push_args));
        }
        if let Some(hosting) = &self.hosting {
            if self.resume {
                commands.push(hosting.render_view(&self.tag));
            }
            commands.push(hosting.render());
        }

        let remote = format!("remote: {} ({})", self.remote, self.remote_url);
        let mut fields = json!({
            "tag": self.tag,
            "remote": self.remote,
            "remote_url": self.remote_url,
            "dry_run": options.dry_run,
            "no_push": options.no_push,
            "resumed": self.resume && !options.no_push,
        });
        if options.dry_run {
            fields["commands"] = json!(commands);
            let verb = if options.no_push {
                "Would tag"
            } else {
                "Would release"
            };
            let status = Status::new(verb)
                .suffix(format!(" {}", self.tag))
                .detail(format!("{remote}\n  {}", commands.join("\n  ")));
            return super::success(globals, &status, fields);
        }

        crate::progress::phase("Publishing release", None);
        let result = (|| {
            if self.create_tag {
                git.capture(&tag_args, "check Git tag permissions and retry ks release")?;
            }
            if let Some(hosting) = &self.hosting {
                if self.resume {
                    hosting.ensure_missing(root, &self.tag)?;
                } else {
                    git.capture(
                        &push_args,
                        "check Git push access for the remote and retry ks release",
                    )?;
                }
                hosting.publish(root)?;
            }
            Ok(())
        })();
        if let Err(diagnostic) = result {
            let status = Status::new("Selected").suffix(format!(" {remote}"));
            return super::report_with_fields(
                globals,
                &diagnostic,
                Some(&status),
                fields.as_object().cloned().unwrap_or_else(Map::new),
            );
        }

        let verb = if options.no_push {
            "Tagged"
        } else {
            "Released"
        };
        let status = Status::new(verb)
            .suffix(format!(" {}", self.tag))
            .detail(remote);
        super::success(globals, &status, fields)
    }
}

fn ensure_clean(git: &Git<'_>) -> Result<(), Diagnostic> {
    let help = "run git status, then commit or stash the changes";
    let tracked = git.capture(&["status", "--porcelain=v1", "--untracked-files=no"], help)?;
    let untracked = git.capture(
        &["ls-files", "--others", "--exclude-standard", "--", "."],
        help,
    )?;
    if tracked.is_empty() && untracked.is_empty() {
        return Ok(());
    }
    let mut error = failure("working tree has changes").help(help);
    for line in tracked.lines().chain(untracked.lines()).take(8) {
        error = error.cause(line);
    }
    Err(error)
}

fn ensure_check(root: &Path) -> Result<(), Diagnostic> {
    let mut findings = Findings::default();
    if let Err(error) = check::inspect(root, false, false, &mut findings) {
        findings.problem(error);
    }
    if findings.problems.is_empty() {
        return Ok(());
    }
    let mut diagnostic = failure("ks check found errors")
        .help("run ks check from the package folder and fix the reported errors");
    for finding in findings.problems {
        diagnostic = diagnostic.cause(finding.diagnostic.headline);
    }
    Err(diagnostic)
}

pub(crate) fn tag_name(selected: &Selection, git_root: &Path) -> Result<String, Diagnostic> {
    let resolve = |path: &Path| {
        path.canonicalize().map_err(|error| {
            failure("cannot resolve the package location")
                .cause(error.to_string())
                .help("run git rev-parse --show-toplevel and check the package path")
        })
    };
    let root = resolve(git_root)?;
    let package = resolve(&selected.root)?;
    for directory in package
        .ancestors()
        .skip(1)
        .take_while(|path| path.starts_with(&root))
    {
        let manifest = match fs::read_to_string(directory.join("ks.toml")) {
            Ok(text) => manifest::parse(&text).map_err(Diagnostic::from)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(failure("cannot read an ancestor ks.toml")
                    .cause(error.to_string())
                    .help("check the ancestor manifest permissions and retry"));
            }
        };
        if let Some(marketplace) = manifest.marketplace {
            let relative = package
                .strip_prefix(directory)
                .expect("directory is an ancestor");
            for entry in marketplace.plugin {
                let MarketplacePlugin::Local { path } = entry else {
                    continue;
                };
                let path = manifest::normalize_plugin_path(&path).map_err(Diagnostic::from)?;
                if relative == Path::new(&path) {
                    return Ok(format!(
                        "{}--v{}",
                        selected.package.name, selected.package.version
                    ));
                }
            }
        }
    }
    Ok(format!("v{}", selected.package.version))
}

fn remote_tag_matches(
    git: &Git<'_>,
    url: &str,
    reference: &str,
    head: &str,
) -> Result<bool, Diagnostic> {
    let peeled = format!("{reference}^{{}}");
    let refs = git.capture(
        &["ls-remote", "--", url, reference, &peeled],
        "check the selected remote URL and Git credentials, then retry",
    )?;
    let find = |name: &str| {
        refs.lines()
            .filter_map(|line| line.split_once('\t'))
            .find_map(|(hash, found)| (found == name).then_some(hash))
    };
    match find(&peeled).or_else(|| find(reference)) {
        None => Ok(false),
        Some(hash) if hash == head => Ok(true),
        Some(hash) => Err(failure("remote tag points to a different commit")
            .cause(format!("`{reference}` points to {hash}, HEAD is {head}"))
            .help("run ks version patch, then commit and push the new version before releasing")),
    }
}

fn needs_local_tag(
    git: &Git<'_>,
    tag: &str,
    reference: &str,
    head: &str,
    no_push: bool,
) -> Result<bool, Diagnostic> {
    let help = "run git tag --list to inspect the local tags";
    let tags = git.capture(
        &[
            "for-each-ref",
            "--format=%(refname) %(objecttype)",
            reference,
        ],
        help,
    )?;
    let local = tags
        .lines()
        .filter_map(|line| line.split_once(' '))
        .find_map(|(name, kind)| (name == reference).then_some(kind));
    match local {
        None => return Ok(true),
        Some("tag") if !no_push => {
            let revision = format!("{reference}^{{commit}}");
            if git.capture(&["rev-parse", "--verify", &revision], help)? == head {
                return Ok(false);
            }
        }
        Some(_) => {}
    }
    Err(
        failure(format!("local tag `{tag}` already exists")).help(format!(
            "run git show {reference} to inspect it before choosing a new version"
        )),
    )
}

fn render_command<'a>(program: &'a str, args: impl IntoIterator<Item = &'a str>) -> String {
    let quote = |value: &str| {
        if !value.is_empty()
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"/._:+-@=%".contains(&byte))
        {
            value.to_owned()
        } else {
            format!("'{}'", value.replace('\'', "'\\''"))
        }
    };
    std::iter::once(program)
        .chain(args)
        .map(quote)
        .collect::<Vec<_>>()
        .join(" ")
}

fn failure(headline: impl Into<String>) -> Diagnostic {
    Diagnostic::new(headline, ExitCode::Failure)
}
