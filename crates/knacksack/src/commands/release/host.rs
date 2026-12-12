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
        let inferred_host = || project.as_ref().and_then(|project| guess(project.hostname));
        let host = override_host.or_else(inferred_host).ok_or_else(|| {
            failure("cannot determine the release host")
                .cause(format!("remote URL is `{url}`"))
                .help("run ks release --host github or ks release --host gitlab for this remote")
        })?;
        let (program, args) = match host {
            ReleaseHost::Github => (
                "gh",
                vec!["release", "create", tag, "--verify-tag", "--title", tag],
            ),
            ReleaseHost::Gitlab => ("glab", vec!["release", "create", tag]),
        };
        let mut create: Vec<_> = args.into_iter().map(str::to_owned).collect();
        match (host, notes) {
            (ReleaseHost::Github, None) => create.push("--generate-notes".into()),
            (_, notes) => create.push(format!("--notes={}", notes.unwrap_or(tag))),
        }
        if host == ReleaseHost::Github && prerelease {
            create.push("--prerelease".into());
        }
        if host == ReleaseHost::Gitlab {
            create.push("--no-update".into());
        }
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
        if let Some(repository) = &repository {
            create.extend(["--repo".into(), repository.clone()]);
        }
        Ok(Self {
            program,
            repository,
            create,
        })
    }

    pub fn render(&self) -> String {
        render_command(self.program, self.create.iter().map(String::as_str))
    }

    fn view_args<'a>(&'a self, tag: &'a str) -> Vec<&'a str> {
        let mut args = vec!["release", "view", tag];
        if let Some(repository) = &self.repository {
            args.extend(["--repo", repository]);
        }
        args
    }

    pub fn render_view(&self, tag: &str) -> String {
        render_command(self.program, self.view_args(tag))
    }

    pub fn ensure_missing(&self, root: &Path, tag: &str) -> Result<(), Diagnostic> {
        let command = self.render_view(tag);
        let output = self
            .output(root, &self.view_args(tag))
            .map_err(|error| error.cause(format!("could not run {command}")))?;
        if output.status.success() {
            return Err(
                failure(format!("a hosted release for `{tag}` already exists"))
                    .help(format!("inspect it with {command}")),
            );
        }
        if output.status.code() == Some(1) && self.release_not_found(&output.stderr) {
            return Ok(());
        }
        Err(command_failure(&command, &output)
            .help("resolve the hosting error and retry ks release"))
    }

    fn release_not_found(&self, stderr: &[u8]) -> bool {
        let stderr = String::from_utf8_lossy(stderr).to_ascii_lowercase();
        let words = stderr
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .filter(|word| !word.is_empty());
        let http_not_found = words
            .clone()
            .zip(words.skip(1))
            .any(|pair| pair == ("http", "404"));
        http_not_found
            || stderr.contains("release not found")
            || self.program == "glab"
                && stderr.lines().any(|line| {
                    let message = line
                        .rsplit_once(": ")
                        .map_or(line, |(_, message)| message)
                        .trim();
                    matches!(message, "404" | "not found") || message.starts_with("404 ")
                })
    }

    pub fn publish(&self, root: &Path) -> Result<(), Diagnostic> {
        let args: Vec<_> = self.create.iter().map(String::as_str).collect();
        let output = self.output(root, &args)?;
        if output.status.success() {
            return Ok(());
        }
        Err(
            command_failure(&format!("{} release create", self.program), &output)
                .cause("the tag was pushed")
                .help(format!(
                    "fix the hosting error and run {}, or retry ks release",
                    self.render()
                )),
        )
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
