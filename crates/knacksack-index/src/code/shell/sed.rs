use std::{iter::Peekable, str::CharIndices};

type Cursor<'a> = Peekable<CharIndices<'a>>;

pub(super) enum Effect<'a> {
    Read(&'a str),
    Write(&'a str),
    Unfollowed,
}

pub(super) enum OptionKind<'a> {
    InPlace,
    Expression(&'a str),
    File(&'a str),
}

pub(super) fn option(text: &str) -> Option<OptionKind<'_>> {
    if let Some(long) = text.strip_prefix("--") {
        let (name, operand) = long.split_once('=').unwrap_or((long, ""));
        return match name {
            "in-place" => Some(OptionKind::InPlace),
            "expression" => Some(OptionKind::Expression(operand)),
            "file" => Some(OptionKind::File(operand)),
            _ => None,
        };
    }
    let flags = text.strip_prefix('-')?;
    flags.char_indices().find_map(|(offset, flag)| match flag {
        'i' => Some(OptionKind::InPlace),
        'e' => Some(OptionKind::Expression(&flags[offset + 1..])),
        'f' => Some(OptionKind::File(&flags[offset + 1..])),
        _ => None,
    })
}

pub(super) fn scan(mut script: &str, mut observe: impl FnMut(Effect<'_>)) {
    while !script.is_empty() {
        script = script.trim_start_matches(|ch: char| ch.is_whitespace() || ";{}".contains(ch));
        let mut command = script.char_indices().peekable();
        for _ in 0..2 {
            if command.next_if(|(_, ch)| *ch == '/').is_some() {
                delimited(&mut command, '/');
            } else if command.next_if(|(_, ch)| *ch == '\\').is_some() {
                if let Some((_, separator)) = command.next() {
                    delimited(&mut command, separator);
                }
            } else {
                command.next_if(|(_, ch)| *ch == '$');
                command.next_if(|(_, ch)| matches!(ch, '+' | '~'));
                while command
                    .next_if(|(_, ch)| ch.is_ascii_digit() || *ch == '~')
                    .is_some()
                {}
            }
            while command
                .next_if(|(_, ch)| matches!(ch, ' ' | '\t'))
                .is_some()
            {}
            if command.next_if(|(_, ch)| *ch == ',').is_none() {
                break;
            }
        }
        while command
            .next_if(|(_, ch)| matches!(ch, ' ' | '\t' | '!'))
            .is_some()
        {}
        match command.next().map(|(_, ch)| ch) {
            Some('s' | 'y') => {
                if let Some((_, separator)) = command.next()
                    && delimited(&mut command, separator)
                    && delimited(&mut command, separator)
                {
                    while let Some((_, flag)) = command.next_if(|(_, ch)| !";\n}".contains(*ch)) {
                        match flag {
                            'e' => observe(Effect::Unfollowed),
                            'w' => {
                                observe(Effect::Write(path_operand(script, &mut command)));
                                break;
                            }
                            _ => {}
                        }
                    }
                }
            }
            Some('w' | 'W') => observe(Effect::Write(path_operand(script, &mut command))),
            Some('r' | 'R') => observe(Effect::Read(path_operand(script, &mut command))),
            Some('e') => {
                observe(Effect::Unfollowed);
                path_operand(script, &mut command);
            }
            Some('#' | 'a' | 'i' | 'c') => {
                path_operand(script, &mut command);
            }
            Some('{' | '}' | '\n' | ';') => {}
            Some(_) => while command.next_if(|(_, ch)| !";\n}".contains(*ch)).is_some() {},
            None => return,
        }
        script = unconsumed(script, &mut command);
    }
}

fn delimited(chars: &mut Cursor<'_>, separator: char) -> bool {
    while let Some((_, ch)) = chars.next() {
        if ch == separator {
            return true;
        }
        if ch == '\\' {
            chars.next();
        }
    }
    false
}

fn path_operand<'a>(script: &'a str, chars: &mut Cursor<'a>) -> &'a str {
    let rest = unconsumed(script, chars);
    while chars.next_if(|(_, ch)| *ch != '\n').is_some() {}
    let end = rest.find('\n').unwrap_or(rest.len());
    rest[..end].trim()
}

fn unconsumed<'a>(script: &'a str, chars: &mut Cursor<'a>) -> &'a str {
    &script[chars.peek().map_or(script.len(), |(offset, _)| *offset)..]
}
