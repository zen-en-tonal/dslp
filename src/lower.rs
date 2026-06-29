use crate::ast::{Expr, ExprKind, Number};
use crate::diagnostic::Diagnostic;
use crate::schema::{DslSchema, FormDef};
use std::collections::HashMap;

/// Context passed to [`Lower`] implementations.
pub struct LoweringContext<'s> {
    pub src: &'s str,
    pub schema: &'s DslSchema,
}

/// Convert a validated [`Expr`] into a host domain type.
///
/// Implement this on any type for each form you want to lower, then call it on
/// the `exprs` returned by [`ProcessResult`](crate::ProcessResult).
pub trait Lower<T> {
    fn lower(&self, expr: &Expr, ctx: &LoweringContext<'_>) -> Result<T, Diagnostic>;
}

// ── FormArgs ───────────────────────────────────────────────────────────────────

/// Typed accessor for the arguments of a validated form expression.
///
/// Parses a single [`Expr`] according to its [`FormDef`] so that host lowering
/// code can extract named values without manually re-scanning the argument list.
///
/// Mirrors the schema's `.arg()` / `.optional()` / `.key()` / `.body()` layout.
///
/// # Example
///
/// ```rust
/// # use dslp::{DslCompiler, FormArgs, schema::Kind};
/// # let mut compiler = DslCompiler::new();
/// # compiler.schema.form("rule")
/// #     .arg("name", Kind::Symbol)
/// #     .optional("priority", Kind::Int)
/// #     .key("when", Kind::Any)
/// #     .body(Kind::Any);
/// # let result = compiler.process("(rule boss-fight 10 :when (alive? boss) (spawn \"loot\"))");
/// let form = compiler.schema.get_form("rule").unwrap();
/// let fa   = FormArgs::parse(form, &result.exprs[0]).unwrap();
///
/// let name:     &str = fa.sym("name").unwrap();
/// let priority: i64  = fa.int("priority").unwrap_or(0);
/// // fa.key("when")  → Option<&Expr>
/// // fa.body()       → &[&Expr]
/// ```
pub struct FormArgs<'e> {
    args: HashMap<&'static str, &'e Expr>, // required + optional args, by name
    keys: HashMap<&'static str, &'e Expr>, // keyword args, by name
    body_exprs: Vec<&'e Expr>,
}

impl<'e> FormArgs<'e> {
    /// Parse `expr` according to `form`.
    ///
    /// Returns `None` only if `expr` is not a list (which cannot happen for an
    /// expression that passed schema validation).
    pub fn parse(form: &FormDef, expr: &'e Expr) -> Option<Self> {
        let ExprKind::List(items) = &expr.node else {
            return None;
        };
        let raw = &items[1..]; // skip head symbol
        let mut idx = 0;
        let mut args: HashMap<&'static str, &'e Expr> = HashMap::new();

        // Required positional
        for arg_def in &form.args {
            if let Some(e) = raw.get(idx) {
                args.insert(arg_def.name, e);
            }
            idx += 1;
        }

        // Optional positional — stop early at any keyword (same rule as the validator)
        for arg_def in &form.optional_args {
            match raw.get(idx) {
                Some(e) if !matches!(&e.node, ExprKind::Keyword(_)) => {
                    args.insert(arg_def.name, e);
                    idx += 1;
                }
                _ => break,
            }
        }

        // Remaining: scan for :key val pairs; everything else is a body form
        let remaining = &raw[idx..];
        let mut keys: HashMap<&'static str, &'e Expr> = HashMap::new();
        let mut body_exprs = Vec::new();
        let mut i = 0;

        while i < remaining.len() {
            match &remaining[i].node {
                ExprKind::Keyword(k) => {
                    if let Some(kd) = form.key_args.iter().find(|kd| kd.name == k.as_str()) {
                        if let Some(val) = remaining.get(i + 1) {
                            keys.insert(kd.name, val);
                        }
                        i += 2;
                    } else {
                        i += 2; // skip unknown key pair
                    }
                }
                _ => {
                    body_exprs.push(&remaining[i]);
                    i += 1;
                }
            }
        }

        Some(Self {
            args,
            keys,
            body_exprs,
        })
    }

    // ── Raw access ─────────────────────────────────────────────────────────────

    /// Get a required or optional argument by name as a raw [`Expr`].
    /// Returns `None` if the argument was optional and not supplied.
    pub fn get(&self, name: &str) -> Option<&'e Expr> {
        self.args.get(name).copied()
    }

    /// Get a keyword argument by name as a raw [`Expr`].
    /// Returns `None` if the keyword was absent in the source.
    pub fn key(&self, name: &str) -> Option<&'e Expr> {
        self.keys.get(name).copied()
    }

    /// Body forms (everything after positional and keyword arguments).
    pub fn body(&self) -> &[&'e Expr] {
        &self.body_exprs
    }

    // ── Typed helpers ──────────────────────────────────────────────────────────

    /// Extract a `Symbol` argument as `&str`.
    pub fn sym(&self, name: &str) -> Option<&str> {
        match &self.get(name)?.node {
            ExprKind::Symbol(s) => Some(s),
            _ => None,
        }
    }

    /// Extract an `Int` argument as `i64`.
    pub fn int(&self, name: &str) -> Option<i64> {
        match &self.get(name)?.node {
            ExprKind::Num(Number::Int(n)) => Some(*n),
            _ => None,
        }
    }

    /// Extract a `Str` argument as `&str`.
    pub fn str_val(&self, name: &str) -> Option<&str> {
        match &self.get(name)?.node {
            ExprKind::Str(s) => Some(s),
            _ => None,
        }
    }

    /// Extract a `Keyword` argument as `&str` (without the leading colon).
    pub fn keyword_val(&self, name: &str) -> Option<&str> {
        match &self.get(name)?.node {
            ExprKind::Keyword(k) => Some(k),
            _ => None,
        }
    }
}

// ── scan_kv ────────────────────────────────────────────────────────────────────

/// Scan `args` for `:keyword value` pairs and separate them from body expressions.
///
/// Returns `(pairs, body)` where each pair is `(key_str, value_expr)`.  Use this
/// when the schema registers a form with `body(Kind::Any)` and open-ended keyword
/// attributes (e.g. HTML elements, config nodes) rather than declared `.key()` args.
///
/// Consumption is identical to the validator: a keyword not immediately followed
/// by another expression is skipped.
///
/// # Example
///
/// ```rust
/// # use dslp::{DslCompiler, schema::Kind};
/// # use dslp::lower::scan_kv;
/// # let mut c = DslCompiler::new();
/// # c.schema.form("div").body(Kind::Any);
/// # let r = c.process(r#"(div :class "box" (p "hi"))"#);
/// let (_, args) = r.exprs[0].form_parts().unwrap();
/// let (kv, body) = scan_kv(args);
/// assert_eq!(kv[0].0, "class");
/// assert_eq!(kv[0].1.as_str(), Some("box"));
/// assert_eq!(body.len(), 1);
/// ```
pub fn scan_kv(args: &[Expr]) -> (Vec<(&str, &Expr)>, Vec<&Expr>) {
    let mut pairs = Vec::new();
    let mut body = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if let Some(k) = args[i].as_keyword() {
            if let Some(val) = args.get(i + 1) {
                pairs.push((k, val));
                i += 2;
                continue;
            }
        }
        body.push(&args[i]);
        i += 1;
    }
    (pairs, body)
}
