use std::{
    io,
    path::Path,
    process::{Command, Output, Stdio},
};

use crate::{cli::ReleaseHost, output::diagnostic::Diagnostic};

use super::{failure, git::command_failure, render_command};

pub(super) struct Hosting {
    program: &'static str,
    repository: Option<String>,
    pub create: Vec<String>,
}

impl Hosting {
    pub fn new(
        override_host: Option<ReleaseHost>,
        url: &str,
        tag: &str,
        notes: Option<&str>,
        prerelease: bool,
    ) -> Result<Self, Diagnostic> {
        let project = parse_project(url);
        let host =
            override_host
                .or_else(|| project.as_ref().and_then(|project| guess(project.hostname)))
                .ok_or_else(|| {
                    failure("cannot determine the release host")
                .cause(format!("remote URL is `{url}`"))
                .help("run ks release --host github or ks release --host gitlab for this remote")
                })?;
        let (program, create) = match host {
            ReleaseHost::Github => {
                let mut args = vec!["release", "create", tag, "--verify-tag", "--title", tag];
                if let Some(notes) = notes {
                    args.extend(["--notes", notes]);
                } else {
                    args.push("--generate-notes");
                }
                if prerelease {
                    args.push("--prerelease");
                }
                ("gh", args)
            }
            ReleaseHost::Gitlab => (
                "glab",
                vec![
                    "release",
                    "create",
                    tag,
                    "--notes",
                    notes.unwrap_or(tag),
                    "--no-update",
                ],
            ),
        };
        let repository = project.map(|project| {
            let path = project.path.trim_end_matches('/');
            let path = path.strip_suffix(".git").unwrap_or(path);
            match host {
                ReleaseHost::Github => format!("{}/{path}", project.hostname),
                ReleaseHost::Gitlab => {
                    format!("{}://{}/{path}", project.web_scheme, project.web_authority)
                }
            }
        });
        let mut hosting = Self {
            program,
            repository,
            create: create.into_iter().map(str::to_owned).collect(),
        };
        if let Some(repository) = &hosting.repository {
            hosting.create.extend(["--repo".into(), repository.clone()]);
        }
        Ok(hosting)
    }

    pub fn render(&self) -> String {
        render_command(self.program, self.create.iter().map(String::as_str))
    }

    pub fn ensure_missing(&self, root: &Path, tag: &str) -> Result<(), Diagnostic> {
        let mut args = vec!["release", "view", tag];
        if let Some(repository) = &self.repository {
            args.extend(["--repo", repository]);
        }
        let output = self.output(root, &args)?;
        if output.status.success() {
            return Err(
                failure(format!("a hosted release for `{tag}` already exists")).help(format!(
                    "inspect it with {}",
                    render_command(self.program, args)
                )),
            );
        }
        Ok(())
    }

    pub fn publish(&self, root: &Path) -> Result<(), Diagnostic> {
        let args: Vec<_> = self.create.iter().map(String::as_str).collect();
        let output = self.output(root, &args)?;
        if output.status.success() {
            return Ok(());
        }
        Err(command_failure(self.program, &args, &output)
            .cause("the tag was pushed")
            .help(format!(
                "fix the hosting error and run {}, or retry ks release",
                self.render()
            )))
    }

    fn output(&self, root: &Path, args: &[&str]) -> Result<Output, Diagnostic> {
        Command::new(self.program)
            .current_dir(root)
            .env("GH_PROMPT_DISABLED", "1")
            .env("GLAB_PROMPT_DISABLED", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null())
            .args(args)
            .output()
            .map_err(|error| {
                let headline = if error.kind() == io::ErrorKind::NotFound {
                    format!("{} was not found on PATH", self.program)
                } else {
                    format!("cannot run {}", self.program)
                };
                failure(headline)
                    .cause(error.to_string())
                    .cause("the tag was pushed")
                    .help(format!("run {}", self.render()))
            })
    }
}

fn guess(host: &str) -> Option<ReleaseHost> {
    let host = host.to_ascii_lowercase();
    if host == "github.com" {
        Some(ReleaseHost::Github)
    } else if host.starts_with("gitlab.") {
        Some(ReleaseHost::Gitlab)
    } else {
        None
    }
}

struct Project<'a> {
    hostname: &'a str,
    web_authority: &'a str,
    web_scheme: &'a str,
    path: &'a str,
}

fn parse_project(url: &str) -> Option<Project<'_>> {
    let (scheme, authority, path) = if let Some((scheme, rest)) = url.split_once("://") {
        if !matches!(scheme, "https" | "http" | "ssh" | "git") {
            return None;
        }
        let (authority, path) = rest.split_once('/')?;
        (scheme, authority, path)
    } else {
        let (authority, path) = url.split_once(':')?;
        // A colon after a slash or a drive letter belongs to a local path.
        if authority.contains(['/', '\\']) || authority.len() < 2 {
            return None;
        }
        ("ssh", authority, path)
    };
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let hostname = if let Some(bracketed) = authority.strip_prefix('[') {
        let (address, _) = bracketed.split_once(']')?;
        &authority[..address.len() + 2]
    } else {
        authority.split(':').next()?
    };
    let path = path.trim_start_matches('/');
    let (web_scheme, web_authority) = match scheme {
        "http" | "https" => (scheme, authority),
        _ => ("https", hostname),
    };
    (!hostname.is_empty() && !path.is_empty()).then_some(Project {
        hostname,
        web_authority,
        web_scheme,
        path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosted_gitlab_command_keeps_the_https_port() {
        let hosting = Hosting::new(
            None,
            "https://gitlab.example.org:8443/team/project.git",
            "v1.2.3",
            None,
            false,
        )
        .unwrap_or_else(|error| panic!("{}", error.headline));
        assert_eq!(
            hosting.create.last().unwrap(),
            "https://gitlab.example.org:8443/team/project"
        );
    }

    #[test]
    fn recognizes_hosts_in_supported_git_url_forms() {
        for url in [
            "https://gitlab.example.org/team/project.git",
            "ssh://git@gitlab.example.org:2222/team/project.git",
            "git@gitlab.example.org:team/project.git",
        ] {
            let project = parse_project(url).unwrap();
            assert_eq!(project.hostname, "gitlab.example.org");
            assert_eq!(project.path, "team/project.git");
            assert!(guess(project.hostname) == Some(ReleaseHost::Gitlab));
        }
        assert!(guess("GITHUB.COM") == Some(ReleaseHost::Github));
        assert!(guess("example.org").is_none());
        assert!(parse_project("C:\\projects\\repo.git").is_none());
        assert!(parse_project("/tmp/repo.git").is_none());
    }
}
