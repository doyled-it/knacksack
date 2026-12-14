#![cfg(unix)]

use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

use assert_cmd::cargo::cargo_bin_cmd;
use knacksack::{
    https_marketplace::{MarketplaceUrl, prime_cache},
    lock::{Lock, LockedMarketplace},
};
use sha2::{Digest, Sha256};

const CATALOG: &str = "https://example.test/tools.json";
const PLUGIN: &str = "https://example.test/team/tool";
const BODY: &[u8] = br#"{"name":"tools","plugins":[
    {"name":"tool","source":{"source":"url","url":"https://example.test/team/tool"}}
]}"#;

fn git(directory: &Path, config: &Path) -> Command {
    let mut git = Command::new("git");
    git.env_clear()
        .env("HOME", config.parent().unwrap())
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", config)
        .current_dir(directory);
    git
}

fn bare_plugin(home: &Path, config: &Path) {
    let init = git(home, config)
        .args(["init", "--bare", "--initial-branch=main", "tool.git"])
        .output()
        .unwrap();
    assert!(
        init.status.success(),
        "{}",
        String::from_utf8_lossy(&init.stderr)
    );

    let mut import = git(&home.join("tool.git"), config)
        .args(["fast-import", "--quiet"])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    import
        .stdin
        .take()
        .unwrap()
        .write_all(
            b"commit refs/heads/main\ncommitter Fixture <fixture@example.test> 1000000000 +0000\ndata 7\nfixture\nM 100644 inline data.txt\ndata 5\ndata\n\ndone\n",
        )
        .unwrap();
    let output = import.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn resolves_a_seeded_url_marketplace_and_checks_the_lock_without_git() {
    let scratch = tempfile::tempdir().unwrap();
    let home = scratch.path().join("home");
    let project = scratch.path().join("project");
    let cache = scratch.path().join("cache");
    let config = home.join("gitconfig");
    fs::create_dir(&home).unwrap();
    fs::create_dir(&project).unwrap();
    fs::write(&config, "").unwrap();
    bare_plugin(&home, &config);

    // Git permits SSH transport. The fixture serves the repository through
    // upload-pack using only this temporary config and process environment.
    fs::write(
        &config,
        format!(
            "[ssh]\nvariant = simple\n[core]\nsshCommand = sh -c 'exec git upload-pack \"$HOME/tool.git\"'\n[url \"ssh://fixture/tool\"]\ninsteadOf = {PLUGIN}\n",
        ),
    )
    .unwrap();
    fs::write(
        project.join("ks.toml"),
        format!("[marketplaces]\nweb = {{ url = '{CATALOG}' }}\n[dependencies]\ntool = {{ marketplace = 'web' }}\n"),
    )
    .unwrap();
    let url = MarketplaceUrl::parse(CATALOG).unwrap();
    prime_cache(&cache, &url, BODY).unwrap();
    let checksum = format!("sha256:{:x}", Sha256::digest(BODY));
    let mut previous = Lock::new(Vec::new());
    previous.marketplaces.push(LockedMarketplace {
        url: CATALOG.to_owned(),
        checksum: checksum.parse().unwrap(),
    });
    let lock_path = project.join("ks.lock");
    fs::write(&lock_path, previous.write().unwrap()).unwrap();

    let command = || {
        let mut command = cargo_bin_cmd!("ks");
        command
            .env_clear()
            .env("HOME", &home)
            .env("XDG_CONFIG_HOME", &home)
            .env("GIT_CONFIG_GLOBAL", &config)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("KNACKSACK_CACHE_DIR", &cache)
            .env("KNACKSACK_STATE_DIR", scratch.path().join("state"))
            .env("KNACKSACK_CONFIG_DIR", scratch.path().join("global"))
            .env("PATH", std::env::var_os("PATH").unwrap())
            .current_dir(&project)
            .args(["lock", "--json"]);
        command
    };

    let first = command().assert().success();
    let fields: serde_json::Value = serde_json::from_slice(&first.get_output().stdout).unwrap();
    assert_eq!(fields["written"], true);
    let bytes = fs::read_to_string(&lock_path).unwrap();
    let lock = Lock::parse(&bytes).unwrap();
    assert_eq!(lock.marketplaces, previous.marketplaces);
    assert_eq!(lock.packages.len(), 1);
    assert_eq!(
        lock.packages[0].source.as_str(),
        "git+https://example.test/team/tool"
    );

    let checked = command()
        .env("PATH", scratch.path())
        .arg("--locked")
        .assert()
        .success();
    let fields: serde_json::Value = serde_json::from_slice(&checked.get_output().stdout).unwrap();
    assert_eq!(fields["written"], false);
    assert_eq!(fs::read_to_string(&lock_path).unwrap(), bytes);
}
