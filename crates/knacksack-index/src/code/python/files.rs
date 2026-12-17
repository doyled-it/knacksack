use std::ops::Range;

use super::{Finding, LimitReached, Reader, Reason, UNKNOWN_PATH, Value, sensitive_path, shell};

impl Reader<'_, '_, '_> {
    pub(super) fn open(
        &mut self,
        path: Option<&str>,
        open: usize,
        mode_pos: usize,
        line: usize,
    ) -> Result<(), LimitReached> {
        let mode = self.argument(open, mode_pos, "mode")?;
        if let Some(mode) = mode {
            match self.value(mode, true, 0)? {
                Value::Text(mode, _) if mode.contains(['w', 'a', 'x', '+']) => {
                    self.write(path, line);
                    if mode.contains('+') {
                        self.read(path, line);
                    }
                }
                Value::Text(..) => self.read(path, line),
                _ => self.uncertain(Reason::ComputedAccess, line),
            }
        } else {
            self.read(path, line);
        }
        Ok(())
    }

    pub(super) fn open_descriptor(&mut self, open: usize, line: usize) -> Result<(), LimitReached> {
        let file = self.argument(open, 0, "path")?;
        let path = self.operand(file)?.into_text();
        let flags = self.argument(open, 1, "flags")?;
        match flags
            .map(|range| self.descriptor_flags(range, 0))
            .transpose()?
            .flatten()
        {
            Some((writes, reads)) => {
                if writes {
                    self.write(path.as_deref(), line);
                }
                if reads {
                    self.read(path.as_deref(), line);
                }
            }
            None => self.uncertain(Reason::ComputedAccess, line),
        }
        Ok(())
    }

    fn descriptor_flags(
        &mut self,
        range: Range<usize>,
        depth: usize,
    ) -> Result<Option<(bool, bool)>, LimitReached> {
        if range.is_empty() || depth >= shell::MAX_DEPTH {
            return Ok(None);
        }
        let mut at = range.start;
        let mut writes = false;
        let mut write_only = false;
        while at < range.end {
            self.budget.spend(1)?;
            if let Some(close) = self.tokens.close(at)
                && self.tokens.mark(at, b'(')
                && close < range.end
            {
                let Some((writes_here, reads_here)) =
                    self.descriptor_flags(at + 1..close, depth + 1)?
                else {
                    return Ok(None);
                };
                writes |= writes_here;
                write_only |= !reads_here;
                at = close + 1;
            } else if self.tokens.name(at).is_some() {
                let end = self.tokens.chain(at);
                let flag = self.bindings.resolved(self.tokens, at, end, self.budget)?;
                match flag.as_ref() {
                    "os.O_WRONLY" => {
                        writes = true;
                        write_only = true;
                    }
                    "os.O_RDWR" | "os.O_APPEND" | "os.O_CREAT" | "os.O_TRUNC" | "os.O_TMPFILE" => {
                        writes = true;
                    }
                    "os.O_RDONLY" | "os.O_CLOEXEC" | "os.O_BINARY" | "os.O_TEXT"
                    | "os.O_NONBLOCK" | "os.O_NDELAY" | "os.O_NOFOLLOW" | "os.O_DIRECTORY"
                    | "os.O_EXCL" | "os.O_SYNC" | "os.O_DSYNC" | "os.O_RSYNC" | "os.O_DIRECT"
                    | "os.O_NOCTTY" | "os.O_LARGEFILE" | "os.O_PATH" => {}
                    _ => return Ok(None),
                }
                at = end;
            } else {
                return Ok(None);
            }
            if at == range.end {
                return Ok(Some((writes, !write_only)));
            }
            if !self.tokens.mark(at, b'|') {
                return Ok(None);
            }
            at += 1;
        }
        Ok(None)
    }

    pub(super) fn open_database(
        &mut self,
        name: &str,
        open: usize,
        line: usize,
    ) -> Result<(), LimitReached> {
        let file = self.argument_any(open, 0, &["database", "filename", "file"])?;
        let path = self.operand(file)?.into_text();
        if name == "sqlite3.connect" {
            match path.as_deref() {
                Some("" | ":memory:") => {}
                Some(path) if path.starts_with("file:") => {
                    self.uncertain(Reason::ComputedAccess, line);
                }
                path => self.write(path, line),
            }
        } else {
            let flag = self.argument(open, 1, "flag")?;
            let mode = if flag.is_some() {
                self.operand(flag)?.into_text()
            } else {
                match name {
                    "dbm.open" | "dbm.sqlite3.open" => Some("r".into()),
                    "shelve.open" | "dbm.dumb.open" => Some("c".into()),
                    _ => None,
                }
            };
            match mode.as_deref() {
                Some("r") => self.read(path.as_deref(), line),
                Some("w" | "c" | "n") => self.write(path.as_deref(), line),
                _ => self.uncertain(Reason::ComputedAccess, line),
            }
        }
        Ok(())
    }

    pub(super) fn write_argument(
        &mut self,
        open: usize,
        index: usize,
        names: &[&str],
        line: usize,
    ) -> Result<(), LimitReached> {
        let argument = self.argument_any(open, index, names)?;
        if let Some(range) = &argument
            && self.tokens.name(range.start).is_some()
            && self.tokens.chain(range.start) == range.end
            && matches!(
                self.bindings
                    .resolved(self.tokens, range.start, range.end, self.budget)?
                    .as_ref(),
                "sys.stdout" | "sys.stderr" | "sys.stdout.buffer" | "sys.stderr.buffer"
            )
        {
            return Ok(());
        }
        let path = self.operand(argument)?.into_text();
        self.write(path.as_deref(), line);
        Ok(())
    }

    pub(super) fn write(&mut self, path: Option<&str>, line: usize) {
        self.output.findings.writes.push(Finding::new(
            path.unwrap_or(UNKNOWN_PATH),
            self.file,
            line,
        ));
    }

    pub(super) fn read(&mut self, path: Option<&str>, line: usize) {
        if let Some(path) = path {
            if matches!(path, "/proc/self/environ" | "/proc/thread-self/environ") {
                self.uncertain(Reason::ReadsWholeEnvironment, line);
            }
            if sensitive_path(path) {
                self.output
                    .findings
                    .reads
                    .push(Finding::new(path, self.file, line));
            }
        } else {
            self.uncertain(Reason::ComputedAccess, line);
        }
    }
}
