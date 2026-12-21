//! Defer Unix termination signals while a prompt owns the raw terminal.

use std::{io, time::Duration};

pub(super) const POLL_INTERVAL: Duration = if cfg!(unix) {
    Duration::from_millis(50)
} else {
    Duration::from_millis(500)
};

#[cfg(unix)]
use std::{
    os::unix::net::UnixDatagram,
    sync::{
        Arc, LazyLock, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicBool, AtomicI32, Ordering::SeqCst},
    },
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
static FIRST_RECEIVED: AtomicI32 = AtomicI32::new(0);

#[cfg(unix)]
static NOTIFIED: OnceLock<Arc<AtomicBool>> = OnceLock::new();

#[cfg(unix)]
static INBOX: Mutex<Option<UnixDatagram>> = Mutex::new(None);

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
    pub(super) fn defer() -> io::Result<Option<Self>> {
        static EXCLUSIVE: Mutex<()> = Mutex::new(());
        static DEFAULTS: OnceLock<io::Result<()>> = OnceLock::new();
        let exclusive = EXCLUSIVE.lock().unwrap_or_else(PoisonError::into_inner);
        if interrupted() {
            return Ok(None);
        }

        // Unregistering the last action leaves signal-hook's handler installed.
        // Keep default behavior available between raw sessions and in line prompts.
        // Registering the prompt handler replaces an inherited SIG_IGN.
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
            registrations: Vec::with_capacity(2 * SIGNALS.len()),
            _exclusive: exclusive,
        };
        let directory = tempfile::tempdir()?;
        let address = directory.path().join("inbox");
        let receiver = UnixDatagram::bind(&address)?;
        receiver.set_nonblocking(true)?;
        let notified = NOTIFIED.get_or_init(|| Arc::new(AtomicBool::new(false)));
        for signal in SIGNALS {
            // The socket address identifies which signal queued each notification.
            let sender = UnixDatagram::bind(directory.path().join(signal.to_string()))?;
            sender.connect(&address)?;
            guard
                .registrations
                .push(low_level::pipe::register(signal, sender)?);
            guard
                .registrations
                .push(flag::register(signal, Arc::clone(notified))?);
        }
        // Socket registration can send empty probe datagrams before the guard is armed.
        while receiver.recv(&mut [0]).is_ok() {}
        // Keep the connected sockets alive without leaving paths on signal exit.
        directory.close()?;
        *INBOX.lock().unwrap_or_else(PoisonError::into_inner) = Some(receiver);
        DEFAULT_ENABLED.store(false, SeqCst);
        Ok(Some(guard))
    }

    #[cfg(not(unix))]
    pub(super) fn defer() -> io::Result<Option<Self>> {
        Ok(Some(Self {}))
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            DEFAULT_ENABLED.store(true, SeqCst);
            for id in self.registrations.drain(..) {
                low_level::unregister(id);
            }
            let _ = pending();
            *INBOX.lock().unwrap_or_else(PoisonError::into_inner) = None;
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
    if !NOTIFIED.get()?.load(SeqCst) {
        return None;
    }
    let inbox = INBOX.lock().unwrap_or_else(PoisonError::into_inner);
    let first = FIRST_RECEIVED.load(SeqCst);
    if first != 0 {
        return Some(first);
    }
    let (_, sender) = inbox.as_ref()?.recv_from(&mut [0]).ok()?;
    let signal = sender.as_pathname()?.file_name()?.to_str()?.parse().ok()?;
    Some(
        FIRST_RECEIVED
            .compare_exchange(0, signal, SeqCst, SeqCst)
            .err()
            .unwrap_or(signal),
    )
}

#[cfg(unix)]
pub(crate) fn reraise() {
    if let Some(signal) = pending() {
        let _ = low_level::emulate_default_handler(signal);
    }
}
