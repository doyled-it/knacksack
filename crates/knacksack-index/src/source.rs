//! Canonical package source identity.

use std::net::Ipv6Addr;
use std::str::FromStr;
use std::{borrow::Cow, fmt};

const HTTPS_GIT_HOSTS: &[&str] = &["github.com", "gitlab.com", "bitbucket.org", "codeberg.org"];
const SUBDIR: &str = "?subdir=";

/// A canonical Git or path identity suitable for the lockfile.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, serde::Serialize)]
#[serde(transparent)]
pub struct SourceId(String);

impl SourceId {
    /// Derive an identity from a Git fetch URL and an optional package subdirectory.
    pub fn parse_git(url: &str, subdir: Option<&str>) -> Result<Self, SourceError> {
        let url = url.split(['?', '#']).next().unwrap_or_default();
        GitRemote::parse(url)?.identity(subdir)
    }

    /// Derive an identity from a Git transport URL without stripping a query or fragment.
    pub fn parse_git_transport(url: &str) -> Result<Self, SourceError> {
        GitRemote::parse(url)?.identity(None)
    }

    /// Derive an identity from a relative dependency path.
    pub fn path(rel: &str) -> Result<Self, SourceError> {
        let path = relative_path(rel).ok_or(SourceError::InvalidPath)?;
        let path = if path.is_empty() { "." } else { &path };
        Ok(Self(format!("path+{path}")))
    }

    /// Derive a path identity for a package reached through a folder marketplace.
    pub fn marketplace_path(path: &str) -> Result<Self, SourceError> {
        let invalid = SourceError::InvalidPath;
        if path.is_empty()
            || path.starts_with("//")
            || path.contains(['\\', '~', '$', '%'])
            || path.chars().any(char::is_control)
        {
            return Err(invalid);
        }
        let (root, rest) = if let Some(rest) = path.strip_prefix('/') {
            ("/".to_owned(), rest)
        } else if has_drive_prefix(path) {
            if path.as_bytes().get(2) != Some(&b'/') {
                return Err(invalid);
            }
            (path[..3].to_ascii_uppercase(), &path[3..])
        } else {
            (String::new(), path)
        };
        let mut leading_parents = root.is_empty();
        let mut segments = Vec::new();
        for part in rest.split('/') {
            match part {
                "" | "." => continue,
                ".." if leading_parents => {}
                ".." => return Err(invalid),
                name if name.contains(':') => return Err(invalid),
                _ => leading_parents = false,
            }
            segments.push(part);
        }
        let path = if root.is_empty() && segments.is_empty() {
            ".".to_owned()
        } else {
            format!("{root}{}", segments.join("/"))
        };
        Ok(Self(format!("path+{path}")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Return the repository identity for a Git package.
    pub fn repo(&self) -> Self {
        match self.git_parts() {
            Some((repo, _)) => Self(repo.to_owned()),
            None => self.clone(),
        }
    }

    /// Return the repository-relative subdirectory for a Git package, if any.
    pub fn subdir(&self) -> Option<&str> {
        self.git_parts().map(|(_, subdir)| subdir)
    }

    fn git_parts(&self) -> Option<(&str, &str)> {
        self.0
            .starts_with("git+")
            .then(|| self.0.split_once(SUBDIR))?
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
            if path.starts_with('/')
                || path == ".."
                || path.starts_with("../")
                || has_drive_prefix(path)
            {
                Self::marketplace_path(path)?
            } else {
                Self::path(path)?
            }
        } else if let Some(git) = value.strip_prefix("git+") {
            let (url, subdir) = match git.split_once(SUBDIR) {
                Some((url, dir)) => (url, Some(dir)),
                None => (git, None),
            };
            Self::parse_git(url, subdir)?
        } else {
            return Err(SourceError::NonCanonical(None));
        };
        if id.as_str() == value {
            Ok(id)
        } else {
            Err(SourceError::NonCanonical(Some(id)))
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SourceError {
    InsecureGitUrl,
    InvalidGitUrl,
    InvalidSubdir,
    InvalidPath,
    NonCanonical(Option<SourceId>),
}

impl SourceError {
    /// Return the error headline and how to correct the source declaration.
    pub fn guidance(&self) -> (&'static str, Cow<'static, str>) {
        let (headline, help) = match self {
            Self::InsecureGitUrl => (
                "invalid Git source",
                "change `http://` to `https://` in the Git URL",
            ),
            Self::InvalidGitUrl => (
                "invalid Git source",
                "set the Git URL to `https://<host>/<owner>/<repo>` or `ssh://<host>/<owner>/<repo>`",
            ),
            Self::InvalidSubdir => (
                "invalid Git source subdirectory",
                "set `subdir` to a path inside the repository, such as `plugins/my-plugin`, or omit it",
            ),
            Self::InvalidPath => (
                "invalid path dependency",
                "set `path` to a path inside the manifest directory, such as `plugins/my-plugin`",
            ),
            Self::NonCanonical(Some(id)) => {
                return (
                    "invalid source identifier",
                    format!("use the canonical source identifier `{id}`").into(),
                );
            }
            Self::NonCanonical(None) => (
                "invalid source identifier",
                "run `ks lock` to regenerate the lockfile",
            ),
        };
        (headline, help.into())
    }
}

impl fmt::Display for SourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InsecureGitUrl => "plain HTTP Git URLs are unsupported",
            Self::InvalidGitUrl => {
                "expected an HTTPS, SSH or scp-style Git URL with a host and repository path"
            }
            Self::InvalidSubdir => {
                "the subdirectory must be a non-empty relative path using `/` with no `..`, `?`, or `#`"
            }
            Self::InvalidPath => {
                "the dependency path must be relative and use `/` with no `..` segments"
            }
            Self::NonCanonical(_) => "expected a canonical Git or path source identifier",
        })
    }
}

impl std::error::Error for SourceError {}

#[derive(Clone, Copy, PartialEq)]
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
            if authority.starts_with('-') {
                return Err(SourceError::InvalidGitUrl);
            }
            let authority = authority.rsplit('@').next().unwrap_or_default();
            let (host, suffix) = split_host(authority)?;
            let port = if suffix.is_empty() {
                None
            } else {
                let digits = suffix.strip_prefix(':').ok_or(SourceError::InvalidGitUrl)?;
                if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
                    return Err(SourceError::InvalidGitUrl);
                }
                Some(
                    digits
                        .parse::<std::num::NonZeroU16>()
                        .map_err(|_| SourceError::InvalidGitUrl)?
                        .get(),
                )
            };
            (scheme, host, port, path)
        } else {
            let address = match url.split_once('@') {
                Some((user, rest)) if !user.contains([':', '/', '[', ']']) => {
                    if user.starts_with('-') {
                        return Err(SourceError::InvalidGitUrl);
                    }
                    rest
                }
                _ => url,
            };
            let (host, suffix) = split_host(address)?;
            let path = suffix.strip_prefix(':').ok_or(SourceError::InvalidGitUrl)?;
            if has_drive_prefix(url) {
                return Err(SourceError::InvalidGitUrl);
            }
            (GitScheme::Ssh, host, None, path.trim_start_matches('/'))
        };
        let host = host.trim_end_matches('.');
        if host.is_empty() {
            return Err(SourceError::InvalidGitUrl);
        }
        Ok(Self {
            scheme,
            host: host.to_ascii_lowercase(),
            port,
            path,
        })
    }

    /// GitLab nests repositories in subgroups; the other mapped hosts use owner/repo.
    fn repo_depth_allowed(&self, segments: usize) -> bool {
        if self.host == "gitlab.com" {
            segments >= 2
        } else {
            segments == 2
        }
    }

    fn identity(&self, subdir: Option<&str>) -> Result<SourceId, SourceError> {
        let mapped = HTTPS_GIT_HOSTS.contains(&self.host.as_str());
        let mut path = self
            .path
            .split('/')
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("/");
        if self.host == "github.com" {
            path = path.to_lowercase();
        }
        // A lock identity must be unchanged when parsed as a fetch URL again.
        let path = path.trim_end_matches(".git");
        if path.is_empty()
            || path.ends_with('/')
            || (mapped && !self.repo_depth_allowed(path.split('/').count()))
            || path.contains(['\\', '?', '#'])
            || path.chars().any(|c| c.is_whitespace() || c.is_control())
            || path.split('/').any(|part| matches!(part, "." | ".."))
        {
            return Err(SourceError::InvalidGitUrl);
        }
        let mapped_ssh = mapped && self.scheme == GitScheme::Ssh;
        let scheme = if mapped_ssh || self.scheme == GitScheme::Https {
            "https"
        } else {
            "ssh"
        };
        let mut id = format!("git+{scheme}://{}", self.host);
        if let Some(port) = self
            .port
            .filter(|&port| !mapped_ssh && port != self.scheme.default_port())
        {
            id.push_str(&format!(":{port}"));
        }
        id.push('/');
        id.push_str(path);
        if let Some(subdir) = subdir {
            id.push_str(SUBDIR);
            id.push_str(&normalize_subdir(subdir)?);
        }
        Ok(SourceId(id))
    }
}

/// Normalize a package subdirectory relative to the repository root.
pub fn normalize_subdir(subdir: &str) -> Result<String, SourceError> {
    let path = normalize_subdir_or_root(subdir)?;
    if path.is_empty() {
        return Err(SourceError::InvalidSubdir);
    }
    Ok(path)
}

pub(crate) fn normalize_subdir_or_root(subdir: &str) -> Result<String, SourceError> {
    if subdir.contains(['?', '#']) {
        return Err(SourceError::InvalidSubdir);
    }
    relative_path(subdir).ok_or(SourceError::InvalidSubdir)
}

/// Remove credentials while preserving the URL shape and repository path.
pub fn public_url(url: &str) -> Cow<'_, str> {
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

// Check the tag component of a refs/tags/ reference without starting Git.
pub fn valid_git_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag != "@"
        && !tag.starts_with('-')
        && !tag.ends_with('.')
        && !tag.contains("..")
        && !tag.contains("@{")
        && !tag
            .bytes()
            .any(|b| b <= b' ' || b == 0x7f || b"~^:?*[\\".contains(&b))
        && tag
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.') && !part.ends_with(".lock"))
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
        || host.starts_with('-')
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
    fn separates_git_repository_and_package_subdirectory() {
        let url = "https://github.com/Owner/Repo.git";
        let root = SourceId::parse_git(url, None).unwrap();
        let package = SourceId::parse_git(url, Some("./skills//example")).unwrap();
        let path = SourceId::path("foo?subdir=bar").unwrap();

        assert_eq!(package.repo(), root);
        assert_eq!(package.subdir(), Some("skills/example"));
        assert_eq!(root.repo(), root);
        assert_eq!(root.subdir(), None);
        assert_eq!(path.repo(), path);
        assert_eq!(path.subdir(), None);
    }

    #[test]
    fn validates_tag_ref_components() {
        for tag in ["v1.2.3", "release/v1", "v1@stable", "日本語"] {
            assert!(valid_git_tag(tag), "{tag}");
        }
        for tag in [
            "",
            "/start",
            "end/",
            "two//parts",
            ".hidden",
            "x.lock/y",
            "v1..2",
            "v1@{",
            "@",
            "v1.",
            "-v1",
            "v1^{commit}",
            "v1:bad",
            "v1\\bad",
            "v1?bad",
            "v1[bad",
            "v1*bad",
            "v 1",
            "v1\x7f",
        ] {
            assert!(!valid_git_tag(tag), "{tag}");
        }
    }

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
                "git+https://github.com/owner/repo?subdir=Skills/MySkill",
            ),
            (
                "ssh://git@github.com:443/Owner/Repo",
                None,
                "git+https://github.com/owner/repo",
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
                "git@GIT.EXAMPLE.ORG:Group/Repo.git/",
                None,
                "git+ssh://git.example.org/Group/Repo",
            ),
            (
                "ssh://user@Private.Example:2200/Group/Repo.git",
                None,
                "git+ssh://private.example:2200/Group/Repo",
            ),
            (
                "ssh://private.example:22/Group//nested/Repo",
                None,
                "git+ssh://private.example/Group/nested/Repo",
            ),
            (
                "https://Private.Example.:443/repo",
                None,
                "git+https://private.example/repo",
            ),
            (
                "https://GitHub.COM.///Owner//Repo",
                None,
                "git+https://github.com/owner/repo",
            ),
            ("git@x:Group/Repo", None, "git+ssh://x/Group/Repo"),
            (
                "ssh://git@[2001:DB8::1]:2222/Group/Repo",
                None,
                "git+ssh://[2001:db8::1]:2222/Group/Repo",
            ),
            (
                "https://Private.Example:8443/Group/Repo.git.git",
                Some("./plugins/a//b/"),
                "git+https://private.example:8443/Group/Repo?subdir=plugins/a/b",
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
            "https://example.org:0/Owner/Repo",
            "https://example.org:+1/Owner/Repo",
            "https://github.com/Repo",
            "https://gitlab.com/Repo",
            "https://codeberg.org/Group/.git",
            "https://./repo",
            "https://example.org/Owner/Repo\\other",
            "https://github.com/Owner/../Repo",
            "git@example.org:/",
            "ssh://-host.example/repo",
            "ssh://user@-host.example/repo",
            "ssh://-user@host.example/repo",
            "https://-host.example/repo",
            "https://-user:password@host.example/repo",
            "-user@host.example:repo",
            "user@-host.example:repo",
            "C:/Owner/Repo",
            "../Owner/Repo",
        ] {
            assert!(SourceId::parse_git(url, None).is_err(), "{url}");
        }
        for subdir in [
            "/skills",
            "a/../b",
            "../skills",
            "a\\b",
            "C:/skills",
            ".",
            "./",
            "././",
            "",
            "a?b",
            "a#b",
        ] {
            assert!(SourceId::parse_git("https://example.org/a/b", Some(subdir)).is_err());
        }
    }

    #[test]
    fn gitlab_subgroups_are_accepted_and_other_mapped_hosts_stay_owner_repo() {
        assert_eq!(
            SourceId::parse_git("https://gitlab.com/Group/sub/repo.git", None)
                .unwrap()
                .as_str(),
            "git+https://gitlab.com/Group/sub/repo"
        );
        assert_eq!(
            SourceId::parse_git("git@gitlab.com:group/sub/deep/repo.git", None)
                .unwrap()
                .as_str(),
            "git+https://gitlab.com/group/sub/deep/repo"
        );
        assert!(SourceId::parse_git("https://gitlab.com/repo", None).is_err());
        for url in [
            "https://github.com/o/r/extra",
            "https://bitbucket.org/o/r/extra",
            "https://codeberg.org/o/r/extra",
        ] {
            assert!(SourceId::parse_git(url, None).is_err(), "{url}");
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
    fn parses_canonical_folder_marketplace_sources() {
        for source in [
            "path+../skills/plugins/roadmap",
            "path+../../skills",
            "path+/work/skills",
            "path+C:/work/skills",
        ] {
            assert_eq!(source.parse::<SourceId>().unwrap().as_str(), source);
            assert!(SourceId::path(source.strip_prefix("path+").unwrap()).is_err());
        }
        for source in [
            "path+c:/work/skills",
            "path+C:skills",
            "path+//host/share",
            "path+//?/C:/skills",
            "path+../skills/../other",
            "path+../skills//plugin",
            "path+/work/./skills",
            r"path+C:\work\skills",
        ] {
            assert!(source.parse::<SourceId>().is_err(), "{source}");
        }
    }

    #[test]
    fn rejects_noncanonical_ids() {
        for input in [
            "https://example.org/a/b",
            "path+./foo",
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
}
