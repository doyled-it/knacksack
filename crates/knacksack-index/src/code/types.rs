use serde::Serialize;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Answer {
    Yes,
    NoSign,
    CannotTell,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Question {
    Network,
    Writes,
    Programs,
    Secrets,
    Sensitive,
}

impl Question {
    pub const ALL: [Self; 5] = [
        Self::Network,
        Self::Writes,
        Self::Programs,
        Self::Secrets,
        Self::Sensitive,
    ];
}

pub type Answers = [Answer; 5];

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

    pub const fn affects(self, question: Question) -> bool {
        match self {
            Self::EnvNameAtRunTime | Self::EnvironmentPassedIn => {
                matches!(question, Question::Secrets)
            }
            Self::WritesAtRunTime => matches!(question, Question::Writes),
            Self::WorkingDirectoryOutsidePackage => matches!(question, Question::Sensitive),
            Self::RemoteHostUnresolved => matches!(question, Question::Network),
            Self::ReadsWholeEnvironment => false,
            Self::CommandBuiltAtRunTime
            | Self::ProgramFromVariable
            | Self::RunsCodeBuiltAtRunTime
            | Self::LoadsCodeAtRunTime
            | Self::DownloadsAndRuns
            | Self::RunsThroughAWrapper
            | Self::UnknownProgram
            | Self::UnknownPackage
            | Self::ComputedAccess
            | Self::FileNotRead
            | Self::LimitReached => true,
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
    pub answers: Answers,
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
            answers: [Answer::NoSign; 5],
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

    /// Sort and deduplicate the facts, then derive the five answers.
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
        self.answers = Question::ALL.map(|question| {
            let observed = match question {
                Question::Network => !self.hosts.is_empty(),
                Question::Writes => !self.writes.is_empty(),
                Question::Programs => !self.programs.is_empty(),
                Question::Secrets => {
                    !self.env.is_empty()
                        || self
                            .unfollowed
                            .iter()
                            .any(|item| item.reason == Reason::ReadsWholeEnvironment)
                }
                Question::Sensitive => !self.reads.is_empty(),
            };
            if observed {
                Answer::Yes
            } else if self.files.package_limit_reached
                || self
                    .unfollowed
                    .iter()
                    .any(|item| item.reason.affects(question))
            {
                Answer::CannotTell
            } else {
                Answer::NoSign
            }
        });
    }

    pub(super) fn uncertain(&mut self, reason: Reason, file: &str, line: usize) {
        self.unfollowed.push(Unfollowed {
            reason,
            file: file.into(),
            line,
        });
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
    fn unknown_package_affects_all_questions() {
        assert_eq!(Reason::UnknownPackage.as_str(), "unknown-package");
        assert_eq!(
            serde_json::to_value(Reason::UnknownPackage).unwrap(),
            "unknown-package"
        );
        assert!(
            Question::ALL
                .into_iter()
                .all(|q| Reason::UnknownPackage.affects(q))
        );
    }
}
