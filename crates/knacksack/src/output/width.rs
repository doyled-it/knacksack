use unicode_width::UnicodeWidthStr;

pub fn decide_width(columns_env: Option<&str>, terminal: Option<usize>) -> usize {
    columns_env
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|&width| width > 0)
        .or(terminal)
        .unwrap_or(80)
}

pub fn wrap_width(width: usize) -> usize {
    width.clamp(20, 100)
}

pub fn wrap(text: &str, width: usize, first_indent: &str, rest_indent: &str) -> Vec<String> {
    let mut words = text.split_whitespace();
    let Some(first_word) = words.next() else {
        return Vec::new();
    };

    let mut lines = Vec::new();
    let mut line = format!("{first_indent}{first_word}");
    let mut line_width = first_indent.width() + first_word.width();
    let rest_indent_width = rest_indent.width();

    for word in words {
        let word_width = word.width();
        if line_width + 1 + word_width <= width {
            line.push(' ');
            line.push_str(word);
            line_width += 1 + word_width;
        } else {
            lines.push(line);
            line = format!("{rest_indent}{word}");
            line_width = rest_indent_width + word_width;
        }
    }

    lines.push(line);
    lines
}
