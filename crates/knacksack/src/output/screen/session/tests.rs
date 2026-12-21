use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

use super::*;

pub(in crate::output) struct FakeTerminal {
    pub(in crate::output) writes: Arc<Mutex<Vec<Vec<u8>>>>,
    pub(in crate::output::screen) size: (u16, u16),
    pub(in crate::output::screen) events: VecDeque<io::Result<Event>>,
    pub(in crate::output::screen) fail_hide: bool,
    pub(in crate::output) fail_size: bool,
    pub(in crate::output::screen) pending: VecDeque<Event>,
    pub(in crate::output::screen) size_after_start: Option<(u16, u16)>,
    pub(in crate::output::screen) hang_up: bool,
    pub(in crate::output) fail_draw: bool,
}

impl FakeTerminal {
    pub(in crate::output) fn new(
        size: (u16, u16),
        events: impl IntoIterator<Item = Event>,
    ) -> Self {
        Self {
            writes: Arc::default(),
            size,
            events: events.into_iter().map(Ok).collect(),
            fail_hide: false,
            fail_size: false,
            pending: VecDeque::new(),
            size_after_start: None,
            hang_up: false,
            fail_draw: false,
        }
    }
}

impl Terminal for FakeTerminal {
    fn size(&self) -> io::Result<(u16, u16)> {
        if self.fail_size {
            Err(io::Error::other("size unavailable"))
        } else {
            Ok(self.size)
        }
    }

    fn poll_event(&mut self, timeout: Duration) -> io::Result<Option<Event>> {
        if let Some(event) = self.pending.pop_front() {
            return Ok(Some(event));
        }
        if timeout.is_zero() {
            return Ok(None);
        }
        if self.hang_up {
            self.fail_size = true;
            return Ok(None);
        }
        self.events
            .pop_front()
            .unwrap_or_else(|| Err(io::Error::other("end of script")))
            .map(Some)
    }

    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.writes.lock().unwrap().push(bytes.to_vec());
        if self.fail_hide && bytes == b"\x1b[?25l" {
            return Err(io::Error::other("hide failed"));
        }
        if self.fail_draw && bytes.starts_with(b"\x1b[2J") {
            return Err(io::Error::other("draw failed"));
        }
        Ok(())
    }

    fn enable_raw_mode(&mut self) -> io::Result<()> {
        if let Some(size) = self.size_after_start {
            self.size = size;
        }
        self.write(b"raw on")
    }

    fn restoration(&self) -> impl FnMut(Restore) -> io::Result<()> + Send + 'static {
        let writes = Arc::clone(&self.writes);
        move |step| {
            let bytes = match step {
                Restore::Write(bytes) => bytes,
                Restore::DisableRawMode => b"raw off",
            };
            writes.lock().unwrap().push(bytes.to_vec());
            Ok(())
        }
    }
}
