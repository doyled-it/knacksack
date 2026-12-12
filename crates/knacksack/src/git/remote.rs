//! Git transport URLs validated before constructing any command.

use std::ffi::OsStr;
#[cfg(test)]
use std::path::PathBuf;

use crate::source::{SourceError, SourceId};

#[derive(Clone)]
pub enum FetchUrl {
    Remote(ParsedRemote),
    #[cfg(test)]
    Local(PathBuf),
}

/// A validated remote with its original transport spelling.
#[derive(Clone)]
pub struct ParsedRemote(String);

impl FetchUrl {
    pub fn parse(url: &str) -> Result<Self, SourceError> {
        // Double colons in a transport prefix select a Git remote helper.
        let helper = url.split_once("::").is_some_and(|(prefix, _)| {
            !prefix.is_empty()
                && prefix
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"+.-_".contains(&byte))
        });
        if url.starts_with('-')
            || helper
            || url.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(SourceError::InvalidGitUrl);
        }
        SourceId::parse_git_transport(url)?;
        Ok(Self::Remote(ParsedRemote(url.to_owned())))
    }

    pub(super) fn as_arg(&self) -> &OsStr {
        match self {
            Self::Remote(remote) => OsStr::new(&remote.0),
            #[cfg(test)]
            Self::Local(path) => path.as_os_str(),
        }
    }

    pub(super) fn is_local(&self) -> bool {
        match self {
            Self::Remote(_) => false,
            #[cfg(test)]
            Self::Local(_) => true,
        }
    }

    pub(crate) fn ls_remote_command(&self) -> Option<String> {
        match self {
            Self::Remote(remote) => Some(format!("git ls-remote {}", remote.retry_argument())),
            #[cfg(test)]
            Self::Local(_) => None,
        }
    }
}

impl ParsedRemote {
    fn retry_argument(&self) -> String {
        let url = if let Some((scheme, rest)) = self.0.split_once("://")
            && let Some((authority, path)) = rest.split_once('/')
            && let Some((userinfo, host)) = authority.rsplit_once('@')
        {
            let user = if scheme.eq_ignore_ascii_case("ssh") {
                userinfo.split(':').next().unwrap_or_default()
            } else {
                "<redacted>"
            };
            format!("{scheme}://{user}@{host}/{path}")
        } else {
            self.0.clone()
        };
        if url
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b":/@._-+=".contains(&b))
        {
            url
        } else if cfg!(windows) {
            format!(r#""{}""#, url.replace('"', r#"\""#))
        } else {
            format!("'{}'", url.replace('\'', "'\\''"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_command_preserves_transport_and_redacts_userinfo() {
        for (transport, public) in [
            (
                "https://example.org/project.git",
                "https://example.org/project.git",
            ),
            (
                "ssh://example.org:2222/project.git",
                "ssh://example.org:2222/project.git",
            ),
            (
                "https://user:secret@example.org/project.git",
                "https://<redacted>@example.org/project.git",
            ),
            (
                "https://token@example.org/project.git",
                "https://<redacted>@example.org/project.git",
            ),
            (
                "ssh://git:secret@github.com:2222/org/repo.git",
                "ssh://git@github.com:2222/org/repo.git",
            ),
            ("git@github.com:org/repo.git", "git@github.com:org/repo.git"),
            (
                "git@example.org:2222/project.git",
                "git@example.org:2222/project.git",
            ),
            ("git@[::1]:org/repo.git", "git@[::1]:org/repo.git"),
        ] {
            let fetch = FetchUrl::parse(transport).unwrap();
            assert_eq!(
                fetch.ls_remote_command().unwrap(),
                if public.contains(['<', '[']) {
                    if cfg!(windows) {
                        format!(r#"git ls-remote "{public}""#)
                    } else {
                        format!("git ls-remote '{public}'")
                    }
                } else {
                    format!("git ls-remote {public}")
                }
            );
        }
    }
}
