use std::{fs, path::Path};

use assert_cmd::{Command, cargo::cargo_bin_cmd};
use predicates::str::contains;
use tempfile::tempdir;

fn new(root: &Path) -> Command {
    let mut command = cargo_bin_cmd!("ks");
    command
        .env_clear()
        .env("HOME", root)
        .current_dir(root)
        .arg("new");
    #[cfg(windows)]
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", system_root);
    }
    command
}

#[test]
fn creates_a_skill_in_the_named_child() {
    let dir = tempdir().unwrap();
    new(dir.path())
        .args(["--skill", "sample"])
        .assert()
        .success()
        .stderr(contains("Created skill `sample` in 2 files"))
        .stderr(contains("next: cd sample"));
    let root = dir.path().join("sample");
    let manifest =
        knacksack::manifest::parse(&fs::read_to_string(root.join("ks.toml")).unwrap()).unwrap();
    assert_eq!(manifest.package.unwrap().name, "sample");
    assert_eq!(
        knacksack::author::read_skill(&root.join("SKILL.md"))
            .unwrap()
            .name,
        "sample"
    );
}

#[test]
fn uses_the_current_folder_name_when_omitted() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("sample");
    fs::create_dir(&root).unwrap();
    new(&root)
        .arg("--plugin")
        .assert()
        .success()
        .stderr(contains("Created plugin `sample` in 4 files"))
        .stderr(contains("next: run ks check"));
    assert!(root.join("skills/sample/SKILL.md").is_file());
    for path in [".claude-plugin/plugin.json", ".codex-plugin/plugin.json"] {
        let doc: serde_json::Value =
            serde_json::from_slice(&fs::read(root.join(path)).unwrap()).unwrap();
        assert_eq!(doc["name"], "sample");
    }
}

#[test]
fn creates_a_marketplace_the_builder_already_considers_current() {
    let dir = tempdir().unwrap();
    new(dir.path())
        .args(["--marketplace", "sample"])
        .assert()
        .success()
        .stderr(contains("Created marketplace `sample` in 3 files"));
    let root = dir.path().join("sample");
    assert!(root.join("plugins").is_dir());
    assert!(
        knacksack::author::build::prepare(&root)
            .unwrap_or_else(|error| panic!("{}", error.headline))
            .iter()
            .all(|file| file.generation() == knacksack::author::Generation::Unchanged)
    );
}

#[test]
fn refuses_nonempty_destinations_and_lists_their_entries() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("sample");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("SKILL.md"), "keep me").unwrap();
    fs::write(root.join("notes.md"), "keep me too").unwrap();

    for (cwd, args) in [
        (root.as_path(), &["--skill"][..]),
        (dir.path(), &["--skill", "sample"][..]),
    ] {
        new(cwd)
            .args(args)
            .assert()
            .code(1)
            .stderr(contains("SKILL.md"))
            .stderr(contains("notes.md"));
    }
    assert_eq!(
        fs::read_to_string(root.join("SKILL.md")).unwrap(),
        "keep me"
    );
    assert!(!root.join("ks.toml").exists());
}

#[test]
fn refuses_names_outside_the_package_name_rule() {
    let dir = tempdir().unwrap();
    for name in ["../sample", "Bad", ""] {
        new(dir.path())
            .args(["--skill", name])
            .assert()
            .code(1)
            .stderr(contains("invalid package name"));
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

fn ks(root: &Path, args: &[&str]) -> Command {
    let mut command = cargo_bin_cmd!("ks");
    command.env_clear().current_dir(root).args(args);
    #[cfg(windows)]
    if let Some(system_root) = std::env::var_os("SystemRoot") {
        command.env("SystemRoot", system_root);
    }
    command
}

#[test]
fn adds_a_plugin_to_the_marketplace_and_leaves_the_build_for_later() {
    let dir = tempdir().unwrap();
    new(dir.path())
        .args(["--marketplace", "shop"])
        .assert()
        .success();
    let root = dir.path().join("shop");
    let path = root.join(".claude-plugin/marketplace.json");
    let generated = fs::read(&path).unwrap();

    new(&root)
        .args(["--plugin", "hello"])
        .assert()
        .success()
        .stderr(contains("next: run ks marketplace build"));
    assert!(root.join("plugins/hello/ks.toml").is_file());
    assert_eq!(fs::read(&path).unwrap(), generated);
    ks(&root, &["marketplace", "build"]).assert().success();
    ks(&root, &["check"])
        .assert()
        .success()
        .stderr(contains("Checked 1 marketplace and 1 plugin in "));
}

#[test]
fn extends_the_shared_parent_and_preserves_crlf_comments_and_order() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let before = "# Keep this\r\n[marketplace]\r\nowner = 'Example' # Owner\r\nname = 'shop'\r\n\r\n[[marketplace.plugin]]\r\npath = './packages/tools/' # Existing plugin\r\n";
    fs::write(root.join("ks.toml"), before).unwrap();
    fs::create_dir(root.join("packages")).unwrap();
    new(&root.join("packages"))
        .args(["--plugin", "tools"])
        .assert()
        .success();
    let output = new(root)
        .args(["--plugin", "hello", "--json"])
        .assert()
        .success()
        .stderr("");
    let document: serde_json::Value = serde_json::from_slice(&output.get_output().stdout).unwrap();
    assert_eq!(document["next"], "run ks marketplace build");
    assert!(root.join("packages/hello/ks.toml").is_file());
    let after = fs::read_to_string(root.join("ks.toml")).unwrap();
    assert!(after.starts_with(before));
    assert!(after.ends_with("[[marketplace.plugin]]\r\npath = \"packages/hello\"\r\n"));
    assert!(!after.replace("\r\n", "").contains('\n'));
}

#[test]
fn falls_back_to_plugins_when_listed_parents_differ() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("ks.toml"),
        "[marketplace]\nname = 'shop'\nowner = 'Example'\n[[marketplace.plugin]]\npath = 'tools/one'\n[[marketplace.plugin]]\npath = 'packages/two'\n",
    )
    .unwrap();
    for (parent, name) in [("tools", "one"), ("packages", "two")] {
        fs::create_dir(root.join(parent)).unwrap();
        new(&root.join(parent))
            .args(["--plugin", name])
            .assert()
            .success();
    }
    new(root).args(["--plugin", "hello"]).assert().success();
    assert!(root.join("plugins/hello/ks.toml").is_file());
}

#[test]
fn refuses_conflicting_marketplace_scaffolds_without_editing_the_manifest() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::create_dir_all(root.join("plugins/taken")).unwrap();
    fs::write(
        root.join("plugins/taken/ks.toml"),
        "[package]\nname = 'hello'\nversion = '0.1.0'\n",
    )
    .unwrap();
    fs::create_dir(root.join("plugins/occupied")).unwrap();
    let before = "[marketplace]\nname = 'shop'\nowner = 'Example'\n[[marketplace.plugin]]\npath = 'plugins/taken'\n[[marketplace.plugin]]\npath = 'plugins/reserved'\n";
    fs::write(root.join("ks.toml"), before).unwrap();
    for (name, message) in [
        ("taken", "already listed"),
        ("hello", "already listed"),
        ("reserved", "already listed"),
        ("occupied", "destination already exists"),
        ("Bad", "invalid package name"),
    ] {
        new(root)
            .args(["--plugin", name])
            .assert()
            .code(1)
            .stderr(contains(message))
            .stderr(contains("help:"));
        assert_eq!(fs::read_to_string(root.join("ks.toml")).unwrap(), before);
    }
    assert!(!root.join("plugins/hello").exists());
    assert!(!root.join("plugins/reserved").exists());
    new(root)
        .args(["--marketplace", "nested"])
        .assert()
        .code(1)
        .stderr(contains("inside a marketplace"));
    new(&root.join("plugins"))
        .args(["--marketplace", "nested"])
        .assert()
        .code(1)
        .stderr(contains("inside a marketplace"));
    assert!(!root.join("nested").exists());
    new(root).args(["--skill", "sample"]).assert().success();
    assert!(root.join("sample/ks.toml").is_file());
}

#[test]
fn failed_marketplace_manifest_edit_removes_scaffold_and_new_parent() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let before = "[marketplace]\r\nname = 'shop'\nowner = 'Example'\r\n";
    fs::write(root.join("ks.toml"), before).unwrap();
    new(root)
        .args(["--plugin", "hello"])
        .assert()
        .code(1)
        .stderr(contains("mixes line endings"));
    assert_eq!(fs::read_to_string(root.join("ks.toml")).unwrap(), before);
    assert!(!root.join("plugins").exists());
}

#[test]
fn adds_a_skill_to_a_plugin_and_allows_a_standalone_package() {
    let dir = tempdir().unwrap();
    new(dir.path())
        .args(["--plugin", "sample"])
        .assert()
        .success();
    let root = dir.path().join("sample");
    new(&root)
        .args(["--skill", "extra"])
        .assert()
        .success()
        .stderr(contains("Created skill `extra` in 1 file\n"))
        .stderr(contains("next: run ks check"));
    let skill = root.join("skills/extra");
    assert!(!skill.join("ks.toml").exists());
    assert!(!root.join("extra").exists());
    ks(&root, &["check"]).assert().success();

    new(&root)
        .args(["--skill", "extra"])
        .assert()
        .code(1)
        .stderr(contains("destination already exists"));
    new(&root)
        .arg("--skill")
        .assert()
        .code(1)
        .stderr(contains("help: give the skill a name"));
    new(&root)
        .args(["--skill", "--standalone", "extra"])
        .assert()
        .success();
    assert!(root.join("extra/ks.toml").is_file());
    assert_eq!(
        fs::read(skill.join("SKILL.md")).unwrap(),
        fs::read(root.join("extra/SKILL.md")).unwrap()
    );
    for kind in ["--plugin", "--marketplace"] {
        new(&root).args([kind, "--standalone"]).assert().code(2);
    }
}

#[test]
fn adds_a_skill_to_a_plugin_detected_without_a_skills_directory() {
    let dir = tempdir().unwrap();
    fs::create_dir(dir.path().join("commands")).unwrap();
    new(dir.path())
        .args(["--skill", "extra"])
        .assert()
        .success();
    assert!(dir.path().join("skills/extra/SKILL.md").is_file());
}

#[test]
fn adds_a_plugin_to_a_marketplace_with_an_inline_plugin_array() {
    for declaration in [
        "[marketplace]\nname = 'shop'\nowner = 'Example'\nplugin = [] # keep\n",
        "marketplace = {name = 'shop', owner = 'Example'} # keep\n",
        "marketplace = {name = 'shop', owner = 'Example', plugin = []} # keep\n",
    ] {
        let dir = tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("ks.toml"), declaration).unwrap();
        new(root).args(["--plugin", "hello"]).assert().success();
        assert!(root.join("plugins/hello/ks.toml").is_file());
        let text = fs::read_to_string(root.join("ks.toml")).unwrap();
        let marketplace = knacksack::manifest::parse(&text)
            .unwrap()
            .marketplace
            .unwrap();
        assert_eq!(
            marketplace.plugin[0],
            knacksack::manifest::MarketplacePlugin::Local {
                path: "plugins/hello".into()
            }
        );
        assert!(text.ends_with(" # keep\n"));
        new(root).args(["--plugin", "more"]).assert().success();
    }
}

#[test]
fn an_abandoned_marketplace_lock_does_not_prevent_scaffolding() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("ks.toml"),
        "[marketplace]\nname = 'shop'\nowner = 'Example'\n",
    )
    .unwrap();
    fs::write(root.join(".ks-new.lock"), "").unwrap();
    new(root).args(["--plugin", "hello"]).assert().success();
    assert!(root.join("plugins/hello/ks.toml").is_file());
}

#[test]
fn marketplace_checks_manifest_writability_before_the_destination() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let manifest = root.join("ks.toml");
    fs::write(
        &manifest,
        "[marketplace]\nname = 'shop'\nowner = 'Example'\n",
    )
    .unwrap();
    fs::create_dir_all(root.join("plugins/hello")).unwrap();
    let mut readonly = fs::metadata(&manifest).unwrap().permissions();
    let original = readonly.clone();
    readonly.set_readonly(true);
    fs::set_permissions(&manifest, readonly).unwrap();
    let output = new(root).args(["--plugin", "hello"]).assert();
    fs::set_permissions(&manifest, original).unwrap();
    output
        .code(1)
        .stderr(contains("cannot edit ks.toml"))
        .stderr(contains("cause: `ks.toml`"))
        .stderr(contains("writable"));
}

#[cfg(unix)]
#[test]
fn refuses_a_symlinked_marketplace_manifest_before_the_destination() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("source.toml"),
        "[marketplace]\nname = 'shop'\nowner = 'Example'\n",
    )
    .unwrap();
    std::os::unix::fs::symlink("source.toml", root.join("ks.toml")).unwrap();
    fs::create_dir_all(root.join("plugins/hello")).unwrap();
    new(root)
        .args(["--plugin", "hello"])
        .assert()
        .code(1)
        .stderr(contains("cause: `ks.toml`"))
        .stderr(contains("regular file"));
}

#[test]
fn existing_unlisted_plugin_diagnostic_uses_marketplace_relative_path() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("ks.toml"),
        "[marketplace]\nname = 'shop'\nowner = 'Example'\n",
    )
    .unwrap();
    fs::create_dir_all(root.join("plugins/hello")).unwrap();
    let result = new(root)
        .args(["--plugin", "hello", "--json"])
        .assert()
        .code(1);
    let document: serde_json::Value = serde_json::from_slice(&result.get_output().stdout).unwrap();
    assert_eq!(document["error"]["cause"][0], "`plugins/hello`");
    assert!(
        document["error"]["help"][0]
            .as_str()
            .unwrap()
            .contains("[[marketplace.plugin]]")
    );
}

#[test]
fn appends_to_a_multiline_inline_plugin_array_without_moving_comments() {
    for comma in ["", ","] {
        let dir = tempdir().unwrap();
        let root = dir.path();
        let prefix = "[marketplace]\nname = 'shop'\nowner = 'Example'\nplugin = [\n";
        let before = format!(
            "{prefix}  {{ path = 'packages/first' }}{comma} # first\n  # closing comment\n] # end\n"
        );
        fs::write(root.join("ks.toml"), before).unwrap();
        new(root).args(["--plugin", "hello"]).assert().success();
        assert_eq!(
            fs::read_to_string(root.join("ks.toml")).unwrap(),
            format!(
                "{prefix}  {{ path = 'packages/first' }}, # first\n  # closing comment\n  {{ path = \"packages/hello\" }},\n] # end\n"
            ),
        );
    }
}

#[test]
fn appends_a_plugin_field_to_an_inline_marketplace_without_extra_space() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("ks.toml"),
        "marketplace = { name = 'shop', owner = 'Example' } # keep\n",
    )
    .unwrap();
    new(root).args(["--plugin", "hello"]).assert().success();
    assert_eq!(
        fs::read_to_string(root.join("ks.toml")).unwrap(),
        "marketplace = { name = 'shop', owner = 'Example', plugin = [{ path = \"plugins/hello\" }] } # keep\n"
    );
}

#[test]
fn marketplace_lock_distinguishes_contention_from_open_failures() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("ks.toml"),
        "[marketplace]\nname = 'shop'\nowner = 'Example'\n",
    )
    .unwrap();
    let path = root.join(".ks-new.lock");
    fs::create_dir(&path).unwrap();
    new(root)
        .args(["--plugin", "hello", "--json"])
        .env("COLUMNS", "100")
        .assert()
        .code(1)
        .stderr(contains("cannot open the marketplace scaffold lock"))
        .stderr(contains("cause: `.ks-new.lock`"))
        .stdout(contains("remove `.ks-new.lock`"));
    fs::remove_dir(&path).unwrap();
    let held = fs::File::create(&path).unwrap();
    held.try_lock().unwrap();
    new(root)
        .args(["--plugin", "hello", "--json"])
        .env("COLUMNS", "100")
        .assert()
        .code(1)
        .stderr(contains("marketplace scaffold lock is held"))
        .stderr(contains("cause: `.ks-new.lock`"))
        .stdout(contains("remove `.ks-new.lock`"));
    held.unlock().unwrap();
    drop(held);
    new(root).args(["--plugin", "hello"]).assert().success();
}

#[test]
fn scaffold_keeps_the_remote_entry_and_refuses_a_name_collision() {
    let root = tempdir().unwrap();
    let manifest = root.path().join("ks.toml");
    let text = "[marketplace]\nname = 'shop'\nowner = 'Example'\n\n[[marketplace.plugin]]\nname = 'remote'\ngit = 'https://example.org/tools'\nunpinned = true # keep\n";
    fs::write(&manifest, text).unwrap();
    new(root.path())
        .args(["--plugin", "remote"])
        .assert()
        .code(1)
        .stderr(contains("already listed"))
        .stderr(contains("remote"));
    assert_eq!(fs::read_to_string(&manifest).unwrap(), text);
    assert!(!root.path().join("plugins/remote").exists());
    new(root.path())
        .args(["--plugin", "local"])
        .assert()
        .success();
    let updated = fs::read_to_string(&manifest).unwrap();
    assert!(updated.starts_with(text));
    assert!(updated.contains("path = \"plugins/local\""));
}
