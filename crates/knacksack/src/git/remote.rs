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
            Self::Remote(remote) => Some(super::process::ls_remote_command(&remote.0)),
            #[cfg(test)]
            Self::Local(_) => None,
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
                "https://example.org/project.git",
            ),
            ("git@example.org:project.git", "example.org:project.git"),
        ] {
            let fetch = FetchUrl::parse(transport).unwrap();
            assert_eq!(
                fetch.ls_remote_command().unwrap(),
                format!("git ls-remote {public}")
            );
        }
    }
}
