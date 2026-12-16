//! `ks cache clean`: delete cached package data and report the space freed.
//!
//! The cache folder is rebuilt from package sources on demand. The state
//! folder is never read or written here: Claude Code loads plugins from it.

use std::{
    io::{self, Write},
    path::Path,
    time::{Duration, Instant},
};

use anstream::AutoStream;
use serde_json::{Map, json};

use crate::{
    ExitCode, Globals,
    agents::AgentEnv,
    output::{
        diagnostic::Diagnostic, json::success_document, sanitize, status::Status, theme::Theme,
    },
    scope::{ScopeEnv, global_dir},
    store::{
        StoreEnv,
        clean::{CleanReport, Protected, check_cache_folder, clean},
        location::cache_dir,
    },
};

pub(super) fn run(globals: &Globals, dry_run: bool) -> ExitCode {
    match clean_cache(globals, dry_run) {
        Ok(code) => code,
        Err(diagnostic) => super::report(globals, &diagnostic, None),
    }
}

fn clean_cache(globals: &Globals, dry_run: bool) -> Result<ExitCode, Diagnostic> {
    let cache = cache_dir(&StoreEnv::from_process()).map_err(Diagnostic::from)?;
    let resolved = check_cache_folder(&cache, &protected_folders()?)?;
    let started = Instant::now();
    let report = clean(&resolved, dry_run);
    let elapsed = started.elapsed();
    render(globals, &cache, dry_run, elapsed, &report);
    if report.failures.is_empty() {
        return Ok(ExitCode::Success);
    }
    let count = report.failures.len();
    let mut diagnostic = Diagnostic::new(
        format!(
            "could not remove {count} cached {}",
            plural(count, "entry", "entries")
        ),
        ExitCode::Failure,
    );
    for (path, reason) in report.failures.iter().take(5) {
        diagnostic = diagnostic.cause(format!("`{}`: {reason}", path.display()));
    }
    if count > 5 {
        diagnostic = diagnostic.cause(format!("and {} more", count - 5));
    }
    let diagnostic =
        diagnostic.help("fix the permissions on that folder and run `ks cache clean` again");
    let human = sanitize::diagnostic(&diagnostic);
    // The error document carries the same figures, so a script sees the partial progress.
    Ok(super::report_diagnostics(
        globals,
        &diagnostic,
        &human,
        None,
        fields(&cache, dry_run, &report),
    ))
}

/// The folders a clean must not touch. Anything that cannot be located
/// stops the command, because guessing could delete the wrong folder.
fn protected_folders() -> Result<Protected, Diagnostic> {
    let unknown = |error: &dyn ToString| {
        Diagnostic::new(
            "cannot tell which folders the cache must not touch",
            ExitCode::Failure,
        )
        .cause(error.to_string())
        .help("set HOME, and KNACKSACK_STATE_DIR if you moved the state folder")
    };
    let env = AgentEnv::from_process_with_real_runner().map_err(|error| unknown(&error))?;
    if env.home.as_os_str().is_empty() {
        return Err(unknown(&"the home folder is unavailable"));
    }
    let config = global_dir(&ScopeEnv::from_process()).map_err(|error| unknown(&error))?;
    Ok(Protected {
        home: env.home.clone(),
        folders: vec![
            ("state folder", env.state_dir.clone()),
            ("config folder", config),
            ("Claude Code folder", env.claude_dir()),
            ("Codex folder", env.codex_dir()),
        ],
    })
}

fn render(globals: &Globals, cache: &Path, dry_run: bool, elapsed: Duration, report: &CleanReport) {
    if globals.json {
        // A failed clean prints one error document instead (see `clean_cache`).
        if report.failures.is_empty() {
            let document = success_document(Some(fields(cache, dry_run, report)));
            let _ = writeln!(io::stdout().lock(), "{document}");
        }
        return;
    }
    let (theme, colour) = Theme::stderr_with_stream_colour(globals);
    let mut stderr = AutoStream::new(io::stderr().lock(), colour);
    if !globals.quiet {
        let missing = !cache.exists();
        let shown =
            report.failures.is_empty() || report.removed_anything() || report.freed_bytes > 0;
        if shown {
            let _ = status(
                report,
                cache,
                dry_run,
                elapsed,
                globals.verbose > 0,
                missing,
            )
            .render(&mut stderr, &theme);
        }
    }
    if report.kept_in_use > 0 {
        let count = report.kept_in_use;
        let warning = Diagnostic::warning(format!(
            "kept {count} cached {} that another ks is using",
            plural(count, "entry", "entries")
        ))
        .help("run `ks cache clean` again when that command finishes");
        let _ = warning.render(&mut stderr, &theme);
    }
    if !report.skipped_links.is_empty() {
        let count = report.skipped_links.len();
        let mut warning = Diagnostic::warning(format!(
            "skipped {count} symbolic {} in the cache folder",
            plural(count, "link", "links")
        ))
        .cause("ks never follows a symbolic link, so what it points at was left alone");
        if globals.verbose > 0 {
            for link in &report.skipped_links {
                warning = warning.cause(format!("`{link}`"));
            }
        }
        let _ = sanitize::diagnostic(&warning).render(&mut stderr, &theme);
    }
    if !report.unrecognised.is_empty() {
        let count = report.unrecognised.len();
        let mut note = Diagnostic::warning(format!(
            "left {count} {} in the cache folder that ks did not create",
            plural(count, "entry", "entries")
        ));
        if globals.verbose > 0 {
            for name in &report.unrecognised {
                note = note.cause(format!("`{name}`"));
            }
        }
        let _ = sanitize::diagnostic(&note).render_labelled(&mut stderr, &theme, "note");
    }
}

fn fields(cache: &Path, dry_run: bool, report: &CleanReport) -> Map<String, serde_json::Value> {
    Map::from_iter([
        ("path".into(), json!(cache.to_string_lossy())),
        ("dry_run".into(), json!(dry_run)),
        ("freed_bytes".into(), json!(report.freed_bytes)),
        (
            "removed".into(),
            json!({
                "trees": report.trees,
                "repositories": report.repositories,
                "marketplaces": report.marketplaces,
                "registries": report.registries,
            }),
        ),
        ("kept_in_use".into(), json!(report.kept_in_use)),
        ("left_unrecognised".into(), json!(report.unrecognised.len())),
        ("skipped_links".into(), json!(report.skipped_links.len())),
    ])
}

fn status(
    report: &CleanReport,
    cache: &Path,
    dry_run: bool,
    elapsed: Duration,
    verbose: bool,
    missing: bool,
) -> Status {
    if !report.removed_anything() && report.freed_bytes == 0 {
        return if missing {
            Status::new("Nothing")
                .suffix(format!(" to remove, `{}` does not exist", cache.display()))
        } else {
            Status::new("Nothing").suffix(" to remove from the cache")
        };
    }
    let verb = if dry_run { "Would free" } else { "Freed" };
    let mut status = Status::new(verb)
        .summary(human_size(report.freed_bytes))
        .suffix(" from the cache");
    if !dry_run {
        status = status.elapsed(elapsed);
    }
    if verbose {
        let parts: Vec<String> = [
            (report.trees, "package tree", "package trees"),
            (report.repositories, "repository", "repositories"),
            (report.marketplaces, "marketplace", "marketplaces"),
            (report.registries, "registry", "registries"),
        ]
        .into_iter()
        .filter(|&(count, ..)| count > 0)
        .map(|(count, one, many)| format!("{count} {}", plural(count, one, many)))
        .collect();
        let action = if dry_run { "would remove" } else { "removed" };
        status = status.detail(format!(
            "{action} {} from {}",
            join_list(&parts),
            cache.display()
        ));
    }
    status
}

/// "a", "a and b", "a, b and c".
fn join_list(parts: &[String]) -> String {
    match parts {
        [] => String::new(),
        [only] => only.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

fn plural<'a>(count: usize, one: &'a str, many: &'a str) -> &'a str {
    if count == 1 { one } else { many }
}

/// Binary units with one decimal, so a figure matches what `du -h` would round to.
fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::human_size;

    #[test]
    fn lists_join_with_and() {
        let list = |items: &[&str]| {
            super::join_list(
                &items
                    .iter()
                    .map(|item| (*item).to_owned())
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(list(&["a"]), "a");
        assert_eq!(list(&["a", "b"]), "a and b");
        assert_eq!(list(&["a", "b", "c"]), "a, b and c");
    }

    #[test]
    fn sizes_use_binary_units_with_one_decimal() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(1023), "1023 B");
        assert_eq!(human_size(1024), "1.0 KiB");
        assert_eq!(human_size(4 * 1024 * 1024), "4.0 MiB");
        assert_eq!(human_size(50_541_568), "48.2 MiB");
        assert_eq!(human_size(3 * 1024 * 1024 * 1024), "3.0 GiB");
        assert_eq!(human_size(5 * 1024u64.pow(4)), "5.0 TiB");
        assert_eq!(human_size(2048 * 1024u64.pow(4)), "2048.0 TiB");
    }
}
