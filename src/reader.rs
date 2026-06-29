use crate::ast::{Expr, ExprKind, Number};
use crate::diagnostic::Diagnostic;
use crate::span::{Span, Spanned};

pub fn read(src: &str) -> Result<Vec<Expr>, Vec<Diagnostic>> {
    let mut reader = Reader::new(src);
    let mut exprs = Vec::new();
    let mut errors = Vec::new();

    loop {
        reader.skip_ws();
        if reader.is_done() {
            break;
        }
        match reader.read_expr() {
            Ok(expr) => exprs.push(expr),
            Err(e) => {
                errors.push(e);
                if !reader.is_done() {
                    reader.advance();
                }
            }
        }
    }

    if errors.is_empty() {
        Ok(exprs)
    } else {
        Err(errors)
    }
}

struct Reader<'s> {
    src: &'s str,
    pos: usize,
}

impl<'s> Reader<'s> {
    fn new(src: &'s str) -> Self {
        Self { src, pos: 0 }
    }

    fn is_done(&self) -> bool {
        self.pos >= self.src.len()
    }

    fn peek(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn advance(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }

    fn skip_ws(&mut self) {
        loop {
            while self
                .peek()
                .map(|c| c.is_ascii_whitespace())
                .unwrap_or(false)
            {
                self.advance();
            }
            if self.peek() == Some(';') {
                while self.advance().map(|c| c != '\n').unwrap_or(false) {}
            } else {
                break;
            }
        }
    }

    fn read_expr(&mut self) -> Result<Expr, Diagnostic> {
        let start = self.pos;
        match self.peek() {
            None => Err(Diagnostic::error(
                "unexpected end of input",
                Span::new(start, start),
            )),
            Some('(') => self.read_list(),
            Some('"') => self.read_string(),
            Some(':') => self.read_keyword(),
            Some(c) if c.is_ascii_digit() || (c == '-' && self.peek_next_is_digit()) => {
                self.read_number()
            }
            _ => self.read_symbol(),
        }
    }

    fn peek_next_is_digit(&self) -> bool {
        let mut chars = self.src[self.pos..].chars();
        chars.next();
        chars.next().map(|c| c.is_ascii_digit()).unwrap_or(false)
    }

    fn read_list(&mut self) -> Result<Expr, Diagnostic> {
        let start = self.pos;
        self.advance(); // consume '('
        let mut items = Vec::new();
        loop {
            self.skip_ws();
            match self.peek() {
                None => {
                    return Err(Diagnostic::error(
                        "unclosed `(`",
                        Span::new(start, self.pos),
                    ));
                }
                Some(')') => {
                    self.advance();
                    break;
                }
                _ => items.push(self.read_expr()?),
            }
        }
        Ok(Spanned::new(
            ExprKind::List(items),
            Span::new(start, self.pos),
        ))
    }

    fn read_string(&mut self) -> Result<Expr, Diagnostic> {
        let start = self.pos;
        self.advance(); // consume '"'
        let mut s = String::new();
        loop {
            match self.advance() {
                None => {
                    return Err(Diagnostic::error(
                        "unclosed string",
                        Span::new(start, self.pos),
                    ));
                }
                Some('"') => break,
                Some('\\') => match self.advance() {
                    Some('"') => s.push('"'),
                    Some('\\') => s.push('\\'),
                    Some('n') => s.push('\n'),
                    Some('t') => s.push('\t'),
                    Some('r') => s.push('\r'),
                    Some(c) => s.push(c),
                    None => {
                        return Err(Diagnostic::error(
                            "unexpected end of input after `\\`",
                            Span::new(start, self.pos),
                        ));
                    }
                },
                Some(c) => s.push(c),
            }
        }
        Ok(Spanned::new(ExprKind::Str(s), Span::new(start, self.pos)))
    }

    fn read_number(&mut self) -> Result<Expr, Diagnostic> {
        let start = self.pos;
        let mut s = String::new();
        if self.peek() == Some('-') {
            s.push('-');
            self.advance();
        }
        while let Some(c) = self.peek() {
            if c.is_ascii_digit() || c == '.' || c == 'e' || c == 'E' {
                s.push(c);
                self.advance();
            } else {
                break;
            }
        }
        let span = Span::new(start, self.pos);
        if s.contains('.') || s.contains('e') || s.contains('E') {
            s.parse::<f64>()
                .map(|f| Spanned::new(ExprKind::Num(Number::Float(f)), span))
                .map_err(|_| Diagnostic::error(format!("invalid float `{s}`"), span))
        } else {
            s.parse::<i64>()
                .map(|i| Spanned::new(ExprKind::Num(Number::Int(i)), span))
                .map_err(|_| Diagnostic::error(format!("invalid integer `{s}`"), span))
        }
    }

    fn read_keyword(&mut self) -> Result<Expr, Diagnostic> {
        let start = self.pos;
        self.advance(); // consume ':'
        let mut s = String::new();
        while let Some(c) = self.peek() {
            if c.is_ascii_whitespace() || c == '(' || c == ')' || c == '"' || c == ';' {
                break;
            }
            s.push(c);
            self.advance();
        }
        if s.is_empty() {
            return Err(Diagnostic::error(
                "expected keyword name after `:`",
                Span::new(start, self.pos),
            ));
        }
        Ok(Spanned::new(
            ExprKind::Keyword(s),
            Span::new(start, self.pos),
        ))
    }

    fn read_symbol(&mut self) -> Result<Expr, Diagnostic> {
        let start = self.pos;
        let mut s = String::new();
        while let Some(c) = self.peek() {
            if c.is_ascii_whitespace() || c == '(' || c == ')' || c == '"' || c == ';' {
                break;
            }
            s.push(c);
            self.advance();
        }
        if s.is_empty() {
            let c = self.advance().unwrap_or('?');
            return Err(Diagnostic::error(
                format!("unexpected character `{c}`"),
                Span::new(start, self.pos),
            ));
        }
        Ok(Spanned::new(
            ExprKind::Symbol(s),
            Span::new(start, self.pos),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::{ExprKind, Number};

    #[test]
    fn test_parse_game_event() {
        let src = r#"(event player-hit (damage 10) (play-sound "hit"))"#;
        let exprs = read(src).expect("parse failed");
        assert_eq!(exprs.len(), 1);
        let ExprKind::List(items) = &exprs[0].node else {
            panic!("expected list")
        };
        assert_eq!(items.len(), 4);
    }

    #[test]
    fn test_comment_skipped() {
        let exprs = read("; comment\n(foo bar)").expect("parse failed");
        assert_eq!(exprs.len(), 1);
    }

    #[test]
    fn test_number_types() {
        let src = "(42 -7 3.14)";
        let exprs = read(src).expect("parse failed");
        let ExprKind::List(items) = &exprs[0].node else {
            panic!()
        };
        assert!(matches!(items[0].node, ExprKind::Num(Number::Int(42))));
        assert!(matches!(items[1].node, ExprKind::Num(Number::Int(-7))));
        assert!(matches!(items[2].node, ExprKind::Num(Number::Float(_))));
    }

    #[test]
    fn test_unclosed_list_is_error() {
        assert!(read("(foo bar").is_err());
    }
}
