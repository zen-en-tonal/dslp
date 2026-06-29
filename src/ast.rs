use crate::span::Spanned;

/// A numeric literal: either a 64-bit integer or a 64-bit float.
#[derive(Clone, Debug, PartialEq)]
pub enum Number {
    Int(i64),
    Float(f64),
}

/// The syntactic kind of an [`Expr`] node.
#[derive(Clone, Debug)]
pub enum ExprKind {
    /// Unquoted identifier, e.g. `player-hp` or `draw`.
    Symbol(String),
    /// Keyword (leading colon), e.g. `:color` — stored without the colon.
    Keyword(String),
    /// String literal, e.g. `"hello"`.
    Str(String),
    /// Numeric literal.
    Num(Number),
    /// Parenthesized list, e.g. `(draw circle :color :red)`.
    List(Vec<Expr>),
}

/// A span-annotated AST node.  Every node produced by the reader carries a
/// [`Span`](crate::span::Span) pointing to its exact byte range in the source.
pub type Expr = Spanned<ExprKind>;

impl Spanned<ExprKind> {
    // ── Typed accessors ────────────────────────────────────────────────────────

    /// `&str` if this node is a [`Symbol`](ExprKind::Symbol).
    pub fn as_sym(&self) -> Option<&str> {
        if let ExprKind::Symbol(s) = &self.node {
            Some(s)
        } else {
            None
        }
    }
    /// `&str` if this node is a [`Str`](ExprKind::Str).
    pub fn as_str(&self) -> Option<&str> {
        if let ExprKind::Str(s) = &self.node {
            Some(s)
        } else {
            None
        }
    }
    /// `&str` (without leading colon) if this node is a [`Keyword`](ExprKind::Keyword).
    pub fn as_keyword(&self) -> Option<&str> {
        if let ExprKind::Keyword(k) = &self.node {
            Some(k)
        } else {
            None
        }
    }
    /// Slice if this node is a [`List`](ExprKind::List).
    pub fn as_list(&self) -> Option<&[Expr]> {
        if let ExprKind::List(v) = &self.node {
            Some(v)
        } else {
            None
        }
    }

    // ── Form helpers ───────────────────────────────────────────────────────────

    /// If this node is a list whose first element is a symbol, return
    /// `(head_symbol, remaining_args)`.  The universal entry point for lowering.
    ///
    /// ```rust
    /// # use dslp::{DslCompiler, schema::Kind};
    /// # let mut c = DslCompiler::new();
    /// # c.schema.form("h1").body(Kind::Any);
    /// # let r = c.process(r#"(h1 "title")"#);
    /// let (tag, args) = r.exprs[0].form_parts().unwrap();
    /// assert_eq!(tag, "h1");
    /// assert_eq!(args[0].as_str(), Some("title"));
    /// ```
    pub fn form_parts(&self) -> Option<(&str, &[Expr])> {
        let ExprKind::List(items) = &self.node else {
            return None;
        };
        let tag = items.first()?.as_sym()?;
        Some((tag, &items[1..]))
    }
}
