use std::ops::Range;

use super::{Finding, LimitReached, Reader};

impl<'a> Reader<'a, '_> {
    pub(super) fn environment_call(
        &mut self,
        function: usize,
        open: usize,
        end: usize,
    ) -> Result<(), LimitReached> {
        let syntax = self.syntax;
        // Only summarize short local declarations. Each call still scans its
        // own arguments, and every function body gets the normal full reading.
        let params = function + 2 + usize::from(syntax.is(function + 1, "*"));
        let Some(close) = syntax.close(params, "(") else {
            return Ok(());
        };
        let body = close + 1;
        let Some(body_end) = syntax.close(body, "{").filter(|end| end - params <= 128) else {
            return Ok(());
        };
        for (arg, param) in syntax
            .range_arg(open, end)
            .zip(syntax.range_arg(params, close))
        {
            self.budget.spend(1)?;
            if syntax.is(arg.start, "...") || syntax.is(param.start, "...") {
                break;
            }
            let Some(name) = syntax.word(param.start) else {
                continue;
            };
            let (target, end, _) = self.reference(arg.start, 0)?;
            if !target.is_env() || end != arg.end {
                continue;
            }
            let names = self.environment_names(name, body + 1..body_end)?;
            if let Some(names) = names {
                self.environment_argument(arg)?;
                for (name, line) in names {
                    self.output
                        .findings
                        .env
                        .push(Finding::new(name, self.file, line));
                }
            }
        }
        Ok(())
    }

    pub(super) fn environment_names(
        &mut self,
        parameter: &str,
        body: Range<usize>,
    ) -> Result<Option<Vec<(&'a str, usize)>>, LimitReached> {
        let syntax = self.syntax;
        let mut names = Vec::new();
        for at in body {
            self.budget.spend(1)?;
            if ["arguments", "function", "=>", "class", "eval", "with"]
                .iter()
                .any(|word| syntax.is(at, word))
            {
                return Ok(None);
            }
            if syntax.word(at) == Some(parameter) {
                let member =
                    at + 1 + usize::from(syntax.is(at + 1, "?.") && syntax.is(at + 2, "["));
                let Some((name, _)) = syntax.member(member) else {
                    return Ok(None);
                };
                names.push((name, syntax.0[at].line));
            }
        }
        Ok(Some(names))
    }
}
