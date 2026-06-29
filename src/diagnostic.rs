use crate::span::Span;

/// Severity level of a [`Diagnostic`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
    Note,
}

/// A located message produced by the reader or validator.
#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub level: Level,
    pub message: String,
    /// Byte range in the source that this diagnostic points to.
    pub span: Span,
    /// Optional suggestion shown below the underline, e.g. `"did you mean \`damage\`?"`.
    pub hint: Option<String>,
}

impl Diagnostic {
    pub fn error(message: impl Into<String>, span: Span) -> Self {
        Self {
            level: Level::Error,
            message: message.into(),
            span,
            hint: None,
        }
    }

    pub fn warning(message: impl Into<String>, span: Span) -> Self {
        Self {
            level: Level::Warning,
            message: message.into(),
            span,
            hint: None,
        }
    }

    /// Attach a hint string (shown after the underline in formatted output).
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

/// Format `diagnostics` as an annotated source listing suitable for stderr.
///
/// Each entry looks like:
/// ```text
/// error: unknown form `damge`
///   --> 3:4
///    |
/// 3  |   (damge 10)
///    |    ^^^^^ did you mean `damage`?
/// ```
pub fn format_diagnostics(src: &str, diagnostics: &[Diagnostic]) -> String {
    let mut out = String::new();
    for diag in diagnostics {
        let (line, col, line_text) = line_col(src, diag.span.start);
        let level_str = match diag.level {
            Level::Error => "error",
            Level::Warning => "warning",
            Level::Note => "note",
        };
        out.push_str(&format!(
            "{}: {}\n  --> {}:{}\n   |\n{:<3}|   {}\n   |   ",
            level_str, diag.message, line, col, line, line_text
        ));
        let underline_len = (diag.span.end - diag.span.start).max(1);
        out.push_str(&" ".repeat(col - 1));
        out.push_str(&"^".repeat(underline_len));
        if let Some(hint) = &diag.hint {
            out.push(' ');
            out.push_str(hint);
        }
        out.push('\n');
    }
    out
}

/// Return the candidate from `candidates` with the smallest edit distance to
/// `word`, provided that distance is ≤ 3. Returns `None` if no candidate is
/// close enough (prevents spurious "did you mean" hints on completely wrong names).
pub fn closest<'a>(word: &str, candidates: &[&'a str]) -> Option<&'a str> {
    candidates
        .iter()
        .min_by_key(|c| edit_distance(word, c))
        .copied()
        .filter(|c| edit_distance(word, c) <= 3)
}

fn line_col(src: &str, offset: usize) -> (usize, usize, &str) {
    let mut line = 1;
    let mut line_start = 0;
    for (i, c) in src.char_indices() {
        if i >= offset {
            break;
        }
        if c == '\n' {
            line += 1;
            line_start = i + 1;
        }
    }
    let col = offset - line_start + 1;
    let line_end = src[line_start..]
        .find('\n')
        .map(|n| line_start + n)
        .unwrap_or(src.len());
    (line, col, &src[line_start..line_end])
}

fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let (m, n) = (a.len(), b.len());
    let mut dp = vec![vec![0usize; n + 1]; m + 1];
    for i in 0..=m {
        dp[i][0] = i;
    }
    for j in 0..=n {
        dp[0][j] = j;
    }
    for i in 1..=m {
        for j in 1..=n {
            dp[i][j] = if a[i - 1] == b[j - 1] {
                dp[i - 1][j - 1]
            } else {
                1 + dp[i - 1][j].min(dp[i][j - 1]).min(dp[i - 1][j - 1])
            };
        }
    }
    dp[m][n]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_edit_distance() {
        assert_eq!(edit_distance("damage", "damge"), 1);
        assert_eq!(edit_distance("kitten", "sitting"), 3);
    }

    #[test]
    fn test_closest() {
        let candidates = &["damage", "event", "rule"];
        assert_eq!(closest("damge", candidates), Some("damage"));
        assert_eq!(closest("xyz123abc", candidates), None);
    }
}
