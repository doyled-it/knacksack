use std::cmp::Ordering;
use std::error::Error;
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

use semver::Version;
use sha2::{Digest, Sha256};
use ureq::Agent;
use ureq::config::Config;
use ureq::tls::{RootCerts, TlsConfig};

const BASE: &str = "https://github.com/doyled-it/knacksack/releases";
const MAX_ARCHIVE_BYTES: u64 = 256 * 1024 * 1024;

fn agent_config(base: &str) -> Config {
    let tls = TlsConfig::builder()
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    // The default config reads proxy environment variables, including NO_PROXY.
    Agent::config_builder()
        .https_only(!base.starts_with("http://"))
        .tls_config(tls)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(120)))
        .build()
}

type ReleaseResult<T> = Result<T, Box<dyn Error>>;

pub(super) struct Release {
    base: String,
    agent: Agent,
}

impl Release {
    pub(super) fn new() -> Self {
        let base = BASE.to_owned();
        #[cfg(any(test, debug_assertions))]
        let base = std::env::var("KS_RELEASE_BASE_URL").unwrap_or(base);
        let agent = agent_config(&base).into();
        Self { base, agent }
    }

    pub(super) fn latest(&self) -> ReleaseResult<Version> {
        let response = self
            .agent
            .get(format!("{}/latest", self.base.trim_end_matches('/')))
            .config()
            .max_redirects(0)
            .build()
            .call()?;
        if !response.status().is_redirection() {
            return Err(format!(
                "expected a release redirect, got HTTP {}",
                response.status()
            )
            .into());
        }
        let location = response
            .headers()
            .get("location")
            .ok_or("the release redirect has no Location header")?
            .to_str()?;
        version_from_location(location)
    }

    pub(super) fn download(&self, asset: &ReleaseAsset, path: &Path) -> ReleaseResult<()> {
        let mut sums = self.agent.get(asset.url(&self.base, "SHA256SUMS")).call()?;
        let sums = sums
            .body_mut()
            .with_config()
            .limit(64 * 1024)
            .read_to_string()?;
        let expected = checksum_for(&sums, &asset.filename)?;

        let mut response = self
            .agent
            .get(asset.url(&self.base, &asset.filename))
            .call()?;
        let mut body = response
            .body_mut()
            .with_config()
            .limit(MAX_ARCHIVE_BYTES)
            .reader();
        let mut archive = File::create_new(path)?;
        let mut checksum = Sha256::new();
        let mut buffer = [0; 32 * 1024];
        loop {
            let count = body.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            let bytes = &buffer[..count];
            checksum.update(bytes);
            archive.write_all(bytes)?;
        }
        let actual = format!("{:x}", checksum.finalize());
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(format!("checksum mismatch for {}", asset.filename).into());
        }
        Ok(())
    }
}

pub(super) struct ReleaseAsset {
    pub(super) folder: String,
    filename: String,
    version: Version,
}

impl ReleaseAsset {
    pub(super) fn for_host(version: &Version) -> Option<Self> {
        target_name(std::env::consts::OS, std::env::consts::ARCH)
            .map(|target| Self::new(version, target))
    }

    fn new(version: &Version, target: &str) -> Self {
        let folder = format!("knacksack-{version}-{target}");
        let extension = if target.ends_with("-windows-msvc") {
            "zip"
        } else {
            "tar.gz"
        };
        let filename = format!("{folder}.{extension}");
        Self {
            folder,
            filename,
            version: version.clone(),
        }
    }

    fn url(&self, base: &str, filename: &str) -> String {
        format!(
            "{}/download/v{}/{filename}",
            base.trim_end_matches('/'),
            self.version
        )
    }
}

fn target_name(os: &str, arch: &str) -> Option<&'static str> {
    match (os, arch) {
        ("macos", "aarch64") => Some("aarch64-apple-darwin"),
        ("macos", "x86_64") => Some("x86_64-apple-darwin"),
        ("linux", "aarch64") => Some("aarch64-unknown-linux-musl"),
        ("linux", "x86_64") => Some("x86_64-unknown-linux-musl"),
        ("windows", "aarch64") => Some("aarch64-pc-windows-msvc"),
        ("windows", "x86_64") => Some("x86_64-pc-windows-msvc"),
        _ => None,
    }
}

fn version_from_location(location: &str) -> ReleaseResult<Version> {
    let (_, version) = location
        .rsplit_once("/releases/tag/v")
        .ok_or("the release redirect does not point to a version tag")?;
    Ok(Version::parse(version)?)
}

pub(super) fn is_newer(current: &Version, latest: &Version) -> bool {
    latest.cmp_precedence(current) == Ordering::Greater
}

fn checksum_for<'a>(sums: &'a str, filename: &str) -> ReleaseResult<&'a str> {
    let mut hashes = sums.lines().filter_map(|line| {
        let (hash, name) = line.split_once("  ")?;
        (name == filename).then_some(hash)
    });
    let hash = hashes
        .next()
        .ok_or_else(|| format!("SHA256SUMS has no entry for {filename}"))?;
    if hashes.next().is_some() {
        return Err(format!("SHA256SUMS lists {filename} more than once").into());
    }
    if hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(format!("SHA256SUMS has an invalid SHA-256 for {filename}").into());
    }
    Ok(hash)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_agent_uses_the_platform_verifier() {
        assert!(matches!(
            agent_config(BASE).tls_config().root_certs(),
            RootCerts::PlatformVerifier
        ));
    }

    #[test]
    fn maps_all_distribution_targets() {
        for (os, arch, expected) in [
            ("macos", "aarch64", "aarch64-apple-darwin"),
            ("macos", "x86_64", "x86_64-apple-darwin"),
            ("linux", "aarch64", "aarch64-unknown-linux-musl"),
            ("linux", "x86_64", "x86_64-unknown-linux-musl"),
            ("windows", "aarch64", "aarch64-pc-windows-msvc"),
            ("windows", "x86_64", "x86_64-pc-windows-msvc"),
        ] {
            assert_eq!(target_name(os, arch), Some(expected));
        }
        assert_eq!(target_name("linux", "riscv64"), None);
    }

    #[test]
    fn names_the_archive_and_asset_urls_from_the_contract() {
        let version = Version::new(0, 2, 0);
        let unix = ReleaseAsset::new(&version, "aarch64-apple-darwin");
        assert_eq!(unix.folder, "knacksack-0.2.0-aarch64-apple-darwin");
        assert_eq!(unix.filename, "knacksack-0.2.0-aarch64-apple-darwin.tar.gz");
        assert_eq!(
            unix.url(BASE, &unix.filename),
            "https://github.com/doyled-it/knacksack/releases/download/v0.2.0/knacksack-0.2.0-aarch64-apple-darwin.tar.gz"
        );
        let windows = ReleaseAsset::new(&version, "x86_64-pc-windows-msvc");
        assert_eq!(
            windows.filename,
            "knacksack-0.2.0-x86_64-pc-windows-msvc.zip"
        );
        assert_eq!(
            windows.url(BASE, "SHA256SUMS"),
            "https://github.com/doyled-it/knacksack/releases/download/v0.2.0/SHA256SUMS"
        );
    }

    #[test]
    fn parses_only_the_version_in_a_release_tag_redirect() {
        assert_eq!(
            version_from_location("/doyled-it/knacksack/releases/tag/v2.3.4").unwrap(),
            Version::new(2, 3, 4)
        );
        assert_eq!(
            version_from_location("https://github.com/doyled-it/knacksack/releases/tag/v2.3.4")
                .unwrap(),
            Version::new(2, 3, 4)
        );
        assert!(version_from_location("/releases/latest").is_err());
        assert!(version_from_location("/releases/tag/v2.3.4/extra").is_err());
    }

    #[test]
    fn only_strictly_newer_semver_precedence_qualifies() {
        for (current, latest, expected) in [
            ("0.1.0", "0.2.0", true),
            ("0.10.0", "0.2.0", false),
            ("0.2.0", "0.2.0", false),
            ("0.2.0+local", "0.2.0+release", false),
            ("0.2.0", "0.2.0-rc.1", false),
            ("0.2.0-rc.1", "0.2.0", true),
        ] {
            assert_eq!(
                is_newer(
                    &Version::parse(current).unwrap(),
                    &Version::parse(latest).unwrap()
                ),
                expected
            );
        }
    }

    #[test]
    fn reads_only_the_named_sha256sum_and_rejects_invalid_or_ambiguous_entries() {
        let good = "0123456789abcdef".repeat(4);
        let line = format!("{good}  archive.tar.gz");
        let sums = format!("{good}  archive.tar.gz.old\r\n{line}\r\n");
        assert_eq!(checksum_for(&sums, "archive.tar.gz").unwrap(), good);
        assert!(checksum_for(&sums, "archive.zip").is_err());
        assert!(checksum_for("1234  archive.tar.gz", "archive.tar.gz").is_err());
        assert!(checksum_for(&format!("{line}\n{line}\n"), "archive.tar.gz").is_err());
    }
}
