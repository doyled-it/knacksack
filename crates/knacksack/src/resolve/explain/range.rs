//! Explain solver ranges in terms of published versions and semver requirements.

use std::ops::Bound::{self, Excluded, Included, Unbounded};

use semver::Version;

use super::{Set, V};

pub(super) fn range_text(range: &Set, tagged: &[Version]) -> String {
    // Restore holes left by known prereleases that semver requirements
    // normally exclude. The diagnostic explains those exclusions separately.
    let mut segments: Vec<(&Bound<V>, &Bound<V>)> = Vec::new();
    for (start, end) in range.iter() {
        if let Some((_, previous_end)) = segments.last_mut()
            && let (Excluded(V::Tagged(lower)), Excluded(V::Tagged(upper))) = (*previous_end, start)
            && lower == upper
            && !lower.pre.is_empty()
            && tagged.contains(lower)
        {
            *previous_end = end;
        } else {
            segments.push((start, end));
        }
    }
    let Some(&(start, _)) = segments.first() else {
        return "no version".into();
    };
    let end = segments.last().unwrap().1;
    if segments.len() == 1 {
        return bounds_text(start, end);
    }
    if segments.iter().all(|(a, b)| singleton(a, b).is_some()) {
        return segments
            .iter()
            .map(|(a, b)| bounds_text(a, b))
            .collect::<Vec<_>>()
            .join(" or ");
    }

    let normalized: Set = segments
        .into_iter()
        .map(|(a, b)| (a.clone(), b.clone()))
        .collect();
    let envelope: Set = [(start.clone(), end.clone())].into_iter().collect();
    let holes = envelope.intersection(&normalized.complement());
    let excluded = holes
        .iter()
        .map(|(a, b)| {
            if let Some(version) = singleton(a, b) {
                version_description(version)
            } else {
                format!("versions matching `{}`", bounds_text(a, b))
            }
        })
        .collect::<Vec<_>>()
        .join(" or ");
    match (start, end) {
        (Unbounded, Unbounded) => format!("every version except {excluded}"),
        _ => format!("{} except {excluded}", bounds_text(start, end)),
    }
}

fn singleton<'a>(start: &'a Bound<V>, end: &'a Bound<V>) -> Option<&'a V> {
    match (start, end) {
        (Included(a), Included(b)) if a == b => Some(a),
        _ => None,
    }
}

fn bounds_text(start: &Bound<V>, end: &Bound<V>) -> String {
    if let Some(version) = singleton(start, end) {
        return match version {
            V::Tagged(v) => format!("={v}"),
            V::Fixed(_) => version_description(version),
        };
    }
    if let (Included(V::Tagged(start)), Excluded(V::Tagged(end))) = (start, end)
        && start.pre.is_empty()
        && start.build.is_empty()
        && end.pre.as_str() == "0"
        && end.build.is_empty()
        && (start.major, start.minor) == (end.major, end.minor)
        && start.patch.checked_add(1) == Some(end.patch)
    {
        return format!("={start}");
    }

    let mut parts = Vec::new();
    match start {
        Included(v) => parts.push(format!(">={}", bound_version(v))),
        Excluded(v) => parts.push(format!(">{v}")),
        Unbounded => {}
    }
    match end {
        Included(v) => parts.push(format!("<={v}")),
        Excluded(V::Fixed(c)) if c.is_path_placeholder() => {
            if parts.is_empty() {
                return "any tagged version".into();
            }
        }
        Excluded(v) => parts.push(format!("<{}", bound_version(v))),
        Unbounded => {}
    }
    if parts.is_empty() {
        "any version".into()
    } else {
        parts.join(", ")
    }
}

fn bound_version(version: &V) -> String {
    match version {
        V::Tagged(v) if v.pre.as_str() == "0" && v.build.is_empty() => {
            format!("{}.{}.{}", v.major, v.minor, v.patch)
        }
        _ => version.to_string(),
    }
}

pub(super) fn version_description(version: &V) -> String {
    match version {
        V::Fixed(commit) => format!("commit `{}`", &commit.as_str()[..7]),
        V::Tagged(version) => format!("`{version}`"),
    }
}
