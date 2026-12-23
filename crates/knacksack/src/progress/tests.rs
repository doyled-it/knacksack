use super::*;
use crate::{
    ExitCode,
    output::{diagnostic::Diagnostic, status::Status},
};

const REWRITE: Mode = Mode::Rewrite;

#[test]
fn stopwatch_excludes_only_the_prompt_interval() {
    let start = Instant::now();
    let stopwatch = Stopwatch::at(start);
    let now = std::cell::Cell::new(start + Duration::from_millis(20));
    assert_eq!(stopwatch.elapsed_at(now.get()), Duration::from_millis(20));
    wait_for_answer_with_clock(
        || now.get(),
        || now.set(now.get() + Duration::from_secs(60)),
    );
    assert_eq!(stopwatch.elapsed_at(now.get()), Duration::from_millis(20));
    now.set(now.get() + Duration::from_millis(30));
    assert_eq!(stopwatch.elapsed_at(now.get()), Duration::from_millis(50));
}

#[test]
fn stopwatch_without_a_prompt_counts_all_work() {
    let start = Instant::now();
    let stopwatch = Stopwatch::at(start);
    let now = start + Duration::from_millis(75);
    let mut output = Vec::new();
    Status::new("Resolved")
        .count(1, "package")
        .elapsed(stopwatch.elapsed_at(now))
        .render(&mut output, &Theme::plain(80))
        .unwrap();
    assert_eq!(output, b"Resolved 1 package in 75ms\n");
}

#[test]
fn progress_excludes_a_three_hour_prompt_wait() {
    let start = Instant::now();
    let now = std::cell::Cell::new(start + Duration::from_millis(250));
    let mut display = Display::new(
        Box::new(io::sink()) as TerminalWriter,
        Theme::plain(80),
        REWRITE,
    );
    display.phase("Installing", None, start);
    display.pause();
    let progress = Arc::new(Progress {
        display: Arc::new(Mutex::new(display)),
        ticker: Mutex::new(None),
    });
    assert!(TEST_SINK.replace(Some(Arc::clone(&progress))).is_none());
    wait_for_answer_with_clock(
        || now.get(),
        || now.set(now.get() + Duration::from_secs(3 * 60 * 60)),
    );
    TEST_SINK.take();
    let answered_at = now.get();
    std::thread::spawn(move || {
        let mut display = progress.display.lock().unwrap();
        display.resume(answered_at);
        assert_eq!(display.last_frame.as_ref().unwrap().1, "  Installing  0s");
        display.refresh(answered_at + Duration::from_secs(1));
        assert_eq!(display.last_frame.as_ref().unwrap().1, "  Installing  1s");
    })
    .join()
    .unwrap();
}

pub(crate) fn assert_paused(action: impl FnOnce()) {
    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Vec<u8>>>);

    impl Write for Capture {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().write(bytes)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let capture = Capture::default();
    let mut display = Display::new(
        Box::new(capture.clone()) as TerminalWriter,
        Theme::coloured(80),
        REWRITE,
    );
    let start = Instant::now() - Duration::from_secs(2);
    display.phase("Working", None, start);
    let progress = Arc::new(Progress {
        display: Arc::new(Mutex::new(display)),
        ticker: Mutex::new(None),
    });
    assert!(TEST_SINK.replace(Some(progress)).is_none());
    action();
    TEST_SINK.take();
    let bytes = capture.0.lock().unwrap();
    assert!(
        bytes.starts_with(
            b"\r\x1b[2K\x1b[2m  Working  0s\x1b[0m\r\x1b[2K\r\x1b[2K\x1b[2m  Working  "
        ),
        "{bytes:?}"
    );
}

fn display(theme: Theme, mode: Mode) -> Display<Vec<u8>> {
    Display::new(Vec::new(), theme, mode)
}

fn written(display: &Display<Vec<u8>>) -> &str {
    std::str::from_utf8(&display.writer).unwrap()
}

#[test]
fn compact_progress_shows_the_item_and_hides_subprocesses_by_default() {
    let start = Instant::now();
    for (theme, dim, reset) in [
        (Theme::plain(80), "", ""),
        (Theme::coloured(80), "\x1b[2m", "\x1b[0m"),
    ] {
        let mut display = display(theme, REWRITE);
        display.summary_verbose = Some(false);
        display.phase("Applying", Some(2), start);
        let now = start + Duration::from_millis(1100);
        display.item("claude", true, now);
        display.note("claude --version", now + REDRAW);
        assert!(written(&display).ends_with(&format!(
            "\r\x1b[2K{dim}Applying claude (1 of 2)  1.1s{reset}"
        )));
        display.summary_verbose = Some(true);
        display.note("claude plugin list", now + REDRAW);
        assert!(written(&display).ends_with(&format!(
            "\r\x1b[2K{dim}Applying claude (1 of 2)  claude plugin list  1.3s{reset}"
        )));
    }
}

#[test]
fn redraws_at_four_hertz_and_ticks_the_elapsed_time() {
    let mut display = display(Theme::coloured(80), REWRITE);
    let start = Instant::now();
    display.phase("Resolving", Some(17), start);
    display.item("roadmap", true, start + Duration::from_millis(249));
    assert_eq!(
        written(&display),
        "\r\x1b[2K\x1b[2m  Resolving  0 of 17  0s\x1b[0m"
    );
    display.item("skills", true, start + Duration::from_millis(250));
    display.note("catalog", start + Duration::from_millis(251));
    display.refresh(start + Duration::from_secs(1));
    display.refresh(start + Duration::from_secs(2));
    assert_eq!(
        written(&display),
        concat!(
            "\r\x1b[2K\x1b[2m  Resolving  0 of 17  0s\x1b[0m",
            "\r\x1b[2K\x1b[2m  Resolving  2 of 17  skills  0s\x1b[0m",
            "\r\x1b[2K\x1b[2m  Resolving  2 of 17  skills  catalog  1s\x1b[0m",
            "\r\x1b[2K\x1b[2m  Resolving  2 of 17  skills  catalog  2s\x1b[0m",
        )
    );
}

#[test]
fn plain_terminal_appends_on_phase_change_and_every_five_seconds() {
    let mut display = display(Theme::plain(80), Mode::Append);
    let start = Instant::now();
    display.phase("Resolving", None, start);
    display.item("roadmap", false, start + Duration::from_secs(1));
    display.refresh(start + Duration::from_secs(4));
    display.refresh(start + Duration::from_secs(5));
    display.phase("Fetching", Some(1), start + Duration::from_secs(5));
    display.end();
    assert_eq!(
        written(&display),
        "  Resolving  0s\n  Resolving  roadmap  5s\n  Fetching  0 of 1  5s\n"
    );
}

#[test]
fn ticker_refreshes_an_idle_phase_and_stop_erases_it() {
    let start = Instant::now();
    let (sent, ticked) = mpsc::channel();
    let progress = Progress::start(
        display(Theme::coloured(80), REWRITE),
        Duration::from_millis(10),
        move || {
            sent.send(()).unwrap();
            start + Duration::from_secs(1)
        },
    )
    .unwrap();
    progress
        .display
        .lock()
        .unwrap()
        .phase("Fetching", None, start);
    for () in ticked.try_iter() {}
    ticked.recv_timeout(Duration::from_secs(2)).unwrap();
    progress.stop();
    assert_eq!(
        written(&progress.display.lock().unwrap()),
        "\r\x1b[2K\x1b[2m  Fetching  0s\x1b[0m\r\x1b[2K\x1b[2m  Fetching  1s\x1b[0m\r\x1b[2K"
    );
}

#[test]
fn clears_before_prompt_status_and_diagnostic() {
    let mut display = display(Theme::coloured(80), REWRITE);
    let start = Instant::now();
    display.phase("Installing", None, start);
    display.pause();
    display.pause();
    display.refresh(start + Duration::from_secs(5));
    writeln!(display.writer, "Install? [y/N]").unwrap();
    display.resume(start + Duration::from_secs(5));
    display.refresh(start + Duration::from_secs(6));
    display.resume(start + Duration::from_secs(6));
    display.end();
    Status::new("Installed")
        .render(&mut display.writer, &Theme::plain(80))
        .unwrap();
    Diagnostic::new("example error", ExitCode::Failure)
        .render(&mut display.writer, &Theme::plain(80))
        .unwrap();
    display.refresh(start + Duration::from_secs(7));
    assert_eq!(
        written(&display),
        concat!(
            "\r\x1b[2K\x1b[2m  Installing  0s\x1b[0m\r\x1b[2K",
            "Install? [y/N]\n",
            "\r\x1b[2K\x1b[2m  Installing  6s\x1b[0m\r\x1b[2K",
            "Installed\nerror: example error\n",
        )
    );
}

#[test]
fn admission_requires_a_terminal_and_regular_human_output() {
    let mut globals = Globals {
        quiet: false,
        verbose: 0,
        json: false,
        locked: false,
        global: false,
        no_sandbox: false,
        color: crate::output::colour::ColorChoice::Auto,
    };
    let env = EnvView::default();
    for (tty, quiet, json) in [
        (false, false, false),
        (true, true, false),
        (true, false, true),
    ] {
        globals.quiet = quiet;
        globals.json = json;
        assert_eq!(admitted_colour(&globals, tty, &env), None);
    }
    globals.json = false;
    assert!(admitted_colour(&globals, true, &env).is_some());
}

#[test]
fn dumb_terminal_and_no_color_select_append_mode() {
    let globals = Globals {
        quiet: false,
        verbose: 0,
        json: false,
        locked: false,
        global: false,
        no_sandbox: false,
        color: crate::output::colour::ColorChoice::Auto,
    };
    let dumb = EnvView {
        term: Some("dumb".into()),
        ..EnvView::default()
    };
    let no_color = EnvView {
        no_color: Some("1".into()),
        ..EnvView::default()
    };
    for env in [&dumb, &no_color] {
        let colour = admitted_colour(&globals, true, env).unwrap();
        assert_eq!(colour, ColorChoice::Never);
        assert_eq!(terminal_mode(colour, env), Mode::Append);
    }
    assert_eq!(terminal_mode(ColorChoice::AlwaysAnsi, &dumb), Mode::Append);
    assert_eq!(
        terminal_mode(ColorChoice::AlwaysAnsi, &EnvView::default()),
        Mode::Rewrite
    );
    assert_eq!(terminal_width(Some("44"), Some(80)), 44);
    assert_eq!(terminal_width(Some("44"), Some(32)), 32);
}

#[test]
fn truncation_keeps_the_elapsed_time_and_uses_display_columns() {
    let mut display = display(Theme::plain(22), Mode::Append);
    let start = Instant::now();
    display.phase("Resolving", None, start);
    display.item("a very long item", false, start);
    display.refresh(start + Duration::from_secs(5));
    assert_eq!(
        written(&display),
        "  Resolving  0s\n  Resolving  a ve  5s\n"
    );
}

#[test]
fn redraw_reads_the_current_width_and_reserves_the_last_column() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let mut display = display(Theme::plain(80), REWRITE);
    let width = Arc::new(AtomicUsize::new(22));
    let terminal = Arc::clone(&width);
    display.width = Some(Box::new(move || terminal.load(Ordering::Relaxed)));
    let start = Instant::now();
    display.phase("Resolving", None, start);
    display.item("a very long item", true, start + REDRAW);
    width.store(19, Ordering::Relaxed);
    display.refresh(start + REDRAW * 2);

    assert_eq!(
        written(&display),
        "\r\x1b[2K  Resolving  0s\r\x1b[2K  Resolving  a ve  0s\r\x1b[2K  Resolving  a  0s"
    );
}

#[test]
fn git_and_agent_labels_only_use_known_commands_and_valid_plugin_keys() {
    assert_eq!(git_label(Some("ls-remote")), "git ls-remote");
    assert_eq!(
        git_label(Some("https://user:token@example.org/repo")),
        "git"
    );
    assert_eq!(git_label(Some("/home/user/private")), "git");
    let agent = |program, args: &[&str]| {
        agent_label(
            program,
            &args.iter().map(|arg| (*arg).into()).collect::<Vec<_>>(),
            "",
        )
    };
    let program = crate::agents::Agent::Claude.as_str();
    assert_eq!(
        agent(
            program,
            &["plugin", "install", "roadmap@ks-global", "--token=secret"]
        ),
        format!("{program} plugin install roadmap@ks-global")
    );
    assert_eq!(
        agent(
            program,
            &["plugin", "install", "https://user:token@example.org/repo"]
        ),
        format!("{program} plugin install")
    );
    assert_eq!(agent("/home/user/private", &[]), "agent");
}

#[test]
fn renderer_sanitizes_control_characters_and_paths() {
    let mut display = display(Theme::plain(80), Mode::Append);
    let start = Instant::now();
    display.phase("Resolving", None, start);
    display.item("road\u{202e}map", false, start);
    display.note("git fetch /home/user/private", start);
    display.refresh(start + Duration::from_secs(5));
    display.item("/home/user/private", false, start + Duration::from_secs(6));
    display.refresh(start + Duration::from_secs(10));
    assert_eq!(
        written(&display),
        "  Resolving  0s\n  Resolving  roadmap  5s\n  Resolving  10s\n"
    );
}

#[test]
fn rehearsal_omits_a_subprocess_argument_when_it_repeats_the_item() {
    for (theme, dim, reset) in [
        (Theme::plain(80), "", ""),
        (Theme::coloured(80), "\x1b[2m", "\x1b[0m"),
    ] {
        let mut display = display(theme, REWRITE);
        let start = Instant::now();
        display.phase("Removing native copies", Some(32), start);
        display.item("workspace-skills", true, start + REDRAW);
        display.note(
            &agent_label(
                Agent::Codex.as_str(),
                &[
                    "plugin".into(),
                    "remove".into(),
                    "workspace-skills@native".into(),
                ],
                "workspace-skills",
            ),
            start + REDRAW * 2,
        );
        assert_eq!(
            written(&display),
            format!(
                "\r\x1b[2K{dim}  Removing native copies  0 of 32  0s{reset}\r\x1b[2K{dim}  Removing native copies  1 of 32  workspace-skills  0s{reset}\r\x1b[2K{dim}  Removing native copies  1 of 32  workspace-skills  codex plugin remove  0s{reset}"
            )
        );
    }
}

#[test]
fn rehearsal_progress_keeps_notes_and_command_names_that_end_with_the_item() {
    for (item, note, expected) in [
        (
            "copy",
            "Verifying managed copy",
            "  Working  copy  Verifying managed copy  0s",
        ),
        (
            "tip",
            "Locking the source tip",
            "  Working  tip  Locking the source tip  0s",
        ),
        (
            "plugin",
            "claude plugin",
            "  Working  plugin  claude plugin  0s",
        ),
        (
            "marketplace",
            "claude plugin marketplace",
            "  Working  marketplace  claude plugin marketplace  0s",
        ),
    ] {
        let mut display = display(Theme::plain(100), REWRITE);
        let start = Instant::now();
        display.phase("Working", None, start);
        display.item(item, false, start);
        display.note(note, start + REDRAW);
        assert_eq!(
            written(&display),
            format!("\r\x1b[2K  Working  0s\r\x1b[2K{expected}")
        );
    }
}
