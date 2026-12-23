use std::ops::Range;

use super::{Finding, LimitReached, Reader, Reason, UNKNOWN_PATH, Value, sensitive_path, shell};

impl Reader<'_, '_, '_> {
    pub(super) fn file_input(&mut self, open: usize, line: usize) -> Result<(), LimitReached> {
        let inplace = self.argument(open, 1, "inplace")?;
        let inplace = match inplace {
            None => false,
            Some(range) if range.len() == 1 && self.tokens.name(range.start) == Some("True") => {
                true
            }
            Some(range) if range.len() == 1 && self.tokens.name(range.start) == Some("False") => {
                false
            }
            Some(_) => {
                self.uncertain(Reason::ComputedAccess, line);
                false
            }
        };
        let file = self.argument(open, 0, "files")?;
        match self.operand(file)? {
            Value::List(list) if self.tokens.close(list) != Some(list + 1) => {
                for (_, arg) in self.tokens.arguments(list) {
                    let line = self.argument_line(Some(&arg), line);
                    let path = self.operand(Some(arg))?.into_text();
                    self.file_input_path(path.as_deref(), inplace, line);
                }
            }
            other => self.file_input_path(other.into_text().as_deref(), inplace, line),
        }
        Ok(())
    }

    fn file_input_path(&mut self, path: Option<&str>, inplace: bool, line: usize) {
        if path != Some("-") {
            self.read(path.filter(|path| !path.is_empty()), line);
            if inplace {
                self.write(path, line);
            }
        }
    }

    pub(super) fn open(
        &mut self,
        path: Option<&str>,
        transcript: bool,
        open: usize,
        mode_pos: usize,
        line: usize,
    ) -> Result<(), LimitReached> {
        let read = |reader: &mut Self| {
            if transcript {
                reader.sensitive_read(super::super::tables::TRANSCRIPT, line);
            } else {
                reader.read(path, line);
            }
        };
        let mode = self.argument(open, mode_pos, "mode")?;
        if let Some(mode) = mode {
            match self.value(mode, true, 0)? {
                Value::Text(mode, _) if mode.contains(['w', 'a', 'x', '+']) => {
                    self.write(path, line);
                    if mode.contains('+') {
                        read(self);
                    }
                }
                Value::Text(..) => read(self),
                _ => self.uncertain(Reason::ComputedAccess, line),
            }
        } else {
            read(self);
        }
        Ok(())
    }

    pub(super) fn open_descriptor(&mut self, open: usize, line: usize) -> Result<(), LimitReached> {
        let file = self.argument(open, 0, "path")?;
        let line = self.argument_line(file.as_ref(), line);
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
        let line = self.argument_line(file.as_ref(), line);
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

    pub(super) fn make_archive(&mut self, open: usize, line: usize) -> Result<(), LimitReached> {
        let base = self.argument(open, 0, "base_name")?;
        let base_line = self.argument_line(base.as_ref(), line);
        let format = self.argument(open, 1, "format")?;
        let base = self.operand(base)?.into_text();
        let format = self.operand(format)?.into_text();
        let extension = match format.as_deref() {
            Some("zip") => Some(".zip"),
            Some("tar") => Some(".tar"),
            Some("gztar") => Some(".tar.gz"),
            Some("bztar") => Some(".tar.bz2"),
            Some("xztar") => Some(".tar.xz"),
            Some("zstdtar") => Some(".tar.zst"),
            _ => None,
        };
        if let (Some(base), Some(extension)) = (base, extension) {
            self.budget.spend(base.len() + extension.len())?;
            self.write(Some(&format!("{base}{extension}")), base_line);
        } else {
            self.write(None, base_line);
        }
        for (index, keyword) in [(2, "root_dir"), (3, "base_dir")] {
            if let Some(value) = self.argument(open, index, keyword)? {
                let line = self.argument_line(Some(&value), line);
                let path = self.operand(Some(value))?.into_text();
                self.read(path.as_deref(), line);
            }
        }
        Ok(())
    }

    pub(super) fn sql_statement(&mut self, open: usize, line: usize) -> Result<(), LimitReached> {
        let sql = self.argument(open, 0, "sql")?;
        let sql = self.operand(sql)?.into_text();
        let mut words = sql.as_deref().unwrap_or_default().split_whitespace();
        match words.next() {
            Some(verb) if verb.eq_ignore_ascii_case("ATTACH") => self.write(None, line),
            Some(verb)
                if verb.eq_ignore_ascii_case("SELECT")
                    && words
                        .next()
                        .is_some_and(|word| word.bytes().all(|byte| byte.is_ascii_digit()))
                    && words.next().is_none() => {}
            _ => self.uncertain(Reason::ComputedAccess, line),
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
        let line = self.argument_line(argument.as_ref(), line);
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
            let absolute_home = absolute_home_suffix(path);
            if sensitive_path(path)
                || absolute_home
                    .filter(|suffix| !suffix.is_empty())
                    .is_some_and(|suffix| sensitive_path(&format!("~/{suffix}")))
            {
                self.sensitive_read(path, line);
            } else if ((path.starts_with(['/', '~']) || path.starts_with("$HOME/"))
                && path.contains(['*', '?', '[']))
                || path.split('/').any(|part| part == "..")
                || absolute_home.is_some_and(only_dots_and_slashes)
                || home_root(path)
                || (path.starts_with('/') && only_dots_and_slashes(path))
            {
                self.uncertain(Reason::ComputedAccess, line);
            }
        } else {
            self.uncertain(Reason::ComputedAccess, line);
        }
    }

    pub(super) fn sensitive_read(&mut self, path: &str, line: usize) {
        self.output
            .findings
            .reads
            .push(Finding::new(path, self.file, line));
    }
}

fn home_root(path: &str) -> bool {
    let (root, tail) = path.split_once('/').unwrap_or((path, ""));
    (root.starts_with('~') || matches!(root, "$HOME" | "${HOME}")) && only_dots_and_slashes(tail)
}

fn only_dots_and_slashes(path: &str) -> bool {
    path.split('/').all(|part| matches!(part, "" | "."))
}

fn absolute_home_suffix(path: &str) -> Option<&str> {
    let path = path.strip_prefix('/')?;
    let (first, rest) = path.split_once('/').unwrap_or((path, ""));
    let rest = rest.trim_start_matches('/');
    match first {
        "root" => Some(rest),
        "home" | "Users" if !rest.is_empty() => Some(
            rest.split_once('/')
                .map_or("", |(_, tail)| tail.trim_start_matches('/')),
        ),
        _ => None,
    }
}
