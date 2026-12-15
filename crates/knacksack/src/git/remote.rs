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

    /// True when git will fetch over https, whatever the canonical identity says.
    pub fn is_https(&self) -> bool {
        match self {
            Self::Remote(remote) => remote
                .0
                .get(..8)
                .is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://")),
            #[cfg(test)]
            Self::Local(_) => false,
        }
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
            Self::Remote(remote) => Some(ls_remote_command(&remote.0, false)),
            #[cfg(test)]
            Self::Local(_) => None,
        }
    }
}

pub(super) fn ls_remote_command(url: &str, local: bool) -> String {
    let url = if local {
        url.to_owned()
    } else {
        retry_argument(url)
    };
    let argument = if !url.starts_with('-')
        && url
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b":/@._-+=".contains(&b))
    {
        url
    } else if cfg!(windows) {
        format!(r#""{}""#, url.replace('"', r#"\""#))
    } else {
        format!("'{}'", url.replace('\'', "'\\''"))
    };
    format!("git ls-remote {argument}")
}

/// Render a remote without credentials, query parameters or a fragment.
pub(crate) fn retry_argument(url: &str) -> String {
    let url = url.split(['?', '#']).next().unwrap_or_default();
    if let Some((scheme, rest)) = url.split_once("://")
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
        url.to_owned()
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

    #[test]
    fn retry_command_omits_query_and_fragment() {
        assert_eq!(
            ls_remote_command(
                "ssh://git:secret@github.com:2222/org/repo.git?token=secret#private",
                false,
            ),
            "git ls-remote ssh://git@github.com:2222/org/repo.git"
        );
    }
}
