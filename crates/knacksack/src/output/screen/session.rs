use std::{
    io::{self, Write},
    panic::{self, PanicHookInfo},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::Duration,
};

use crossterm::{
    event::{self, Event},
    terminal::{disable_raw_mode, enable_raw_mode},
};
use terminal_size::{Height, Width, terminal_size_of};

const ENTER: &[u8] = b"\x1b[?1049h";
const LEAVE: &[u8] = b"\x1b[?1049l";
const HIDE_CURSOR: &[u8] = b"\x1b[?25l";
const SHOW_CURSOR: &[u8] = b"\x1b[?25h";

pub(crate) enum Restore {
    Write(&'static [u8]),
    DisableRawMode,
}

pub(crate) trait Terminal {
    fn size(&self) -> io::Result<(u16, u16)>;
    fn poll_event(&mut self, timeout: Duration) -> io::Result<Option<Event>>;
    fn write(&mut self, bytes: &[u8]) -> io::Result<()>;
    fn enable_raw_mode(&mut self) -> io::Result<()>;
    /// Own the terminal access needed by the panic hook, independently of the reader.
    fn restoration(&self) -> impl FnMut(Restore) -> io::Result<()> + Send + 'static;
}

pub(crate) struct StderrTerminal;

impl StderrTerminal {
    fn write_stderr(bytes: &[u8]) -> io::Result<()> {
        let mut stderr = io::stderr().lock();
        stderr.write_all(bytes)?;
        stderr.flush()
    }
}

impl Terminal for StderrTerminal {
    fn size(&self) -> io::Result<(u16, u16)> {
        terminal_size_of(io::stderr())
            .map(|(Width(width), Height(height))| (width, height))
            .ok_or_else(|| io::Error::other("could not read the terminal size"))
    }

    fn poll_event(&mut self, timeout: Duration) -> io::Result<Option<Event>> {
        if event::poll(timeout)? {
            event::read().map(Some)
        } else {
            Ok(None)
        }
    }

    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        Self::write_stderr(bytes)
    }

    fn enable_raw_mode(&mut self) -> io::Result<()> {
        #[cfg(windows)]
        crossterm::ansi_support::supports_ansi();
        enable_raw_mode()
    }

    fn restoration(&self) -> impl FnMut(Restore) -> io::Result<()> + Send + 'static {
        |step| match step {
            Restore::Write(bytes) => Self::write_stderr(bytes),
            Restore::DisableRawMode => disable_raw_mode(),
        }
    }
}

type Hook = Box<dyn Fn(&PanicHookInfo<'_>) + Send + Sync + 'static>;

struct Cleanup {
    restore: Box<dyn FnMut(Restore) -> io::Result<()> + Send>,
    entered: bool,
}

impl Cleanup {
    fn run(slot: &Mutex<Option<Self>>) -> io::Result<()> {
        let cleanup = slot.lock().unwrap_or_else(PoisonError::into_inner).take();
        let Some(Self {
            mut restore,
            entered,
        }) = cleanup
        else {
            return Ok(());
        };
        let screen = if entered {
            let show = restore(Restore::Write(SHOW_CURSOR));
            let leave = restore(Restore::Write(LEAVE));
            show.and(leave)
        } else {
            Ok(())
        };
        let raw = restore(Restore::DisableRawMode);
        screen.and(raw)
    }
}

pub(super) struct ScreenSession {
    cleanup: Arc<Mutex<Option<Cleanup>>>,
    previous_hook: Option<Arc<Hook>>,
    _exclusive: MutexGuard<'static, ()>,
}

impl ScreenSession {
    pub(super) fn start(terminal: &mut impl Terminal) -> io::Result<Self> {
        // The terminal and the panic hook both belong to the process.
        static EXCLUSIVE: Mutex<()> = Mutex::new(());
        let exclusive = EXCLUSIVE.lock().unwrap_or_else(PoisonError::into_inner);
        let cleanup = Arc::new(Mutex::new(Some(Cleanup {
            restore: Box::new(terminal.restoration()),
            entered: false,
        })));
        let previous_hook = Arc::new(panic::take_hook());
        let hook_cleanup = Arc::clone(&cleanup);
        let chained = Arc::clone(&previous_hook);
        let owner = thread::current().id();
        panic::set_hook(Box::new(move |info| {
            if thread::current().id() == owner {
                let _ = Cleanup::run(&hook_cleanup);
            }
            chained(info);
        }));
        let session = Self {
            cleanup,
            previous_hook: Some(previous_hook),
            _exclusive: exclusive,
        };

        terminal.enable_raw_mode()?;
        // The write may fail after sending part of the escape sequence.
        if let Some(cleanup) = session
            .cleanup
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_mut()
        {
            cleanup.entered = true;
        }
        terminal.write(ENTER)?;
        terminal.write(HIDE_CURSOR)?;
        Ok(session)
    }

    pub(super) fn finish(&mut self) -> io::Result<()> {
        let result = Cleanup::run(&self.cleanup);
        if let Some(previous) = self.previous_hook.take() {
            let restore_hook = move || {
                drop(panic::take_hook());
                let hook = Arc::try_unwrap(previous)
                    .unwrap_or_else(|previous| Box::new(move |info| previous(info)));
                panic::set_hook(hook);
            };
            if thread::panicking() {
                // The panic API rejects changes from the unwinding thread.
                if let Ok(reset) = thread::Builder::new().spawn(restore_hook) {
                    let _ = reset.join();
                }
            } else {
                restore_hook();
            }
        }
        result
    }
}

impl Drop for ScreenSession {
    fn drop(&mut self) {
        let _ = self.finish();
    }
}

#[cfg(test)]
pub(in crate::output) mod tests;
