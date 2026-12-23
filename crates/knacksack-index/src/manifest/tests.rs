use super::parse;

#[test]
fn folder_marketplace_paths_are_portable() {
    for path in [
        "/work/skills",
        "C:/work/skills",
        "./skills",
        "../skills",
        "../../team/skills",
    ] {
        let text = format!("[marketplaces]\nwork = {{ path = '{path}' }}\n");
        assert!(parse(&text).is_ok(), "{path}: {:?}", parse(&text));
    }
    for path in [
        "",
        ".",
        "skills",
        "~/skills",
        "./$SKILLS",
        "./%USERPROFILE%/skills",
        r"\\host\share",
        "//host/share",
        r"\\.\C:\skills",
        r"\\?\C:\skills",
        "C:skills",
        r".\skills",
        r"C:\work\skills",
    ] {
        let text = format!("[marketplaces]\nwork = {{ path = '{path}' }}\n");
        let error = parse(&text).unwrap_err();
        assert_eq!(
            error.problems[0].headline, "invalid marketplace folder path",
            "{path}"
        );
    }
    for text in [
        "[marketplaces.work]\npath = './skills'",
        "[marketplaces]\nwork = { path = './skills', url = 'https://example.org/marketplace.json' }",
    ] {
        assert!(parse(text).is_err());
    }
}

#[test]
fn executable_exclusions_allow_names_and_normalized_module_paths() {
    for selector in [
        "lsp:server",
        "monitor:watch",
        "module:code/mod.js",
        "setting:statusLine",
    ] {
        assert!(super::valid_without(selector), "{selector}");
    }
    for selector in [
        "lsp:",
        "monitor:a/b",
        "module:../mod.js",
        "module:./mod.js",
        "setting:bad key",
    ] {
        assert!(!super::valid_without(selector), "{selector}");
    }
}

#[test]
fn omitted_marketplaces_default_to_empty() {
    assert!(
        parse("[dependencies]\nrepo = '*'\n")
            .unwrap()
            .marketplaces
            .is_empty()
    );
}
