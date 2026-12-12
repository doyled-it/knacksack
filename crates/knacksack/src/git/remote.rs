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
}
