# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Commands

```bash
cargo test                          # run all tests
cargo test eval::tests::test_let    # run one test by path
cargo run                           # smoke-test the game-event example in main.rs
cargo build --features wasm --target wasm32-unknown-unknown  # wasm build
```

## What this is

A pure-Rust S-expression **DSL frontend** — not a Lisp interpreter. The job is: read S-exprs → validate against a host-defined schema → hand validated AST to the host. No eval surface is exposed to DSL users; the CL-style eval engine (`eval.rs`) is a separate, internal tool for the library developer.

## Pipeline

```
src text
  ↓  reader::read()          — recursive descent, byte-offset Spans, collects all errors
  ↓  SyntaxExpander::expand() — alias rewrite (e.g. "on-hit" → "event"), preserves spans
  ↓  validate::validate()    — schema-driven: arity, kinds, optional/key args, typo hints
  →  ProcessResult { exprs: Vec<Expr>, diagnostics: Vec<Diagnostic> }
```

`DslCompiler` in `lib.rs` owns the schema and expander and runs this pipeline via `.process(src)`.

Lowering is not in the pipeline — hosts implement `trait Lower<T>` themselves and call it on the validated `exprs`.

## Schema API (host side)

```rust
schema.form("draw")
    .arg("shape", Kind::Symbol)       // required positional
    .optional("label", Kind::Str)     // may be omitted
    .rest("items", Kind::Any)         // &rest / &body — variadic
    .key("color", Kind::Keyword)      // :color :red style keyword arg
    .key("size", Kind::Int);
```

`Kind` variants: `Symbol`, `Keyword`, `Str`, `Int`, `Float`, `Num`, `List`, `Any`.

Custom per-form validators: `schema.validator("name", |expr, ctx| { ... Ok(()) })`.

## Eval engine (`eval.rs`)

Internal CL-style evaluator for library/tooling use. Forms: `def`/`defvar`, `let`/`let*`, `defun`, `fn`/`lambda`, `if`, `cond`, `and`, `or`, `progn`/`begin`, `->` (thread-first), `quote`, arithmetic, comparison, list ops (`map`, `filter`, `reduce`, `cons`, `car`/`first`, `cdr`/`rest`, `nth`, `append`, `reverse`, `push`, `member`), `print`.

Lambda lists support `&optional`, `&rest`/`&body`, `&key`, `&whole` — parsed by `parse_lambda_list`, bound by `bind_lambda_list`.

`Value::Symbol` (from `quote`) is distinct from `Value::Str` (string literal).

Named recursion works: `defun` injects the function into its own call env via `apply_named`.

## Key types

- `Expr = Spanned<ExprKind>` — every AST node carries a byte-offset `Span`
- `ExprKind`: `Symbol`, `Keyword` (`:foo`), `Str`, `Num(Int|Float)`, `List`
- `Diagnostic` carries `level`, `message`, `span`, optional `hint` (typo suggestion via Levenshtein in `diagnostic.rs`)

## Wasm

Feature-gated: `--features wasm`. `wasm.rs` exposes `dslp_parse(src) -> String`. Schema-from-JS is deferred.
