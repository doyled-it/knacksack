use std::{
    borrow::Cow,
    path::Path,
    process::{Command, Output, Stdio},
};

use crate::output::diagnostic::Diagnostic;

use super::failure;

pub(super) struct Git<'a>(pub &'a Path);

impl Git<'_> {
    pub fn capture(&self, args: &[&str], help: &str) -> Result<String, Diagnostic> {
        git_output(self.0, args)
            .and_then(|output| {
                if output.status.success() {
                    Ok(String::from_utf8_lossy(&output.stdout)
                        .trim_end_matches(['\r', '\n'])
                        .to_owned())
                } else {
                    Err(command_failure(&format!("git {}", args[0]), &output))
                }
            })
            .map_err(|diagnostic| diagnostic.help(help))
    }

    pub fn remote(&self) -> Result<String, Diagnostic> {
        let help = "run git branch -vv to inspect the current branch's upstream";
        let branch = self.capture(&["rev-parse", "--symbolic-full-name", "HEAD"], help)?;
        if branch.starts_with("refs/heads/") {
            let upstream = self.capture(
                &["for-each-ref", "--format=%(upstream:remotename)", &branch],
                help,
            )?;
            if !upstream.is_empty() && upstream != "." {
                return Ok(upstream);
            }
        }
        Ok("origin".into())
    }
}

fn git_output(root: &Path, args: &[&str]) -> Result<Output, Diagnostic> {
    Command::new("git")
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .args(args)
        .output()
        .map_err(|error| failure("cannot run git").cause(error.to_string()))
}

/// Remove credentials while preserving the URL shape and repository path.
pub(super) fn public_url(url: &str) -> Cow<'_, str> {
    if let Some((scheme, rest)) = url.split_once("://") {
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        if let Some((_, host)) = rest[..end].rsplit_once('@') {
            return Cow::Owned(format!("{scheme}://{host}{}", &rest[end..]));
        }
    } else if let Some((authority, path)) = url.split_once(':')
        && !path.trim().is_empty()
        && !authority.contains(['/', '\\'])
        && let Some((_, host)) = authority.rsplit_once('@')
    {
        return Cow::Owned(format!("{host}:{path}"));
    }
    Cow::Borrowed(url)
}

pub(super) fn command_failure(command: &str, output: &Output) -> Diagnostic {
    let mut diagnostic = failure(format!("{command} failed")).cause(output.status.to_string());
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stderr.trim().is_empty() {
        let redacted: String = stderr
            .trim()
            .split_inclusive(char::is_whitespace)
            .map(public_url)
            .collect();
        diagnostic = diagnostic.cause(redacted);
    }
    diagnostic
}
