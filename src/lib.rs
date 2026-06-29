//! # dslp — S-expression DSL frontend
//!
//! A pure-Rust library for embedding S-expression DSLs in host applications.
//! It is **not** a Lisp interpreter — DSL users write data, not programs.
//! Host code decides what the data means.
//!
//! ## Pipeline
//!
//! ```text
//! source text
//!   │  reader::read()            recursive descent, collects all parse errors
//!   │  SyntaxExpander::expand()  alias rewrite ("on-hit" → "event")
//!   │  validate::validate()      schema-driven arity, kind, keyword checks
//!   └→ ProcessResult { exprs, diagnostics }
//! ```
//!
//! Run the full pipeline with [`DslCompiler::process`].  Lowering — converting
//! [`Expr`] nodes into domain types — is the host's responsibility; see
//! [`FormArgs`] for a typed accessor that eliminates manual scanning boilerplate.
//!
//! ## Quick start
//!
//! ```rust
//! use dslp::{DslCompiler, FormArgs, schema::Kind};
//!
//! let mut compiler = DslCompiler::new();
//! compiler.schema.form("greet")
//!     .arg("name", Kind::Symbol)
//!     .optional("times", Kind::Int);
//!
//! let result = compiler.process("(greet world 3)");
//! assert!(!result.has_errors());
//!
//! let form = compiler.schema.get_form("greet").unwrap();
//! let fa   = FormArgs::parse(form, &result.exprs[0]).unwrap();
//! assert_eq!(fa.sym("name"),  Some("world"));
//! assert_eq!(fa.int("times"), Some(3));
//! ```
//!
//! ## Eval engine
//!
//! An optional CL-style evaluator lives in [`eval`].  It is intended for host
//! applications that embed runtime expressions (conditions, computed values) in
//! their DSL.  DSL *users* never interact with it directly.

pub mod ast;
pub mod diagnostic;
pub mod eval;
pub mod expand;
pub mod lower;
pub mod reader;
pub mod schema;
pub mod span;
pub mod validate;
pub mod wasm;

pub use ast::{Expr, ExprKind, Number};
pub use diagnostic::{Diagnostic, Level, format_diagnostics};
pub use lower::{FormArgs, scan_kv};
pub use schema::FormDef;
pub use span::{Span, Spanned};

use expand::SyntaxExpander;
use schema::DslSchema;

/// Top-level entry point. Owns the schema and expander; runs the full pipeline.
pub struct DslCompiler {
    /// Schema that defines which forms are valid and what their argument structure is.
    pub schema: DslSchema,
    /// Expander that rewrites alias head-symbols to their canonical names before validation.
    pub expander: SyntaxExpander,
}

impl DslCompiler {
    pub fn new() -> Self {
        Self {
            schema: DslSchema::new(),
            expander: SyntaxExpander::new(),
        }
    }

    /// Register `from` as an alias for `to` (e.g. `"on-hit"` → `"event"`).
    /// Applied before validation, so the schema only needs to know the canonical name.
    pub fn alias(&mut self, from: impl Into<String>, to: impl Into<String>) {
        self.expander.alias(from, to);
    }

    /// Parse, expand, and validate `src`. Always returns a result — errors are
    /// accumulated in [`ProcessResult::diagnostics`] rather than returned as `Err`.
    pub fn process(&self, src: &str) -> ProcessResult {
        match reader::read(src) {
            Err(diagnostics) => ProcessResult {
                exprs: Vec::new(),
                diagnostics,
            },
            Ok(exprs) => {
                let exprs = self.expander.expand(exprs);
                let diagnostics = validate::validate(&exprs, &self.schema);
                ProcessResult { exprs, diagnostics }
            }
        }
    }
}

impl Default for DslCompiler {
    fn default() -> Self {
        Self::new()
    }
}

/// Output of [`DslCompiler::process`].
pub struct ProcessResult {
    /// Validated AST nodes, one per top-level form in the source.
    /// Present even when diagnostics contains errors; hosts may inspect partial results.
    pub exprs: Vec<Expr>,
    /// All parse and validation diagnostics. May be empty.
    pub diagnostics: Vec<Diagnostic>,
}

impl ProcessResult {
    /// Returns `true` if any diagnostic has [`Level::Error`] severity.
    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(|d| d.level == Level::Error)
    }
}
