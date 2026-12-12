//! CLI diagnostics for index errors.

use crate::{
    ExitCode, checksum::ChecksumError, output::diagnostic::Diagnostic, registry::RegistryError,
    source::SourceError,
};

impl From<ChecksumError> for Diagnostic {
    fn from(error: ChecksumError) -> Self {
        let headline = match error {
            ChecksumError::InvalidDigest => "invalid checksum",
            _ => "cannot checksum package entries",
        };
        Self::new(headline, ExitCode::Failure).cause(error.to_string())
    }
}

impl From<SourceError> for Diagnostic {
    fn from(error: SourceError) -> Self {
        let (headline, help) = match &error {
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
                "set `subdir` to a path inside the repository, such as `plugins/my-plugin`, or omit it",
            ),
            SourceError::InvalidPath => (
                "invalid path dependency",
                "set `path` to a path inside the manifest directory, such as `plugins/my-plugin`",
            ),
            SourceError::NonCanonical(_) => (
                "invalid source identifier",
                "run `ks lock` to regenerate the lockfile",
            ),
        };
        let diagnostic = Self::new(headline, ExitCode::Failure).cause(error.to_string());
        match error {
            SourceError::NonCanonical(Some(id)) => {
                diagnostic.help(format!("use the canonical source identifier `{id}`"))
            }
            _ => diagnostic.help(help),
        }
    }
}

impl From<RegistryError> for Diagnostic {
    fn from(error: RegistryError) -> Self {
        if error.needs_update() {
            Self::new("unsupported registry format", ExitCode::Failure)
                .cause(error.to_string())
                .help("run `ks self update`")
        } else {
            Self::new("invalid registry index", ExitCode::Failure).cause(error.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        checksum::{Domain, Entry, EntryKind, checksum},
        source::SourceId,
    };

    fn entry(path: &str, kind: EntryKind, bytes: &[u8]) -> Entry {
        Entry {
            path: path.into(),
            kind,
            bytes: bytes.into(),
        }
    }

    #[test]
    fn rejects_invalid_paths_and_reports_the_cause() {
        for (path, reason) in [
            ("", "empty path"),
            ("/a", "absolute path"),
            ("C:/a", "absolute path"),
            (".", "'.' segment"),
            ("a/../b", "'..' segment"),
            ("a//b", "empty segment"),
            ("a/", "empty segment"),
            ("a\\b", "backslash"),
            (".git", "'.git' segment"),
            ("a/.git/b", "'.git' segment"),
            ("a\0b", "NUL"),
        ] {
            let error = checksum(Domain::Tree, &[entry(path, EntryKind::File, b"")]).unwrap_err();
            let message = error.to_string();
            assert!(message.contains(reason), "{path:?}: {message}");
            let diagnostic = Diagnostic::from(error);
            assert_eq!(diagnostic.code, ExitCode::Failure);
            assert_eq!(diagnostic.causes, [message]);
        }
    }

    #[test]
    fn diagnostics_explain_invalid_sources_and_suggest_canonical_forms() {
        for (error, headline, cause, help) in [
            (
                SourceId::parse_git("file:///repo", None).unwrap_err(),
                "invalid Git source",
                "expected an HTTPS, SSH or scp-style Git URL with a host and repository path",
                "set the Git URL to `https://<host>/<owner>/<repo>` or `ssh://<host>/<owner>/<repo>`",
            ),
            (
                SourceId::parse_git("https://example.org/repo", Some("./")).unwrap_err(),
                "invalid Git source subdirectory",
                "the subdirectory must be a non-empty relative path using `/` with no `..`, `?`, or `#`",
                "set `subdir` to a path inside the repository, such as `plugins/my-plugin`, or omit it",
            ),
            (
                SourceId::path("../repo").unwrap_err(),
                "invalid path dependency",
                "the dependency path must be relative and use `/` with no `..` segments",
                "set `path` to a path inside the manifest directory, such as `plugins/my-plugin`",
            ),
            (
                "https://example.org/repo".parse::<SourceId>().unwrap_err(),
                "invalid source identifier",
                "expected a canonical Git or path source identifier",
                "run `ks lock` to regenerate the lockfile",
            ),
        ] {
            let diagnostic = Diagnostic::from(error);
            assert_eq!(diagnostic.headline, headline);
            assert_eq!(diagnostic.causes, [cause]);
            assert_eq!(diagnostic.help, [help]);
        }

        for input in [
            "git+https://EXAMPLE.ORG/repo",
            "git+https://example.org/repo.git",
            "git+https://secret@example.org/repo.git",
        ] {
            let error = input.parse::<SourceId>().unwrap_err();
            let diagnostic = Diagnostic::from(error);
            assert_eq!(diagnostic.headline, "invalid source identifier");
            assert_eq!(
                diagnostic.causes,
                ["expected a canonical Git or path source identifier"]
            );
            assert_eq!(
                diagnostic.help,
                ["use the canonical source identifier `git+https://example.org/repo`"]
            );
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
