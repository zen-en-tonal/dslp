use crate::ast::{Expr, ExprKind};
use crate::span::Spanned;
use std::collections::HashMap;

/// Rewrites head-symbol aliases to their canonical names before validation.
///
/// This lets DSL authors write short or domain-specific names (`on-hit`) while
/// the schema only needs to know the canonical name (`event`).  Original spans
/// are preserved so diagnostics still point to the alias in source.
pub struct SyntaxExpander {
    aliases: HashMap<String, String>,
}

impl SyntaxExpander {
    pub fn new() -> Self {
        Self {
            aliases: HashMap::new(),
        }
    }

    /// Register `from` as an alias that will be rewritten to `to`.
    pub fn alias(&mut self, from: impl Into<String>, to: impl Into<String>) {
        self.aliases.insert(from.into(), to.into());
    }

    /// Recursively rewrite all head-symbol aliases in `exprs`.
    pub fn expand(&self, exprs: Vec<Expr>) -> Vec<Expr> {
        exprs.into_iter().map(|e| self.expand_expr(e)).collect()
    }

    fn expand_expr(&self, expr: Expr) -> Expr {
        let ExprKind::List(mut items) = expr.node else {
            return expr;
        };
        items = items.into_iter().map(|e| self.expand_expr(e)).collect();
        if let Some(head) = items.first_mut() {
            if let ExprKind::Symbol(name) = &head.node {
                if let Some(canonical) = self.aliases.get(name) {
                    head.node = ExprKind::Symbol(canonical.clone());
                }
            }
        }
        Spanned::new(ExprKind::List(items), expr.span)
    }
}

impl Default for SyntaxExpander {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reader;

    #[test]
    fn test_alias_rewrite() {
        let exprs = reader::read("(on-hit (damage 10))").unwrap();
        let mut exp = SyntaxExpander::new();
        exp.alias("on-hit", "event");
        let result = exp.expand(exprs);
        let ExprKind::List(items) = &result[0].node else {
            panic!()
        };
        assert!(matches!(&items[0].node, ExprKind::Symbol(s) if s == "event"));
    }
}
