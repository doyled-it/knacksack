//! Sandbox status in human-readable output.

use std::io::{self, Write};

use crate::sandbox::part::{PartMode, Reason, State};
use crate::{agents::Agent, sandbox::part::States};

use super::{powers::DECLARED_NOTE, sanitize, theme::Theme, width::wrap};

pub(crate) fn wording(state: &State, address: Option<&str>) -> Vec<String> {
    let text = match state.reason {
        Some(Reason::LinuxHostAllowlist | Reason::LinuxTcpUnavailable) | None => match state.mode {
            PartMode::HelperOnly => {
                let mut lines = vec!["ks limits only the header helper command.".into()];
                let destination = "The agent reaches the server itself.";
                lines.push(match address.and_then(display_address) {
                    Some(address) => {
                        format!("{destination} ks only shows its address: `{address}`")
                    }
                    None => destination.into(),
                });
                return lines;
            }
            PartMode::Enforced => return vec!["ks holds it to this on this computer.".into()],
            PartMode::Partial => {
                let mut lines = vec![
                    "ks limits file access and which programs start directly on this computer."
                        .into(),
                ];
                for (token, line) in [
                    ("udp", "UDP is not limited on this system."),
                    (
                        "unix_sockets",
                        "Pathname Unix sockets are not limited on this system.",
                    ),
                    ("truncate", "This kernel cannot limit file truncation."),
                    (
                        "exec_ceiling",
                        "Programs that run code can start other programs within the same sandbox.",
                    ),
                ] {
                    if state.not_enforced.contains(&token) {
                        lines.push(line.into());
                    }
                }
                lines.insert(
                    1,
                    if state.not_enforced.contains(&"net") {
                        "It cannot limit TCP connections here.".into()
                    } else {
                        "It blocks TCP connections.".into()
                    },
                );
                return lines;
            }
            _ => DECLARED_NOTE,
        },
        Some(Reason::NoLandlock) => {
            "This Linux kernel has no Landlock, so the part runs without ks sandbox limits."
        }
        Some(Reason::WrappedWithoutLandlock) => {
            "This Linux kernel has no Landlock. The installed sandbox launcher cannot start this part."
        }
        Some(Reason::WrappedWithoutSeatbelt) => {
            "This Mac has no sandbox-exec. The installed sandbox launcher cannot start this part."
        }
        Some(Reason::NoSeatbelt | Reason::UnsupportedPlatform) => DECLARED_NOTE,
        Some(Reason::Disabled) => "You turned the sandbox off, so nothing enforces this.",
        Some(Reason::ProbeFailed) => {
            "Sandboxing is off for this run because the launch probe could not start a sandboxed command."
        }
        Some(Reason::NoTable) => {
            "Not declared. The publisher does not say, and ks does not limit it."
        }
        Some(Reason::AgentLaunch) => {
            if let Some(address) = address.and_then(display_address) {
                return vec![format!(
                    "Reached by the agent itself. ks can only show the address: `{}`",
                    address
                )];
            }
            "Declared only. ks cannot sandbox this kind of part yet."
        }
        Some(Reason::AgentDoesNotRun) => {
            "Declared only. The targeted agent does not run this part in this scope."
        }
        Some(Reason::UserConfigInEncodedCommand) => {
            "Declared only. The agent needs to substitute user configuration in the shell command."
        }
        Some(Reason::CommandFormUnavailable) => {
            "Declared only. ks needs the command definition to determine sandbox support."
        }
        Some(Reason::InstalledUnwrapped) => {
            "Declared only. The installed command does not use the sandbox launcher."
        }
    };
    vec![text.into()]
}

fn display_address(address: &str) -> Option<String> {
    let (scheme, tail) = address.split_once("://")?;
    if !matches!(scheme, "http" | "https") {
        return None;
    }
    let tail = tail.split(['?', '#']).next()?;
    let (authority, path) = tail.split_once('/').unwrap_or((tail, ""));
    let host = authority
        .rsplit('@')
        .next()
        .filter(|host| !host.is_empty())?;
    let suffix = if path.is_empty() { "" } else { "/" };
    Some(sanitize::entry(&format!("{scheme}://{host}{suffix}{path}")))
}

pub(crate) fn write_states(
    out: &mut impl Write,
    theme: &Theme,
    indent: &str,
    states: &States,
    address: Option<&str>,
) -> io::Result<()> {
    let Some(first) = states.0.values().next() else {
        return Ok(());
    };
    if states.0.values().all(|state| state == first) {
        return write(out, theme, indent, first, address);
    }
    for agent in [Agent::Claude, Agent::Codex] {
        if let Some(state) = states.0.get(agent.as_str()) {
            writeln!(out, "{indent}On {}", agent.display_name())?;
            write(out, theme, &format!("{indent}  "), state, address)?;
        }
    }
    Ok(())
}

pub(crate) fn write(
    out: &mut impl Write,
    theme: &Theme,
    indent: &str,
    state: &State,
    address: Option<&str>,
) -> io::Result<()> {
    for line in wording(state, address) {
        for row in wrap(&line, theme.width, indent, indent) {
            if state.mode == PartMode::Unsandboxed
                && let Some(rest) = row
                    .strip_prefix(indent)
                    .and_then(|row| row.strip_prefix("Not declared"))
            {
                writeln!(
                    out,
                    "{indent}{}{rest}",
                    theme.paint(Theme::undeclared(), "Not declared")
                )?;
            } else {
                writeln!(out, "{row}")?;
            }
        }
    }
    Ok(())
}
