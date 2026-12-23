use serde::Serialize;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reason {
    CommandBuiltAtRunTime,
    ProgramFromVariable,
    RunsCodeBuiltAtRunTime,
    LoadsCodeAtRunTime,
    DownloadsAndRuns,
    RunsThroughAWrapper,
    UnknownProgram,
    UnknownPackage,
    ComputedAccess,
    ReadsWholeEnvironment,
    EnvNameAtRunTime,
    EnvironmentPassedIn,
    WritesAtRunTime,
    WorkingDirectoryOutsidePackage,
    RemoteHostUnresolved,
    FileNotRead,
    LimitReached,
}

impl Reason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CommandBuiltAtRunTime => "command-built-at-run-time",
            Self::ProgramFromVariable => "program-from-variable",
            Self::RunsCodeBuiltAtRunTime => "runs-code-built-at-run-time",
            Self::LoadsCodeAtRunTime => "loads-code-at-run-time",
            Self::DownloadsAndRuns => "downloads-and-runs",
            Self::RunsThroughAWrapper => "runs-through-a-wrapper",
            Self::UnknownProgram => "unknown-program",
            Self::UnknownPackage => "unknown-package",
            Self::ComputedAccess => "computed-access",
            Self::ReadsWholeEnvironment => "reads-whole-environment",
            Self::EnvNameAtRunTime => "env-name-at-run-time",
            Self::EnvironmentPassedIn => "environment-passed-in",
            Self::WritesAtRunTime => "writes-at-run-time",
            Self::WorkingDirectoryOutsidePackage => "working-directory-outside-package",
            Self::RemoteHostUnresolved => "remote-host-unresolved",
            Self::FileNotRead => "file-not-read",
            Self::LimitReached => "limit-reached",
        }
    }
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Finding {
    pub name: String,
    pub file: String,
    pub line: usize,
}

impl Finding {
    pub(super) fn new(name: impl Into<String>, file: &str, line: usize) -> Self {
        Self {
            name: name.into(),
            file: file.into(),
            line,
        }
    }
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Unfollowed {
    pub reason: Reason,
    pub file: String,
    pub line: usize,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub struct FilesSeen {
    pub read: Vec<String>,
    pub skipped: Vec<(String, String)>,
    pub launch: Vec<Finding>,
    pub remote: Vec<Finding>,
    pub package_limit_reached: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct CodeFindings {
    pub hosts: Vec<Finding>,
    pub programs: Vec<Finding>,
    pub writes: Vec<Finding>,
    pub env: Vec<Finding>,
    pub reads: Vec<Finding>,
    pub unfollowed: Vec<Unfollowed>,
    pub mentions: Vec<Finding>,
    pub files: FilesSeen,
    pub reader_version: u32,
}

impl Default for CodeFindings {
    fn default() -> Self {
        Self {
            hosts: Vec::new(),
            programs: Vec::new(),
            writes: Vec::new(),
            env: Vec::new(),
            reads: Vec::new(),
            unfollowed: Vec::new(),
            mentions: Vec::new(),
            files: FilesSeen::default(),
            reader_version: super::READER_VERSION,
        }
    }
}

fn sort_unique<T: Ord>(items: &mut Vec<T>) {
    items.sort_unstable();
    items.dedup();
}

impl CodeFindings {
    pub(super) fn extend(&mut self, other: Self) {
        self.hosts.extend(other.hosts);
        self.programs.extend(other.programs);
        self.writes.extend(other.writes);
        self.env.extend(other.env);
        self.reads.extend(other.reads);
        self.unfollowed.extend(other.unfollowed);
        self.mentions.extend(other.mentions);
        self.files.read.extend(other.files.read);
        self.files.skipped.extend(other.files.skipped);
        self.files.launch.extend(other.files.launch);
        self.files.remote.extend(other.files.remote);
        self.files.package_limit_reached |= other.files.package_limit_reached;
    }

    /// Sort and deduplicate findings and file evidence.
    pub fn finish(&mut self) {
        for facts in [
            &mut self.hosts,
            &mut self.programs,
            &mut self.writes,
            &mut self.env,
            &mut self.reads,
            &mut self.mentions,
        ] {
            sort_unique(facts);
        }
        sort_unique(&mut self.unfollowed);
        sort_unique(&mut self.files.read);
        sort_unique(&mut self.files.skipped);
        sort_unique(&mut self.files.launch);
        sort_unique(&mut self.files.remote);
    }

    pub(super) fn uncertain(&mut self, reason: Reason, file: &str, line: usize) {
        self.unfollowed.push(Unfollowed {
            reason,
            file: file.into(),
            line,
        });
    }

    pub(super) fn read_environment(&mut self, name: &str, file: &str, line: usize) {
        if !matches!(name, "CLAUDE_PLUGIN_ROOT" | "PLUGIN_ROOT") {
            self.env.push(Finding::new(name, file, line));
        }
    }

    pub(super) fn skip(&mut self, file: &str, why: &str) {
        self.files.skipped.push((file.into(), why.into()));
        self.uncertain(Reason::FileNotRead, file, 1);
    }

    pub(super) fn package_limit(&mut self, file: &str) {
        self.files.package_limit_reached = true;
        self.uncertain(Reason::LimitReached, file, 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_package_has_a_stable_reason_name() {
        assert_eq!(Reason::UnknownPackage.as_str(), "unknown-package");
        assert_eq!(
            serde_json::to_value(Reason::UnknownPackage).unwrap(),
            "unknown-package"
        );
    }
}
