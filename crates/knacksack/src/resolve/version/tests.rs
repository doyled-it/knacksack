use super::{
    V, candidate_allowed, parse_tag, prerelease_cores, range_for_candidates, range_of, singleton,
};
use crate::git::Commit;
use semver::{Prerelease, Version, VersionReq};

fn tagged(text: &str) -> V {
    V::Tagged(text.parse().unwrap())
}

fn fixed(text: &str) -> V {
    V::Fixed((&text.parse::<Commit>().unwrap()).into())
}

#[test]
fn solver_versions_order_and_display() {
    let release = tagged("1.2.3");
    let with_build = tagged("1.2.3+build");
    let first = fixed("abcdef1234567890abcdef1234567890abcdef12");
    let second = fixed("abcdef2234567890abcdef1234567890abcdef12");
    assert!(tagged("1.2.3-rc.1") < release);
    assert!(release < with_build);
    assert!(with_build < first);
    assert!(first < second);
    assert_eq!(release.to_string(), "1.2.3");
    assert_eq!(first.to_string(), "commit abcdef1");
    assert_eq!(first, fixed("ABCDEF1234567890ABCDEF1234567890ABCDEF12"));
    let pin = singleton(first.clone());
    assert!(pin.contains(&first));
    assert!(!pin.contains(&second));
    assert!(!pin.contains(&release));
}

#[test]
fn parses_supported_tag_names() {
    for (tag, package, expected) in [
        ("1.2.3", None, Some("1.2.3")),
        ("v1.2.3", Some("tool"), Some("1.2.3")),
        ("tool--v1.2.3", Some("tool"), Some("1.2.3")),
        ("tool--v1.2.3-rc.1", Some("tool"), Some("1.2.3-rc.1")),
        ("tool--v1.2.3", None, None),
        ("other--v1.2.3", Some("tool"), None),
        ("tool--1.2.3", Some("tool"), None),
        ("V1.2.3", None, None),
        ("1.2", None, None),
        ("v1.2.3+build", None, None),
        ("tool--v1.2.3+build", Some("tool"), None),
        (" v1.2.3", None, None),
    ] {
        assert_eq!(
            parse_tag(tag, package),
            expected.map(|v| v.parse().unwrap()),
            "{tag} for {package:?}"
        );
    }
}

#[test]
fn stable_comparator_boundaries() {
    for (req, yes, no) in [
        ("^0.0.3", "0.0.3", "0.0.4"),
        ("^0.2", "0.2.9", "0.3.0"),
        ("^0", "0.9.8", "1.0.0"),
        ("^0.0", "0.0.9", "0.1.0"),
        ("~0.2.3", "0.2.9", "0.2.2"),
        ("~1", "1.9.9", "2.0.0"),
        (">=1, <3", "1.0.0", "3.0.0"),
        (">1.2.3", "1.2.4", "1.2.3+build"),
        ("<=1.2.3", "1.2.3+build", "1.2.4"),
        ("=1.2.3", "1.2.3+build", "1.2.4"),
        ("=1", "1.8.9", "2.0.0"),
        ("1.2.*", "1.2.9", "1.3.0"),
        (
            ">1.2.18446744073709551615",
            "1.3.0",
            "1.2.18446744073709551615",
        ),
        (
            "=18446744073709551615.18446744073709551615.18446744073709551615",
            "18446744073709551615.18446744073709551615.18446744073709551615+build",
            "18446744073709551615.18446744073709551615.18446744073709551614",
        ),
    ] {
        let set = range_of(&req.parse().unwrap());
        assert!(set.contains(&tagged(yes)), "{req} must accept {yes}");
        assert!(!set.contains(&tagged(no)), "{req} must reject {no}");
    }
}

#[test]
fn prerelease_membership_and_fixed_versions() {
    let candidates: Vec<Version> = [
        "1.0.0-rc",
        "1.0.0-rc.1",
        "1.0.0-rc.1+build",
        "1.0.0-rc.1.0",
        "1.0.0",
        "1.0.1-rc.1",
        "1.0.1",
    ]
    .map(|v| v.parse().unwrap())
    .into();
    let first_commit = fixed("0000000000000000000000000000000000000000");
    for text in [
        "*",
        ">=1.0.0-rc.1",
        "^1.0.0-rc.1",
        "=1.0.0-rc.1",
        ">1.0.0-rc.1",
        "<=1.0.0-rc.1",
        "=1, >=1.0.0-rc.1",
        "1.0.*, >=1.0.0-rc.1",
    ] {
        let req: VersionReq = text.parse().unwrap();
        let cores = prerelease_cores(&req);
        assert_eq!(cores, if text == "*" { vec![] } else { vec![(1, 0, 0)] });
        let set = range_for_candidates(&req, &candidates);
        assert_eq!(range_of(&req).contains(&first_commit), text == "*");
        assert_eq!(set.contains(&first_commit), text == "*");
        for v in &candidates {
            assert_eq!(
                candidate_allowed(v, &cores),
                v.pre.is_empty() || (text != "*" && v.patch == 0)
            );
            assert_eq!(
                set.contains(&V::Tagged(v.clone())),
                req.matches(v),
                "{req} against {v}"
            );
        }
    }
}

fn draw(state: &mut u64, modulus: u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state % modulus
}

fn comparator(state: &mut u64) -> String {
    let major = draw(state, 4);
    let minor = draw(state, 4);
    let patch = draw(state, 4);
    match draw(state, 9) {
        0 => format!("{major}.*"),
        1 => format!("{major}.{minor}.*"),
        index => {
            let op = ["=", ">", ">=", "<", "<=", "~", "^"][(index - 2) as usize];
            match draw(state, 5) {
                0 => format!("{op}{major}"),
                1 => format!("{op}{major}.{minor}"),
                2 => format!("{op}{major}.{minor}.{patch}"),
                3 => format!("{op}{major}.{minor}.{patch}-alpha"),
                _ => format!("{op}{major}.{minor}.{patch}-rc.1"),
            }
        }
    }
}

#[test]
fn seeded_ranges_match_semver_on_the_entire_candidate_grid() {
    let mut state = 0x297b_b430_cc10_9751;
    let mut grid = Vec::new();
    for major in 0..=3 {
        for minor in 0..=3 {
            for patch in 0..=3 {
                for pre in ["", "0", "alpha", "rc.1", "rc.2"] {
                    let mut version = Version::new(major, minor, patch);
                    version.pre = Prerelease::new(pre).unwrap();
                    grid.push(version);
                }
            }
        }
    }
    let fixed = fixed("0123456789012345678901234567890123456789");
    for _ in 0..3_200 {
        let text = if draw(&mut state, 64) == 0 {
            "*".to_owned()
        } else {
            (0..=draw(&mut state, 3))
                .map(|_| comparator(&mut state))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let req: VersionReq = text.parse().unwrap();
        let set = range_of(&req);
        let candidate_set = range_for_candidates(&req, &grid);
        assert_eq!(set.contains(&fixed), text == "*");
        assert_eq!(candidate_set.contains(&fixed), text == "*");
        for v in &grid {
            let tagged = V::Tagged(v.clone());
            let expected = req.matches(v);
            if v.pre.is_empty() {
                assert_eq!(set.contains(&tagged), expected, "{text} against {v}");
            }
            assert_eq!(
                candidate_set.contains(&tagged),
                expected,
                "{text} against {v}"
            );
        }
    }
}
