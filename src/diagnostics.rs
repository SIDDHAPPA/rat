#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub line: usize,
    pub col: usize,
    pub file: u32,
}

impl Span {
    pub fn new(start: usize, end: usize, line: usize, col: usize) -> Self {
        Self {
            start,
            end,
            line,
            col,
            file: 0,
        }
    }

    pub fn with_file(mut self, file: u32) -> Self {
        self.file = file;
        self
    }

    pub fn dummy() -> Self {
        Self {
            start: 0,
            end: 0,
            line: 1,
            col: 1,
            file: 0,
        }
    }

    pub fn merge(self, other: Span) -> Self {
        if self.start <= other.start {
            Self {
                start: self.start,
                end: self.end.max(other.end),
                line: self.line,
                col: self.col,
                file: self.file,
            }
        } else {
            Self {
                start: other.start,
                end: self.end.max(other.end),
                line: other.line,
                col: other.col,
                file: self.file,
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SourceMap {
    pub files: Vec<(String, String)>,
}

impl SourceMap {
    pub fn add(&mut self, name: impl Into<String>, src: impl Into<String>) -> u32 {
        let id = self.files.len() as u32;
        self.files.push((name.into(), src.into()));
        id
    }

    pub fn get(&self, file: u32) -> (&str, &str) {
        self.files
            .get(file as usize)
            .map(|(n, s)| (n.as_str(), s.as_str()))
            .unwrap_or(("<unknown>", ""))
    }
}

pub fn render_with(diag: &Diagnostic, map: &SourceMap) -> String {
    let (filename, src) = map.get(diag.span.file);
    render(diag, src, filename)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub message: String,
    pub span: Span,
    pub help: Option<String>,
    pub notes: Vec<String>,
}

impl Diagnostic {
    pub fn new(message: impl Into<String>, span: Span) -> Self {
        Self {
            message: message.into(),
            span,
            help: None,
            notes: Vec::new(),
        }
    }

    pub fn with_help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }

    /// Adds `help`, if there is any.
    pub fn with_help_from(mut self, help: Option<String>) -> Self {
        self.help = help.or(self.help);
        self
    }

    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }
}

pub fn render(diag: &Diagnostic, src: &str, filename: &str) -> String {
    let mut out = String::new();
    out.push_str(&format!("error: {}\n", diag.message));
    out.push_str(&format!(
        "  --> {}:{}:{}\n",
        filename, diag.span.line, diag.span.col
    ));

    let lines: Vec<&str> = src.split('\n').collect();
    let line_idx = diag.span.line.saturating_sub(1);
    let line_num_str = diag.span.line.to_string();
    let pad = " ".repeat(line_num_str.len());

    let line_text = lines.get(line_idx).copied().unwrap_or("");
    let line_text = line_text.strip_suffix('\r').unwrap_or(line_text);

    out.push_str(&format!(" {} |\n", pad));
    out.push_str(&format!(" {} | {}\n", line_num_str, line_text));

    let col_idx = diag.span.col.saturating_sub(1);
    let caret_len = if diag.span.end > diag.span.start {
        let raw_len = diag.span.end - diag.span.start;
        // Clamp to remaining visible characters on this line.
        let line_chars = line_text.chars().count();
        let remaining = line_chars.saturating_sub(col_idx).max(1);
        raw_len.min(remaining).max(1)
    } else {
        1
    };

    out.push_str(&format!(
        " {} | {}{}\n",
        pad,
        " ".repeat(col_idx),
        "^".repeat(caret_len)
    ));

    if let Some(help) = &diag.help {
        out.push_str(&format!(" {} = help: {}\n", pad, help));
    }
    for note in &diag.notes {
        out.push_str(&format!(" {} = note: {}\n", pad, note));
    }
    out
}

pub fn levenshtein(a: &str, b: &str) -> usize {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    let m = a_chars.len();
    let n = b_chars.len();
    if m == 0 {
        return n;
    }
    if n == 0 {
        return m;
    }
    let mut prev: Vec<usize> = (0..=n).collect();
    let mut curr = vec![0usize; n + 1];
    for i in 1..=m {
        curr[0] = i;
        for j in 1..=n {
            let cost = if a_chars[i - 1] == b_chars[j - 1] {
                0
            } else {
                1
            };
            curr[j] = (prev[j] + 1)
                .min(curr[j - 1] + 1)
                .min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[n]
}

pub fn find_similar<'a>(name: &str, candidates: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let mut best: Option<(&str, usize)> = None;
    for cand in candidates {
        if cand == name {
            continue;
        }
        let d = levenshtein(name, cand);
        if d <= 2 && best.map(|(_, bd)| d < bd).unwrap_or(true) {
            best = Some((cand, d));
        }
    }
    best.map(|(c, _)| c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_formats_diagnostic_with_caret_and_help() {
        let src = "def main():\n    n = 1\n    total = n + \"x\"\n";
        let start = src.find("n + \"x\"").unwrap();
        let end = start + "n + \"x\"".len();
        let diag = Diagnostic::new("can't add `int` and `str`", Span::new(start, end, 3, 13))
            .with_help("convert with str(n)");
        let rendered = render(&diag, src, "examples/bad.rat");
        let expected = "\
error: can't add `int` and `str`
  --> examples/bad.rat:3:13
   |
 3 |     total = n + \"x\"
   |             ^^^^^^^
   = help: convert with str(n)
";
        assert_eq!(rendered, expected);
    }
}
