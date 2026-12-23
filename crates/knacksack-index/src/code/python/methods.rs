use std::ops::Range;

use super::{
    LimitReached, Reader, Reason, Value,
    table::{self, Call},
};

enum McpServer {
    FastMcp,
    LowLevel,
}

impl Reader<'_, '_, '_> {
    pub(super) fn method_chain(
        &mut self,
        receiver: Range<usize>,
        first: usize,
        end: usize,
        line: usize,
    ) -> Result<(), LimitReached> {
        if self.is_call(end) {
            let start = receiver.start;
            self.method(start..end - 2, end - 1, end, line)?;
            self.remember_call(end, start);
        } else if self.tokens.mark(end, b'[') && self.tokens.name(first).is_some_and(effect_method)
        {
            self.uncertain(Reason::ComputedAccess, line);
        }
        Ok(())
    }

    pub(super) fn method(
        &mut self,
        receiver: Range<usize>,
        method: usize,
        open: usize,
        line: usize,
    ) -> Result<(), LimitReached> {
        let name = self.tokens.name(method).unwrap_or_default();
        if (effect_method(name)
            || matches!(
                name,
                "execute"
                    | "executemany"
                    | "executescript"
                    | "request"
                    | "get"
                    | "post"
                    | "put"
                    | "patch"
                    | "delete"
                    | "head"
                    | "options"
                    | "upload_file"
                    | "upload_fileobj"
                    | "put_object"
                    | "get_object"
                    | "download_file"
                    | "download_fileobj"
            ))
            && let Some((kind, constructor)) = self.receiver_kind(receiver.clone(), 0)?
        {
            if kind == "@aws"
                && matches!(
                    name,
                    "upload_file"
                        | "upload_fileobj"
                        | "put_object"
                        | "get_object"
                        | "download_file"
                        | "download_fileobj"
                )
            {
                let service = self.argument(constructor, 0, "service_name")?;
                let service = self.operand(service)?.into_text().filter(|name| {
                    !name.is_empty()
                        && name.bytes().all(|byte| {
                            byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'
                        })
                });
                let host =
                    service.map(|name| format!("{name}.amazonaws.com (AWS region endpoint)"));
                self.output.findings.hosts.push(super::Finding::new(
                    host.as_deref().unwrap_or(super::UNKNOWN_HOST),
                    self.file,
                    line,
                ));
                return Ok(());
            }
            let qualified = format!("{kind}.{name}");
            if self.call(&qualified, receiver.start, open, line)? {
                return Ok(());
            }
        }
        if name == "get"
            && receiver.len() == 1
            && let Some(local @ ("environ" | "env" | "environment")) =
                self.tokens.name(receiver.start)
        {
            if self.is_parameter(local, receiver.start) {
                self.uncertain(Reason::EnvironmentPassedIn, line);
            } else {
                let key = self.argument(open, 0, "key")?;
                self.environment(key, line)?;
            }
        }
        let server = if matches!(name, "run" | "run_sse_async" | "run_streamable_http_async") {
            self.mcp_server(receiver.clone())?
        } else {
            None
        };
        if matches!(server, Some(McpServer::LowLevel)) && name == "run" {
            // The caller supplies the protocol streams. Their transport is read
            // at its own call site, and the handlers are read with the file.
            return Ok(());
        }
        if matches!(server, Some(McpServer::FastMcp)) {
            let transport = self.argument(open, 0, "transport")?;
            if name != "run" {
                self.network(name, open, line)?;
            } else if let Some(transport) = transport {
                match self.operand(Some(transport))?.into_text().as_deref() {
                    Some("stdio") => {}
                    Some("sse" | "streamable-http" | "http") => self.network(name, open, line)?,
                    _ => self.uncertain(Reason::ComputedAccess, line),
                }
            }
            return Ok(());
        }
        if !effect_method(name)
            && !matches!(
                name,
                "read_text" | "read_bytes" | "rglob" | "glob" | "iterdir" | "walk"
            )
        {
            return Ok(());
        }
        // A chain can revisit the same receiver tokens at each subsequent call.
        self.budget.spend(receiver.len() + 1)?;
        let rule = table::rule(&format!("@path.{name}"));
        let value = self.value(receiver.clone(), true, 0)?;
        let (Some(rule), Value::Path(path)) = (rule, value) else {
            // str.replace and bytes.replace require a second positional argument.
            let string_replace = name == "replace"
                && self
                    .tokens
                    .arguments(open)
                    .take(2)
                    .filter(|(keyword, _)| keyword.is_none())
                    .count()
                    == 2;
            if effect_method(name) && !string_replace && !self.known_string(receiver)? {
                self.uncertain(Reason::ComputedAccess, line);
            }
            return Ok(());
        };
        if path.is_none() && matches!(rule, Call::WritePath | Call::MovePath) {
            self.uncertain(Reason::ComputedAccess, line);
            return Ok(());
        }
        match rule {
            Call::PathOpen => self.open(path.as_deref(), false, open, 0, line)?,
            Call::ReadPath => self.read(path.as_deref(), line),
            Call::WritePath => self.write(path.as_deref(), line),
            Call::MovePath => {
                self.write(path.as_deref(), line);
                self.write_argument(open, 0, &["target"], line)?;
            }
            _ => {}
        }
        Ok(())
    }

    fn receiver_kind(
        &mut self,
        receiver: Range<usize>,
        depth: usize,
    ) -> Result<Option<(&'static str, usize)>, LimitReached> {
        if depth >= 4 || receiver.is_empty() {
            return Ok(None);
        }
        self.budget.spend(1)?;
        let range = if receiver.len() == 1 {
            let Some(name) = self.tokens.name(receiver.start) else {
                return Ok(None);
            };
            self.bindings
                .constant(name, receiver.start)
                .unwrap_or(receiver)
        } else {
            receiver
        };
        let Some(first) = self.tokens.name(range.start) else {
            return Ok(None);
        };
        let open = self.tokens.chain(range.start);
        if self.tokens.name(open.saturating_sub(1)) == Some("cursor")
            && self.tokens.mark(open, b'(')
            && self.tokens.close(open) == range.end.checked_sub(1)
            && open >= range.start + 3
        {
            return self.receiver_kind(range.start..open - 2, depth + 1);
        }
        let Some(close) = self.tokens.close(open) else {
            return Ok(None);
        };
        if !self.tokens.mark(open, b'(') {
            return Ok(None);
        }
        let name = self.resolved_name(range.start, open, first)?;
        let kind = match name.as_ref() {
            "sqlite3.connect"
                if self.tokens.name(close + 2) == Some("cursor")
                    && self.tokens.mark(close + 1, b'.')
                    && self.tokens.mark(close + 3, b'(')
                    && self.tokens.close(close + 3) == range.end.checked_sub(1) =>
            {
                return Ok(Some(("@sqlite", open)));
            }
            _ if Some(close) != range.end.checked_sub(1) => return Ok(None),
            "zipfile.ZipFile" | "zipfile.PyZipFile" => "@zip",
            "tarfile.open" | "tarfile.TarFile" | "tarfile.TarFile.open" => "@tar",
            "urllib.request.build_opener" | "urllib.request.OpenerDirector" => "@opener",
            "urllib3.PoolManager" | "urllib3.ProxyManager" => "@urllib3",
            "aiohttp.ClientSession" => "@aiohttp",
            "socket.socket" => "@socket",
            "boto3.client" | "boto3.resource" => "@aws",
            "paramiko.SSHClient" => "@paramiko",
            "webbrowser.get" => "@browser",
            "rich.console.Console" => "@console",
            "sqlite3.connect" => "@sqlite",
            "asyncio.get_event_loop" | "asyncio.get_running_loop" | "asyncio.new_event_loop" => {
                "loop"
            }
            _ => return Ok(None),
        };
        Ok(Some((kind, open)))
    }

    fn known_string(&mut self, receiver: Range<usize>) -> Result<bool, LimitReached> {
        if receiver.is_empty() {
            return Ok(false);
        }
        self.budget.spend(1)?;
        if receiver.len() == 1 {
            return Ok(matches!(self.value(receiver, true, 0)?, Value::Text(..)));
        }
        let start = receiver.start;
        let end = self.tokens.chain(start);
        if self.tokens.close(end) == receiver.end.checked_sub(1)
            && self.tokens.mark(end, b'(')
            && self.tokens.name(start).is_some()
        {
            let name =
                self.resolved_name(start, end, self.tokens.name(start).unwrap_or_default())?;
            if matches!(name.as_ref(), "str" | "repr" | "ascii" | "json.dumps") {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn mcp_server(&mut self, receiver: Range<usize>) -> Result<Option<McpServer>, LimitReached> {
        let range = if receiver.len() == 1 {
            let Some(name) = self.tokens.name(receiver.start) else {
                return Ok(None);
            };
            self.bindings
                .constant(name, receiver.start)
                .unwrap_or(receiver)
        } else {
            receiver
        };
        let Some(first) = self.tokens.name(range.start) else {
            return Ok(None);
        };
        let open = self.tokens.chain(range.start);
        if !self.tokens.mark(open, b'(') || self.tokens.close(open) != range.end.checked_sub(1) {
            return Ok(None);
        }
        Ok(
            match self.resolved_name(range.start, open, first)?.as_ref() {
                "mcp.server.fastmcp.FastMCP" | "fastmcp.FastMCP" | "fastmcp.server.FastMCP" => {
                    Some(McpServer::FastMcp)
                }
                "mcp.server.Server"
                | "mcp.server.lowlevel.Server"
                | "mcp.server.lowlevel.server.Server" => Some(McpServer::LowLevel),
                _ => None,
            },
        )
    }
}

fn effect_method(name: &str) -> bool {
    matches!(
        name,
        "system"
            | "popen"
            | "run"
            | "call"
            | "check_call"
            | "check_output"
            | "Popen"
            | "urlopen"
            | "open"
            | "write_text"
            | "write_bytes"
            | "unlink"
            | "rmdir"
            | "mkdir"
            | "touch"
            | "rename"
            | "replace"
            | "symlink_to"
            | "hardlink_to"
            | "extractall"
            | "extract"
            | "connect"
            | "connect_ex"
            | "send"
            | "sendall"
            | "create_connection"
            | "create_server"
            | "create_datagram_endpoint"
            | "create_unix_connection"
            | "create_unix_server"
            | "open_new"
            | "open_new_tab"
            | "save_html"
            | "save_text"
            | "save_svg"
            | "pager"
            | "load_extension"
    )
}
