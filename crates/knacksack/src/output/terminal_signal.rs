//! Defer Unix termination signals while a prompt owns the raw terminal.

use std::{io, time::Duration};

pub(super) const POLL_INTERVAL: Duration = if cfg!(unix) {
    Duration::from_millis(50)
} else {
    Duration::from_millis(500)
};

#[cfg(unix)]
use std::sync::{
    Arc, LazyLock, Mutex, MutexGuard, OnceLock, PoisonError,
    atomic::{AtomicBool, Ordering::SeqCst},
};

#[cfg(unix)]
use signal_hook::{
    SigId,
    consts::{SIGHUP, SIGINT, SIGTERM},
    flag, low_level,
};

#[cfg(unix)]
const SIGNALS: [i32; 3] = [SIGTERM, SIGHUP, SIGINT];

#[cfg(unix)]
static RECEIVED: OnceLock<[Arc<AtomicBool>; 3]> = OnceLock::new();

#[cfg(unix)]
static DEFAULT_ENABLED: LazyLock<Arc<AtomicBool>> =
    LazyLock::new(|| Arc::new(AtomicBool::new(true)));

pub(super) struct Guard {
    #[cfg(unix)]
    registrations: Vec<SigId>,
    #[cfg(unix)]
    _exclusive: MutexGuard<'static, ()>,
}

impl Guard {
    #[cfg(unix)]
    pub(super) fn defer() -> io::Result<Self> {
        static EXCLUSIVE: Mutex<()> = Mutex::new(());
        static DEFAULTS: OnceLock<io::Result<()>> = OnceLock::new();
        let exclusive = EXCLUSIVE.lock().unwrap_or_else(PoisonError::into_inner);

        // Unregistering the last action leaves signal-hook's handler installed.
        // Keep default behavior available between raw sessions and in line prompts.
        DEFAULTS
            .get_or_init(|| {
                for signal in SIGNALS {
                    flag::register_conditional_default(signal, Arc::clone(&DEFAULT_ENABLED))?;
                }
                Ok(())
            })
            .as_ref()
            .map_err(io::Error::other)?;

        let mut guard = Self {
            registrations: Vec::with_capacity(SIGNALS.len()),
            _exclusive: exclusive,
        };
        let received = RECEIVED.get_or_init(|| SIGNALS.map(|_| Arc::new(AtomicBool::new(false))));
        for (signal, received) in SIGNALS.into_iter().zip(received) {
            guard
                .registrations
                .push(flag::register(signal, Arc::clone(received))?);
        }
        DEFAULT_ENABLED.store(false, SeqCst);
        Ok(guard)
    }

    #[cfg(not(unix))]
    pub(super) fn defer() -> io::Result<Self> {
        Ok(Self {})
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            if !interrupted() {
                DEFAULT_ENABLED.store(true, SeqCst);
            }
            for id in self.registrations.drain(..) {
                low_level::unregister(id);
            }
        }
    }
}

pub(super) fn interrupted() -> bool {
    #[cfg(unix)]
    return pending().is_some();
    #[cfg(not(unix))]
    false
}

#[cfg(unix)]
fn pending() -> Option<i32> {
    SIGNALS
        .into_iter()
        .zip(RECEIVED.get()?)
        .find_map(|(signal, received)| received.load(SeqCst).then_some(signal))
}

#[cfg(unix)]
pub(crate) fn reraise() {
    if let Some(signal) = pending() {
        let _ = low_level::emulate_default_handler(signal);
    }
}
