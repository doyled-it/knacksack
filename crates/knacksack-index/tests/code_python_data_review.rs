use knacksack_index::code::{Budget, CodeFindings, Reason, read_python};

fn read(source: &str) -> CodeFindings {
    read_python(source, "data.py", 1, &mut Budget::default()).findings
}

fn uncertain(got: &CodeFindings, line: usize, reason: Reason) -> bool {
    got.unfollowed
        .iter()
        .any(|item| item.line == line && item.reason == reason)
}

#[test]
fn type_subscripts_do_not_hide_computed_access_inside_the_type() {
    let got = read(
        "from typing import Optional\nimport os\nvalue: Optional[str]\nother: Optional[os.environ[key]]",
    );
    assert!(!uncertain(&got, 3, Reason::ComputedAccess), "{got:?}");
    assert!(uncertain(&got, 4, Reason::EnvNameAtRunTime), "{got:?}");
}

#[test]
fn display_interpolation_distinguishes_text_from_computed_paths_and_environment() {
    let got = read(
        r#"import os
print(f"Processed {name!r}")
open(f".ssh/{name}")
print(f"Value: {os.environ[key]}")
"#,
    );
    assert!(!uncertain(&got, 2, Reason::ComputedAccess), "{got:?}");
    assert!(uncertain(&got, 3, Reason::ComputedAccess), "{got:?}");
    assert!(uncertain(&got, 4, Reason::ComputedAccess), "{got:?}");
}

#[test]
fn literal_mapping_get_survives_data_reassignment_without_hiding_environment() {
    let got = read(
        r#"import json, os
data = {"item": "initial"}
data = json.loads(document)
print(data.get("item"))
other = json.loads(document)
other = os.environ
print(other.get(key))
"#,
    );
    assert!(!uncertain(&got, 4, Reason::ComputedAccess), "{got:?}");
    assert!(
        uncertain(&got, 7, Reason::ComputedAccess) || uncertain(&got, 7, Reason::EnvNameAtRunTime),
        "{got:?}"
    );
}

#[test]
fn static_os_flag_lookup_keeps_computed_os_attribute_lookup() {
    let got = read(
        r#"import os
flags = getattr(os, "O_NOFOLLOW", 0)
value = getattr(os, option, 0)
"#,
    );
    assert!(!uncertain(&got, 2, Reason::ComputedAccess), "{got:?}");
    assert!(uncertain(&got, 3, Reason::ComputedAccess), "{got:?}");
}

#[test]
fn static_os_capability_test_keeps_computed_environment_attribute_check() {
    let got = read(
        r#"import os
if hasattr(os, "getuid"):
    pass
if hasattr(os, option):
    pass
if hasattr(os.environ, key):
    pass
"#,
    );
    assert!(!uncertain(&got, 2, Reason::ComputedAccess), "{got:?}");
    assert!(uncertain(&got, 4, Reason::ComputedAccess), "{got:?}");
    assert!(
        uncertain(&got, 6, Reason::ComputedAccess)
            || uncertain(&got, 6, Reason::ReadsWholeEnvironment),
        "{got:?}"
    );
}
