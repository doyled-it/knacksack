use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

use super::*;

pub(in crate::output::screen) struct FakeTerminal {
    pub(in crate::output::screen) writes: Arc<Mutex<Vec<Vec<u8>>>>,
    pub(in crate::output::screen) size: (u16, u16),
    pub(in crate::output::screen) events: VecDeque<io::Result<Event>>,
    pub(in crate::output::screen) fail_hide: bool,
}

impl FakeTerminal {
    pub(in crate::output::screen) fn new(
        size: (u16, u16),
        events: impl IntoIterator<Item = Event>,
    ) -> Self {
        Self {
            writes: Arc::default(),
            size,
            events: events.into_iter().map(Ok).collect(),
            fail_hide: false,
        }
    }
}

impl Terminal for FakeTerminal {
    fn size(&self) -> io::Result<(u16, u16)> {
        Ok(self.size)
    }

    fn read_event(&mut self) -> io::Result<Event> {
        self.events
            .pop_front()
            .unwrap_or_else(|| Err(io::Error::other("end of script")))
    }

    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.writes.lock().unwrap().push(bytes.to_vec());
        if self.fail_hide && bytes == b"\x1b[?25l" {
            return Err(io::Error::other("hide failed"));
        }
        Ok(())
    }

    fn enable_raw_mode(&mut self) -> io::Result<()> {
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
