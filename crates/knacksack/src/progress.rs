//! Terminal progress for command-line runs.

use std::{
    cell::Cell,
    io::{self, IsTerminal, Write},
    path::Path,
    sync::{Arc, Mutex, OnceLock, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use anstream::{AutoStream, ColorChoice};
use terminal_size::{Width, terminal_size_of};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::{
    Globals,
    agents::Agent,
    names::validate_package_name,
    output::{
        colour::{EnvView, stream_colour},
        sanitize,
        theme::Theme,
        width::decide_width,
    },
};

const ERASE: &str = "\r\x1b[2K";
const REDRAW: Duration = Duration::from_millis(250);
const APPEND: Duration = Duration::from_secs(5);

type TerminalWriter = Box<dyn Write + Send>;
type Terminal = Display<TerminalWriter>;
type TerminalProgress = Arc<Progress<TerminalWriter>>;

static SINK: OnceLock<Option<TerminalProgress>> = OnceLock::new();

thread_local! {
    /// Commands and their prompts run on the calling thread.
    /// Read a `Stopwatch` on the thread that created it.
    static PROMPT_WAIT: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

/// Time spent working, independent of whether progress output is enabled.
pub(crate) struct Stopwatch {
    start: Instant,
    prior_wait: Duration,
}

impl Stopwatch {
    pub(crate) fn start() -> Self {
        Self::at(Instant::now())
    }

    fn at(start: Instant) -> Self {
        Self {
            start,
            prior_wait: PROMPT_WAIT.get(),
        }
    }

    pub(crate) fn elapsed(&self) -> Duration {
        self.elapsed_at(Instant::now())
    }

    fn elapsed_at(&self, now: Instant) -> Duration {
        (now - self.start).saturating_sub(PROMPT_WAIT.get() - self.prior_wait)
    }
}

/// Exclude an interactive confirmation from the command and progress timers.
pub(crate) fn wait_for_answer<T>(answer: impl FnOnce() -> T) -> T {
    // Keep drawing paused until the wait has been recorded.
    let _pause = pause();
    wait_for_answer_with_clock(Instant::now, answer)
}

fn wait_for_answer_with_clock<T>(now: impl Fn() -> Instant, answer: impl FnOnce() -> T) -> T {
    let prompt = Stopwatch::at(now());
    let result = answer();
    let wait = prompt.elapsed_at(now());
    PROMPT_WAIT.set(PROMPT_WAIT.get() + wait);
    with_display(|display, _| {
        if display.started.is_some() {
            display.prompt_wait += wait;
        }
    });
    result
}

#[cfg(test)]
thread_local! {
    static TEST_SINK: std::cell::RefCell<Option<TerminalProgress>> = const { std::cell::RefCell::new(None) };
}

struct Ticker {
    stop: mpsc::Sender<()>,
    thread: JoinHandle<()>,
}

struct Progress<W> {
    display: Arc<Mutex<Display<W>>>,
    ticker: Mutex<Option<Ticker>>,
}

impl<W: Write + Send + 'static> Progress<W> {
    fn start(
        display: Display<W>,
        interval: Duration,
        clock: impl Fn() -> Instant + Send + 'static,
    ) -> Option<Arc<Self>> {
        let display = Arc::new(Mutex::new(display));
        let (stop, ticks) = mpsc::channel();
        let screen = Arc::clone(&display);
        let thread = thread::Builder::new()
            .name("progress".into())
            .spawn(move || {
                while ticks.recv_timeout(interval) == Err(mpsc::RecvTimeoutError::Timeout) {
                    screen.lock().unwrap().refresh(clock());
                }
            })
            .ok()?;
        Some(Arc::new(Self {
            display,
            ticker: Mutex::new(Some(Ticker { stop, thread })),
        }))
    }

    fn stop(&self) {
        if let Some(ticker) = self.ticker.lock().unwrap().take() {
            drop(ticker.stop);
            let _ = ticker.thread.join();
        }
        self.display.lock().unwrap().end();
    }
}

pub(crate) struct Run {
    progress: Option<TerminalProgress>,
}

impl Drop for Run {
    fn drop(&mut self) {
        if let Some(progress) = &self.progress {
            progress.stop();
        }
    }
}

pub(crate) fn install(globals: &Globals) -> Run {
    let mut run = Run { progress: None };
    SINK.get_or_init(|| {
        let stderr = io::stderr();
        let env = EnvView::from_process();
        let colour = admitted_colour(globals, stderr.is_terminal(), &env)?;
        let stream = AutoStream::new(stderr, colour);
        let colour = stream.current_choice();
        let mode = terminal_mode(colour, &env);
        let theme = Theme {
            colour: colour != ColorChoice::Never,
            width: 80,
        };
        let mut display = Display::new(Box::new(stream) as TerminalWriter, theme, mode);
        display.width = Some(Box::new(|| {
            let columns = std::env::var("COLUMNS").ok();
            let size = terminal_size_of(io::stderr()).map(|(Width(width), _)| usize::from(width));
            terminal_width(columns.as_deref(), size)
        }));
        // Check at the redraw interval so a changed item and a new second
        // both appear promptly, even if the command is blocked.
        run.progress = Progress::start(display, REDRAW, Instant::now);
        run.progress.clone()
    });
    run
}

fn enabled(terminal: bool, quiet: bool, json: bool) -> bool {
    terminal && !quiet && !json
}

fn admitted_colour(globals: &Globals, terminal: bool, env: &EnvView) -> Option<ColorChoice> {
    enabled(terminal, globals.quiet, globals.json)
        .then(|| stream_colour(globals.color, env, terminal))
}

fn terminal_mode(colour: ColorChoice, env: &EnvView) -> Mode {
    if colour == ColorChoice::AlwaysAnsi && env.term.as_deref() != Some("dumb") {
        Mode::Rewrite
    } else {
        Mode::Append
    }
}

fn terminal_width(columns: Option<&str>, size: Option<usize>) -> usize {
    let size = size.filter(|width| *width > 0);
    decide_width(columns, size)
        .min(size.unwrap_or(100))
        .min(100)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Rewrite,
    Append,
}

struct Phase {
    label: &'static str,
    total: Option<usize>,
    done: usize,
    item: String,
    activity: String,
}

struct Display<W> {
    writer: W,
    theme: Theme,
    mode: Mode,
    width: Option<Box<dyn Fn() -> usize + Send>>,
    phase: Option<Phase>,
    started: Option<Instant>,
    prompt_wait: Duration,
    last_frame: Option<(Instant, String)>,
    visible: bool,
    pauses: usize,
    counting: bool,
    summary_verbose: Option<bool>,
}

impl<W: Write> Display<W> {
    fn new(writer: W, theme: Theme, mode: Mode) -> Self {
        Self {
            writer,
            theme,
            mode,
            width: None,
            phase: None,
            started: None,
            prompt_wait: Duration::ZERO,
            last_frame: None,
            visible: false,
            pauses: 0,
            counting: false,
            summary_verbose: None,
        }
    }

    fn phase(&mut self, label: &'static str, total: Option<usize>, now: Instant) {
        self.started.get_or_insert(now);
        self.phase = Some(Phase {
            label,
            total,
            done: 0,
            item: String::new(),
            activity: String::new(),
        });
        if self.mode == Mode::Append {
            self.last_frame = None;
        }
        self.refresh(now);
    }

    fn item(&mut self, item: &str, advance: bool, now: Instant) {
        if let Some(phase) = &mut self.phase {
            if advance {
                phase.done += 1;
            }
            phase.item = safe_label(item);
            phase.activity.clear();
            self.refresh(now);
        }
    }

    fn note(&mut self, activity: &str, now: Instant) {
        if self.summary_verbose == Some(false) {
            return;
        }
        if let Some(phase) = &mut self.phase {
            phase.activity = safe_label(activity);
            self.refresh(now);
        }
    }

    fn refresh(&mut self, now: Instant) {
        if self.pauses > 0 {
            return;
        }
        let (Some(phase), Some(start)) = (&self.phase, self.started) else {
            return;
        };
        let interval = match self.mode {
            Mode::Rewrite => REDRAW,
            Mode::Append => APPEND,
        };
        if self
            .last_frame
            .as_ref()
            .is_some_and(|(last, _)| now.duration_since(*last) < interval)
        {
            return;
        }
        let width = self.width.as_ref().map_or(self.theme.width, |read| read());
        let elapsed = now.duration_since(start).saturating_sub(self.prompt_wait);
        let line = line(
            phase,
            elapsed,
            width.saturating_sub(1),
            self.summary_verbose.is_some(),
        );
        if self.visible
            && self
                .last_frame
                .as_ref()
                .is_some_and(|(_, last)| *last == line)
        {
            return;
        }
        self.last_frame = Some((now, line.clone()));
        let painted = self.theme.paint(Theme::dim(), &line);
        if self.mode == Mode::Rewrite {
            let _ = self
                .writer
                .write_all(format!("{ERASE}{painted}").as_bytes());
            self.visible = true;
        } else {
            let _ = writeln!(self.writer, "{painted}");
        }
        let _ = self.writer.flush();
    }

    fn clear(&mut self) {
        if self.visible {
            let _ = self.writer.write_all(ERASE.as_bytes());
            let _ = self.writer.flush();
            self.visible = false;
        }
    }

    fn end(&mut self) {
        self.phase = None;
        self.clear();
    }

    fn pause(&mut self) {
        self.pauses += 1;
        self.clear();
    }

    fn resume(&mut self, now: Instant) {
        self.pauses -= 1;
        self.refresh(now);
    }
}

fn safe_label(label: &str) -> String {
    let label = sanitize::text(label);
    // Keep paths and addresses out even if inventory returns an unexpected name.
    if label.contains(['/', '\\', ':', '=', '?', '#', '~']) {
        String::new()
    } else {
        label.into_owned()
    }
}

fn line(phase: &Phase, elapsed: Duration, width: usize, summary_layout: bool) -> String {
    let (mut body, time) = if summary_layout {
        let mut body = phase.label.to_owned();
        if !phase.item.is_empty() {
            body.push(' ');
            body.push_str(&phase.item);
        }
        if let Some(total) = phase.total.filter(|_| phase.done > 0) {
            body.push_str(&format!(" ({} of {total})", phase.done));
        }
        (
            body,
            format!("  {}.{}s", elapsed.as_secs(), elapsed.subsec_millis() / 100),
        )
    } else {
        let mut body = format!("  {}", phase.label);
        if let Some(total) = phase.total {
            body.push_str(&format!("  {} of {total}", phase.done));
        }
        if !phase.item.is_empty() {
            body.push_str("  ");
            body.push_str(&phase.item);
        }
        (body, format!("  {}s", elapsed.as_secs()))
    };
    if width <= time.len() {
        return time[time.len() - width..].into();
    }
    if !phase.activity.is_empty() && body.width() + 2 + phase.activity.width() + time.len() <= width
    {
        body.push_str("  ");
        body.push_str(&phase.activity);
    }
    let mut remaining = width - time.len();
    let body: String = body
        .chars()
        .take_while(|ch| {
            let columns = ch.width().unwrap_or(0);
            if columns > remaining {
                return false;
            }
            remaining -= columns;
            true
        })
        .collect();
    format!("{}{time}", body.trim_end())
}

fn with_sink<T>(action: impl FnOnce(Option<&TerminalProgress>) -> T) -> T {
    #[cfg(test)]
    if let Some(progress) = TEST_SINK.with(|sink| sink.borrow().clone()) {
        return action(Some(&progress));
    }
    action(SINK.get().and_then(Option::as_ref))
}

fn with_display(action: impl FnOnce(&mut Terminal, Instant)) {
    with_sink(|progress| {
        if let Some(progress) = progress {
            let mut display = progress.display.lock().unwrap();
            action(&mut display, Instant::now());
        }
    });
}

pub(crate) fn phase(label: &'static str, total: Option<usize>) {
    with_display(|display, now| {
        if !display.counting {
            display.phase(label, total, now);
        }
    });
}

pub(crate) fn summary_layout(verbose: bool) {
    with_display(|display, _| display.summary_verbose = Some(verbose));
}

pub(crate) fn step(item: &str) {
    with_display(|display, now| {
        if !display.counting {
            display.item(item, true, now);
        }
    });
}

pub(crate) fn current(item: &str) {
    with_display(|display, now| display.item(item, false, now));
}

pub(crate) fn note(activity: &str) {
    with_display(|display, now| display.note(activity, now));
}

/// Clear before final rendering. Only a new phase can start drawing again.
pub(crate) fn end() {
    with_display(|display, _| display.end());
}

pub(crate) struct Pause(Option<TerminalProgress>);

impl Drop for Pause {
    fn drop(&mut self) {
        if let Some(progress) = &self.0 {
            let mut display = progress.display.lock().unwrap();
            display.resume(Instant::now());
        }
    }
}

pub(crate) fn pause() -> Pause {
    let progress = with_sink(|progress| {
        progress
            .cloned()
            .inspect(|progress| progress.display.lock().unwrap().pause())
    });
    Pause(progress)
}

pub(crate) fn suspended<T>(action: impl FnOnce() -> T) -> T {
    let _pause = pause();
    action()
}

/// Keep a batch counter while each item runs its own resolver and fetches.
pub(crate) struct Batch;

impl Batch {
    pub(crate) fn step(&self, item: &str) {
        with_display(|display, now| display.item(item, true, now));
    }
}

impl Drop for Batch {
    fn drop(&mut self) {
        with_display(|display, _| display.counting = false);
    }
}

pub(crate) fn batch(label: &'static str, total: usize) -> Batch {
    phase(label, Some(total));
    with_display(|display, _| display.counting = true);
    Batch
}

pub(crate) fn git(verb: Option<&str>) {
    note(git_label(verb));
}

fn git_label(verb: Option<&str>) -> &'static str {
    // Remote URLs, arguments, and working directories may contain secrets.
    match verb {
        Some("--version") => "git --version",
        Some("cat-file") => "git cat-file",
        Some("fetch") => "git fetch",
        Some("for-each-ref") => "git for-each-ref",
        Some("init") => "git init",
        Some("ls-remote") => "git ls-remote",
        Some("ls-tree") => "git ls-tree",
        Some("push") => "git push",
        Some("rev-list") => "git rev-list",
        Some("rev-parse") => "git rev-parse",
        Some("status") => "git status",
        Some("tag") => "git tag",
        Some("update-ref") => "git update-ref",
        _ => "git",
    }
}

pub(crate) fn agent(program: &str, args: &[String]) {
    with_display(|display, now| {
        if let Some(phase) = &display.phase {
            let label = agent_label(program, args, &phase.item);
            display.note(&label, now);
        }
    });
}

fn agent_label(program: &str, args: &[String], item: &str) -> String {
    let program = Path::new(program)
        .file_stem()
        .and_then(|name| name.to_str());
    let Some(name) = [Agent::Claude, Agent::Codex]
        .into_iter()
        .map(Agent::as_str)
        .find(|name| program == Some(*name))
    else {
        return "agent".into();
    };
    let first = args.first().map(String::as_str);
    if first != Some("plugin") {
        return match first {
            Some("--version") => format!("{name} --version"),
            Some("app-server") => format!("{name} app-server"),
            _ => name.into(),
        };
    }
    match args.get(1).map(String::as_str) {
        Some(action @ ("install" | "uninstall" | "add" | "remove")) => {
            let mut label = format!("{name} plugin {action}");
            if let Some(key) = args.get(2)
                && key.split_once('@').is_some_and(|(plugin, market)| {
                    plugin != item
                        && key != item
                        && validate_package_name(plugin)
                        && validate_package_name(market)
                })
            {
                label.push(' ');
                label.push_str(key);
            }
            label
        }
        Some("marketplace") => format!("{name} plugin marketplace"),
        Some("list") => format!("{name} plugin list"),
        Some("validate") => format!("{name} plugin validate"),
        _ => format!("{name} plugin"),
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use tests::assert_paused;
