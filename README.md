# dslp

`dslp` is a pure-Rust frontend for embedding S-expression DSLs in host
applications. It reads source text, expands aliases, validates forms against a
host-defined schema, and returns validated AST nodes for the host to lower.

It is not a Lisp interpreter for DSL users. The evaluator in `src/eval.rs` is an
internal tool hosts can use when they want runtime expressions.

## Pipeline

```text
source text
  -> reader::read()
  -> SyntaxExpander::expand()
  -> validate::validate()
  -> ProcessResult { exprs, diagnostics }
```

## Quick Start

```rust
use dslp::{DslCompiler, FormArgs, schema::Kind};

let mut compiler = DslCompiler::new();
compiler.schema.form("greet")
    .arg("name", Kind::Symbol)
    .optional("times", Kind::Int);

let result = compiler.process("(greet world 3)");
assert!(!result.has_errors());

let form = compiler.schema.get_form("greet").unwrap();
let args = FormArgs::parse(form, &result.exprs[0]).unwrap();

assert_eq!(args.sym("name"), Some("world"));
assert_eq!(args.int("times"), Some(3));
```

## Examples

```bash
cargo run --example ui_to_html
cargo run --example game_rules
```

## Development

```bash
cargo test
cargo build --features wasm --target wasm32-unknown-unknown
```

## Core API

- `DslCompiler::process(src)` parses, expands, and validates source text.
- `DslSchema` defines valid forms, positional args, optional args, keyword args,
  and body/rest args.
- `FormArgs` provides typed access to validated form arguments.
- `format_diagnostics(src, diagnostics)` renders parse and validation errors.
