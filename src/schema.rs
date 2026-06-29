use crate::ast::Expr;
use crate::diagnostic::Diagnostic;
use std::collections::HashMap;

/// The expected syntactic kind of a form argument.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Symbol,
    Keyword,
    Str,
    /// 64-bit integer literal.
    Int,
    /// 64-bit float literal.
    Float,
    /// Any numeric literal (integer or float).
    Num,
    /// Parenthesized list.
    List,
    /// Any expression; skips recursive DSL sub-form validation.
    /// Use this for arguments that contain eval-engine code rather than nested DSL forms.
    Any,
}

/// A single named argument slot in a [`FormDef`].
#[derive(Clone, Debug)]
pub struct ArgDef {
    pub name: &'static str,
    pub kind: Kind,
}

/// Context passed to per-form validator closures.
pub struct ValidatorContext<'a> {
    pub schema: &'a DslSchema,
}

type ValidatorFn =
    Box<dyn for<'a> Fn(&Expr, &ValidatorContext<'a>) -> Result<(), Diagnostic> + Send + Sync>;

/// The parsed descriptor for one DSL form, built via [`FormBuilder`].
pub struct FormDef {
    pub name: &'static str,
    /// Required positional arguments, consumed left-to-right.
    pub args: Vec<ArgDef>,
    /// Optional positional arguments, consumed after required ones.
    /// Consumption stops when a [`Kind::Keyword`] node is encountered.
    pub optional_args: Vec<ArgDef>,
    /// Keyword arguments (`:name value` pairs), order-independent.
    pub key_args: Vec<ArgDef>,
    /// If `Some`, the form accepts a variadic body of that kind after all other args.
    pub variadic_body: Option<Kind>,
    pub(crate) validator: Option<ValidatorFn>,
}

/// Registry of all known DSL forms.
pub struct DslSchema {
    pub(crate) forms: HashMap<&'static str, FormDef>,
}

impl DslSchema {
    pub fn new() -> Self {
        Self {
            forms: HashMap::new(),
        }
    }

    /// Register a new form and return a [`FormBuilder`] to configure its argument structure.
    ///
    /// # Example
    /// ```rust
    /// # use dslp::schema::{DslSchema, Kind};
    /// let mut schema = DslSchema::new();
    /// schema.form("draw")
    ///     .arg("shape", Kind::Symbol)
    ///     .optional("label", Kind::Str)
    ///     .key("color", Kind::Keyword)
    ///     .body(Kind::Any);
    /// ```
    pub fn form(&mut self, name: &'static str) -> FormBuilder<'_> {
        self.forms.insert(
            name,
            FormDef {
                name,
                args: Vec::new(),
                optional_args: Vec::new(),
                key_args: Vec::new(),
                variadic_body: None,
                validator: None,
            },
        );
        FormBuilder { schema: self, name }
    }

    /// Attach a custom validator closure to an already-registered form.
    /// Called after the schema-driven checks pass; return `Err(Diagnostic)` to report failures.
    pub fn validator<F>(&mut self, name: &'static str, f: F)
    where
        F: for<'a> Fn(&Expr, &ValidatorContext<'a>) -> Result<(), Diagnostic>
            + Send
            + Sync
            + 'static,
    {
        if let Some(form) = self.forms.get_mut(name) {
            form.validator = Some(Box::new(f));
        }
    }

    /// Returns the names of all registered forms.
    pub fn known_forms(&self) -> Vec<&str> {
        self.forms.keys().copied().collect()
    }

    /// Look up a registered form definition by name.
    pub fn get_form(&self, name: &str) -> Option<&FormDef> {
        self.forms.get(name)
    }
}

impl Default for DslSchema {
    fn default() -> Self {
        Self::new()
    }
}

/// Fluent builder returned by [`DslSchema::form`].
pub struct FormBuilder<'a> {
    schema: &'a mut DslSchema,
    name: &'static str,
}

impl<'a> FormBuilder<'a> {
    /// Add a required positional argument.
    pub fn arg(self, name: &'static str, kind: Kind) -> Self {
        if let Some(form) = self.schema.forms.get_mut(self.name) {
            form.args.push(ArgDef { name, kind });
        }
        self
    }

    /// Add an optional positional argument.
    /// Consumption stops if a keyword is encountered before this slot is reached.
    pub fn optional(self, name: &'static str, kind: Kind) -> Self {
        if let Some(form) = self.schema.forms.get_mut(self.name) {
            form.optional_args.push(ArgDef { name, kind });
        }
        self
    }

    /// Add a variadic rest argument (`&rest` / `&body` style).
    /// Equivalent to [`body`](Self::body) with an explicit name (for documentation).
    pub fn rest(self, name: &'static str, kind: Kind) -> Self {
        self.body_named(name, kind)
    }

    /// Add an unnamed variadic body.
    pub fn body(self, kind: Kind) -> Self {
        self.body_named("_", kind)
    }

    fn body_named(self, _name: &'static str, kind: Kind) -> Self {
        if let Some(form) = self.schema.forms.get_mut(self.name) {
            form.variadic_body = Some(kind);
        }
        self
    }

    /// Add a keyword argument (`:name value` pair, order-independent).
    pub fn key(self, name: &'static str, kind: Kind) -> Self {
        if let Some(form) = self.schema.forms.get_mut(self.name) {
            form.key_args.push(ArgDef { name, kind });
        }
        self
    }
}
