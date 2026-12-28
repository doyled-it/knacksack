use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fmt::Write;
use std::path::{Path, PathBuf};

use super::policy::Policy;

/// Absolute path to the macOS Seatbelt launcher.
pub const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

const MACH_SERVICES: &[&str] = &[
    "com.apple.system.opendirectoryd.libinfo",
    "com.apple.logd",
    "com.apple.system.notification_center",
    "com.apple.trustd.agent",
    "com.apple.SecurityServer",
];
const READ_DEVICES: &[&str] = &["/dev/null", "/dev/zero", "/dev/urandom"];
const WRITE_DEVICES: &[&str] = &["/dev/null", "/dev/dtracehelper"];

/// A Seatbelt profile and its external path parameters.
#[derive(Debug, Eq, PartialEq)]
pub struct Profile {
    /// SBPL text passed to the launcher.
    pub text: String,
    /// Ordered name and value pairs passed separately from the profile.
    pub params: Vec<(String, String)>,
}

/// Build a deny-by-default Seatbelt profile for the policy and optional proxy.
pub fn profile(policy: &Policy, proxy_port: Option<u16>) -> Profile {
    let mut profile = Profile {
        text: "(version 1)\n(deny default)\n".to_owned(),
        params: Vec::new(),
    };
    for (index, path) in policy.exec.iter().enumerate() {
        profile.add_rule("process-exec", "literal", format!("X{index}"), path);
    }
    profile.text.push_str(concat!(
        "(allow process-fork)\n",
        "(allow signal (target self))\n",
        "(allow sysctl-read)\n",
        "(allow mach-lookup",
    ));
    for service in MACH_SERVICES {
        write!(profile.text, "\n  (global-name \"{service}\")").unwrap();
    }
    profile
        .text
        .push_str(")\n(allow ipc-posix-shm-read-data)\n");

    for (index, path) in policy.read.iter().enumerate() {
        profile.add_rule("file-read*", "subpath", format!("R{index}"), path);
    }
    for (index, path) in (policy.read.len()..).zip(READ_DEVICES) {
        profile.add_rule(
            "file-read*",
            "literal",
            format!("R{index}"),
            Path::new(path),
        );
    }
    for (index, path) in policy.read_files.iter().enumerate() {
        profile.add_rule("file-read*", "literal", format!("F{index}"), path);
    }
    for (index, path) in policy.write.iter().enumerate() {
        profile.add_rule("file-write*", "subpath", format!("W{index}"), path);
    }
    for (index, path) in (policy.write.len()..).zip(WRITE_DEVICES) {
        profile.add_rule(
            "file-write*",
            "literal",
            format!("W{index}"),
            Path::new(path),
        );
    }
    // Apple's Bash 3.2 (including /bin/sh) ignores TMPDIR for here-documents.
    profile.text.push_str(concat!(
        // Bash checks stat and access(W_OK) on the directory before using it.
        "(allow file-read-metadata file-write-data ",
        "(require-all (vnode-type DIRECTORY) (literal \"/private/tmp\")))\n",
        "(allow file-read* file-write-create file-write-data file-write-unlink ",
        "(regex #\"^/private/tmp/sh-thd-[0-9]+$\"))\n",
    ));
    // dyld reads root data, and callers can walk the aliases of canonical paths.
    profile.text.push_str(concat!(
        "(allow file-read-data (literal \"/\"))\n",
        "(allow file-read-metadata (literal \"/tmp\"))\n",
        "(allow file-read-metadata (literal \"/var\"))\n",
    ));
    // Darwin getcwd and libxcrun open directory vnodes for paths they need.
    // Their children still need their own grants.
    if !policy.read_directories.is_empty() {
        profile
            .text
            .push_str("(with-filter (vnode-type DIRECTORY)\n");
        for (index, path) in policy.read_directories.iter().enumerate() {
            profile.add_rule("file-read-data", "literal", format!("C{index}"), path);
        }
        profile.text.push_str(")\n");
    }
    // The read rules already include metadata within their own paths.
    for (index, path) in metadata_ancestors(policy).into_iter().enumerate() {
        profile.add_rule("file-read-metadata", "literal", format!("M{index}"), path);
    }
    if let Some(port) = proxy_port {
        writeln!(
            profile.text,
            "(allow network-outbound (remote ip \"localhost:{port}\"))"
        )
        .unwrap();
    } else {
        profile.text.push_str("(deny network*)\n");
    }
    profile
}

fn metadata_ancestors(policy: &Policy) -> BTreeSet<&Path> {
    policy
        .read
        .iter()
        .chain(&policy.read_files)
        .chain(&policy.write)
        .chain(&policy.exec)
        .map(PathBuf::as_path)
        .chain(READ_DEVICES.iter().chain(WRITE_DEVICES).map(Path::new))
        .flat_map(|path| path.ancestors().skip(1))
        .chain(
            policy
                .read_directories
                .iter()
                .flat_map(|path| path.ancestors()),
        )
        .collect()
}

impl Profile {
    fn add_rule(&mut self, operation: &str, filter: &str, parameter: String, path: &Path) {
        // Omit paths SBPL cannot represent so conversion never grants a different path.
        let Some(path) = path.to_str() else {
            return;
        };
        writeln!(
            self.text,
            "(allow {operation} ({filter} (param \"{parameter}\")))"
        )
        .unwrap();
        self.params.push((parameter, path.to_owned()));
    }
}

/// Build arguments for the Seatbelt launcher, preserving the original argv.
pub fn sandbox_exec_args(profile: &Profile, argv: &[OsString]) -> Vec<OsString> {
    let mut args = Vec::with_capacity(2 * profile.params.len() + 2 + argv.len());
    for (name, value) in &profile.params {
        args.push("-D".into());
        args.push(format!("{name}={value}").into());
    }
    args.push("-p".into());
    args.push(profile.text.as_str().into());
    args.extend_from_slice(argv);
    args
}
