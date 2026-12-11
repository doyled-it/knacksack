//! Canonical package source identity.

use std::borrow::Cow;
use std::fmt;
use std::net::Ipv6Addr;
use std::str::FromStr;

use crate::{ExitCode, output::diagnostic::Diagnostic};

const HTTPS_GIT_HOSTS: &[&str] = &["github.com", "gitlab.com", "bitbucket.org", "codeberg.org"];
const SUBDIR: &str = "?subdir=";

/// A canonical Git or relative path identity suitable for the lockfile.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SourceId(String);

impl SourceId {
    /// Derive an identity from a Git fetch URL and an optional package subdirectory.
    pub fn parse_git(url: &str, subdir: Option<&str>) -> Result<Self, SourceError> {
        let url = url.split(['?', '#']).next().unwrap_or_default();
        let remote = GitRemote::parse(url)?;
        let repository = remote.repository_path();
        let path = repository.trim_end_matches('/');
        let path = path
            .strip_suffix(".git")
            .unwrap_or(path)
            .trim_end_matches('/');
        let port = remote
            .port
            .filter(|&port| port != remote.scheme.default_port());
        remote.identity(path, port, subdir)
    }

    /// Derive an identity from a relative dependency path.
    pub fn path(rel: &str) -> Result<Self, SourceError> {
        let path = relative_path(rel).ok_or(SourceError::InvalidPath)?;
        let path = if path.is_empty() { "." } else { &path };
        Ok(Self(format!("path+{path}")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SourceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SourceId {
    type Err = SourceError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let id = if let Some(path) = value.strip_prefix("path+") {
            Self::path(path)?
        } else if let Some(git) = value.strip_prefix("git+") {
            let (url, subdir) = match git.split_once(SUBDIR) {
                Some((url, dir)) => (url, Some(dir)),
                None => (git, None),
            };
            let remote = GitRemote::parse(url)?;
            let port = remote.port.filter(|&port| {
                // An HTTPS identity on these hosts can record a non-default SSH port.
                port != remote.scheme.default_port()
                    || HTTPS_GIT_HOSTS.contains(&remote.host.as_str())
            });
            // Preserve a literal `.git` suffix here, such as one derived from `name.git.git`.
            remote.identity(remote.repository_path().trim_end_matches('/'), port, subdir)?
        } else {
            return Err(SourceError::NonCanonical);
        };
        if id.as_str() == value {
            Ok(id)
        } else {
            Err(SourceError::NonCanonical)
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SourceError {
    InsecureGitUrl,
    InvalidGitUrl,
    InvalidSubdir,
    InvalidPath,
    NonCanonical,
}

impl fmt::Display for SourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InsecureGitUrl => "plain HTTP Git URLs are unsupported",
            Self::InvalidGitUrl => {
                "expected an HTTPS, SSH or scp-style Git URL with a host and repository path"
            }
            Self::InvalidSubdir => {
                "the subdirectory must be relative and use `/` with no `..` segments"
            }
            Self::InvalidPath => {
                "the dependency path must be relative and use `/` with no `..` segments"
            }
            Self::NonCanonical => "expected a canonical Git or path source identifier",
        })
    }
}

impl std::error::Error for SourceError {}

impl From<SourceError> for Diagnostic {
    fn from(error: SourceError) -> Self {
        let (headline, help) = match error {
            SourceError::InsecureGitUrl => (
                "invalid Git source",
                "change `http://` to `https://` in the Git URL",
            ),
            SourceError::InvalidGitUrl => (
                "invalid Git source",
                "set the Git URL to `https://<host>/<owner>/<repo>` or `ssh://<host>/<owner>/<repo>`",
            ),
            SourceError::InvalidSubdir => (
                "invalid Git source subdirectory",
                "set `subdir` to a path inside the repository, such as `plugins/my-plugin`",
            ),
            SourceError::InvalidPath => (
                "invalid path dependency",
                "set `path` to a path inside the manifest directory, such as `plugins/my-plugin`",
            ),
            SourceError::NonCanonical => (
                "invalid source identifier",
                "run `ks lock` to regenerate the lockfile",
            ),
        };
        Self::new(headline, ExitCode::Failure)
            .cause(error.to_string())
            .help(help)
    }
}

#[derive(Clone, Copy)]
enum GitScheme {
    Https,
    Ssh,
}

impl GitScheme {
    fn default_port(self) -> u16 {
        match self {
            Self::Https => 443,
            Self::Ssh => 22,
        }
    }
}

struct GitRemote<'a> {
    scheme: GitScheme,
    host: String,
    port: Option<u16>,
    path: &'a str,
}

impl<'a> GitRemote<'a> {
    fn parse(url: &'a str) -> Result<Self, SourceError> {
        let (scheme, host, port, path) = if let Some((scheme, rest)) = url.split_once("://") {
            let scheme = match scheme.to_ascii_lowercase().as_str() {
                "https" => GitScheme::Https,
                "ssh" => GitScheme::Ssh,
                "http" => return Err(SourceError::InsecureGitUrl),
                _ => return Err(SourceError::InvalidGitUrl),
            };
            let (authority, path) = rest.split_once('/').ok_or(SourceError::InvalidGitUrl)?;
            let authority = authority.rsplit('@').next().unwrap_or_default();
            let (host, suffix) = split_host(authority)?;
            let port = if suffix.is_empty() {
                None
            } else {
                let digits = suffix.strip_prefix(':').ok_or(SourceError::InvalidGitUrl)?;
                Some(
                    digits
                        .parse::<u16>()
                        .map_err(|_| SourceError::InvalidGitUrl)?,
                )
            };
            (scheme, host, port, path)
        } else {
            let address = match url.split_once('@') {
                Some((user, rest)) if !user.contains([':', '/', '[', ']']) => rest,
                _ => url,
            };
            let (host, suffix) = split_host(address)?;
            let path = suffix.strip_prefix(':').ok_or(SourceError::InvalidGitUrl)?;
            if has_drive_prefix(url) {
                return Err(SourceError::InvalidGitUrl);
            }
            (GitScheme::Ssh, host, None, path.trim_start_matches('/'))
        };
        Ok(Self {
            scheme,
            host: host.to_ascii_lowercase(),
            port,
            path,
        })
    }

    fn repository_path(&self) -> Cow<'a, str> {
        if self.host == "github.com" {
            Cow::Owned(self.path.to_lowercase())
        } else {
            Cow::Borrowed(self.path)
        }
    }

    fn identity(
        &self,
        path: &str,
        port: Option<u16>,
        subdir: Option<&str>,
    ) -> Result<SourceId, SourceError> {
        if path.is_empty()
            || path.contains(['\\', '?', '#'])
            || path.chars().any(|c| c.is_whitespace() || c.is_control())
            || path.split('/').any(|part| matches!(part, "." | ".."))
        {
            return Err(SourceError::InvalidGitUrl);
        }
        let scheme = match self.scheme {
            GitScheme::Ssh if !HTTPS_GIT_HOSTS.contains(&self.host.as_str()) => "ssh",
            _ => "https",
        };
        let mut id = format!("git+{scheme}://{}", self.host);
        if let Some(port) = port {
            id.push_str(&format!(":{port}"));
        }
        id.push('/');
        id.push_str(path);
        if let Some(subdir) = subdir {
            let subdir = relative_path(subdir).ok_or(SourceError::InvalidSubdir)?;
            if !subdir.is_empty() {
                id.push_str(SUBDIR);
                id.push_str(&subdir);
            }
        }
        Ok(SourceId(id))
    }
}

fn split_host(input: &str) -> Result<(&str, &str), SourceError> {
    if let Some(address) = input.strip_prefix('[') {
        let (address, suffix) = address.split_once(']').ok_or(SourceError::InvalidGitUrl)?;
        address
            .parse::<Ipv6Addr>()
            .map_err(|_| SourceError::InvalidGitUrl)?;
        return Ok((&input[..address.len() + 2], suffix));
    }
    let end = input.find(':').unwrap_or(input.len());
    let (host, suffix) = input.split_at(end);
    if host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
    {
        return Err(SourceError::InvalidGitUrl);
    }
    Ok((host, suffix))
}

fn relative_path(path: &str) -> Option<String> {
    if path.is_empty()
        || path.starts_with('/')
        || path.contains('\\')
        || path.chars().any(char::is_control)
    {
        return None;
    }
    let mut segments = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => continue,
            ".." => return None,
            _ if segments.is_empty() && has_drive_prefix(segment) => return None,
            _ => segments.push(segment),
        }
    }
    Some(segments.join("/"))
}

fn has_drive_prefix(path: &str) -> bool {
    matches!(path.as_bytes(), [letter, b':', ..] if letter.is_ascii_alphabetic())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonicalizes_git_remotes() {
        for (url, subdir, expected) in [
            (
                "https://credentials:secret@GitHub.COM:443/Owner/Repo.GIT///?token=value#ref",
                None,
                "git+https://github.com/owner/repo",
            ),
            (
                "git@GitHub.COM:Owner/Repo.git",
                None,
                "git+https://github.com/owner/repo",
            ),
            (
                "ssh://git@GitHub.COM:2222/Owner/Repo.git/",
                Some("././Skills//MySkill/"),
                "git+https://github.com:2222/owner/repo?subdir=Skills/MySkill",
            ),
            (
                "ssh://git@github.com:443/Owner/Repo",
                None,
                "git+https://github.com:443/owner/repo",
            ),
            (
                "ssh://git@GitLab.COM:22/Group/Repo",
                None,
                "git+https://gitlab.com/Group/Repo",
            ),
            (
                "git@BITBUCKET.ORG:Group/Repo",
                None,
                "git+https://bitbucket.org/Group/Repo",
            ),
            (
                "git@CODEBERG.ORG:Group/Repo",
                None,
                "git+https://codeberg.org/Group/Repo",
            ),
            (
                "git@GITLAB.MITRE.ORG:Group/Repo.git/",
                Some("./"),
                "git+ssh://gitlab.mitre.org/Group/Repo",
            ),
            (
                "ssh://user@Private.Example:2200/Group/Repo.git",
                None,
                "git+ssh://private.example:2200/Group/Repo",
            ),
            ("git@x:Group/Repo", None, "git+ssh://x/Group/Repo"),
            (
                "ssh://git@[2001:DB8::1]:2222/Group/Repo",
                None,
                "git+ssh://[2001:db8::1]:2222/Group/Repo",
            ),
            (
                "https://Private.Example:8443/Group/Repo.git.git",
                Some("./plugins/a?b#c"),
                "git+https://private.example:8443/Group/Repo.git?subdir=plugins/a?b#c",
            ),
        ] {
            let id = SourceId::parse_git(url, subdir).unwrap();
            assert_eq!(id.as_str(), expected, "{url}");
            assert_eq!(id.to_string(), expected);
            assert_eq!(expected.parse::<SourceId>().unwrap(), id);
        }
    }

    #[test]
    fn rejects_invalid_git_remotes_and_subdirectories() {
        for url in [
            "http://github.com/Owner/Repo",
            "file:///Owner/Repo",
            "https:///Owner/Repo",
            "https://example.org/",
            "https://example.org:bad/Owner/Repo",
            "https://example.org/Owner/Repo\\other",
            "https://github.com/Owner/../Repo",
            "git@example.org:/",
            "C:/Owner/Repo",
            "../Owner/Repo",
        ] {
            assert!(SourceId::parse_git(url, None).is_err(), "{url}");
        }
        for subdir in ["/skills", "a/../b", "../skills", "a\\b", "C:/skills"] {
            assert!(SourceId::parse_git("https://example.org/a/b", Some(subdir)).is_err());
        }
    }

    #[test]
    fn normalizes_relative_dependency_paths() {
        for (input, expected) in [("./plugins//a/./b/", "path+plugins/a/b"), ("./", "path+.")] {
            let id = SourceId::path(input).unwrap();
            assert_eq!(id.as_str(), expected);
            assert_eq!(expected.parse::<SourceId>().unwrap(), id);
        }
        for path in ["", "/a", "../a", "./a/../b", "a\\b", "C:/a", "./C:a"] {
            assert!(SourceId::path(path).is_err(), "{path}");
        }
    }

    #[test]
    fn rejects_noncanonical_ids() {
        for input in [
            "https://example.org/a/b",
            "path+./foo",
            "path+../outside",
            "git+ssh://github.com/a/b",
            "git+https://GitHub.com/a/b",
            "git+https://github.com/A/B",
            "git+https://user:secret@example.org/a/b",
            "git+https://example.org/a/b?ref=main",
            "git+https://example.org/a/b?subdir=./skills",
        ] {
            assert!(input.parse::<SourceId>().is_err(), "{input}");
        }
    }

    #[test]
    fn diagnostic_explains_how_to_fix_an_insecure_remote_without_echoing_credentials() {
        let error =
            SourceId::parse_git("http://user:secret@github.com/Owner/Repo", None).unwrap_err();
        let diagnostic = Diagnostic::from(error);
        assert_eq!(diagnostic.headline, "invalid Git source");
        assert_eq!(diagnostic.causes, ["plain HTTP Git URLs are unsupported"]);
        assert_eq!(
            diagnostic.help,
            ["change `http://` to `https://` in the Git URL"]
        );
    }
}
