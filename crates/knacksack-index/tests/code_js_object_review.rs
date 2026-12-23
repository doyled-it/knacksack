use knacksack_index::code::{Budget, read_js};

#[test]
fn follows_literal_url_properties_in_javascript_and_typescript() {
    for (file, source, host) in [
        (
            "script.js",
            "const c = { url: 'https://js.example.com' }; fetch(c.url);",
            "js.example.com",
        ),
        (
            "script.ts",
            "interface Cfg { url: string }\nconst c: Cfg = { url: 'https://ts01.example.com' };\nawait fetch(c.url);",
            "ts01.example.com",
        ),
        (
            "script.ts",
            "const c = { url: 'https://sat.example.com' } satisfies { url: string };\nawait fetch(c.url);",
            "sat.example.com",
        ),
    ] {
        let got = read_js(source, file, 1, &mut Budget::default()).findings;
        assert_eq!(got.hosts.len(), 1, "{source}: {got:?}");
        assert_eq!(got.hosts[0].name, host, "{source}: {got:?}");
    }
}

#[test]
fn does_not_use_a_stale_url_property_after_explicit_mutation() {
    for change in [
        "c.url = host",
        "c[key] = host",
        "delete c.url",
        "const alias = c; alias.url = host",
    ] {
        let source =
            format!("const c = {{ url: 'https://initial.example' }}; {change}; fetch(c.url);");
        let got = read_js(&source, "script.js", 1, &mut Budget::default()).findings;
        assert_eq!(got.hosts.len(), 1, "{source}: {got:?}");
        assert_eq!(
            got.hosts[0].name, "(host given at run time)",
            "{source}: {got:?}"
        );
    }
}
