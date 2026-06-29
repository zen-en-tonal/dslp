/// UI DSL: S-expression markup lowered to an HTML string.
///
///   cargo run --example ui_to_html
///
/// This example shows the pure lowering path — no eval engine involved.
/// The schema validates structure; the host renders it.
use dslp::{DslCompiler, Expr, format_diagnostics, scan_kv, schema::Kind};

const SRC: &str = r#"
(page
  (div :class "container"
    (h1 "Hello from dslp!")
    (p "Build " (span :class "bold" "typed") " DSLs in Rust.")
    (ul
      (li "Schema validation")
      (li "Typo hints")
      (li "Custom validators"))
    (button :id "cta" :class "primary" "Get started")))
"#;

// All HTML elements share the same form shape: optional :key "val" attribute
// pairs, followed by body children (text or nested elements).
const ELEMENTS: &[&str] = &[
    "page", "div", "span", "p", "h1", "h2", "h3", "ul", "ol", "li", "button", "a", "img", "section",
];

fn main() {
    let mut compiler = DslCompiler::new();
    for tag in ELEMENTS {
        compiler.schema.form(tag).body(Kind::Any);
    }

    let result = compiler.process(SRC);
    if result.has_errors() {
        eprint!("{}", format_diagnostics(SRC, &result.diagnostics));
        std::process::exit(1);
    }

    for expr in &result.exprs {
        println!("{}", render(expr, 0));
    }
}

// ── Rendering ─────────────────────────────────────────────────────────────────

fn render(expr: &Expr, depth: usize) -> String {
    // Text node.
    if let Some(s) = expr.as_str() {
        return escape(s);
    }

    let Some((tag, args)) = expr.form_parts() else {
        return String::new();
    };

    // `page` is a transparent root — render children directly.
    if tag == "page" {
        return args
            .iter()
            .map(|e| render(e, depth))
            .collect::<Vec<_>>()
            .join("\n");
    }

    let (kv, children) = scan_kv(args);
    let open = if kv.is_empty() {
        format!("<{tag}>")
    } else {
        let attrs = kv
            .iter()
            .filter_map(|(k, v)| Some(format!("{k}=\"{}\"", escape(v.as_str()?))))
            .collect::<Vec<_>>()
            .join(" ");
        format!("<{tag} {attrs}>")
    };

    // Inline: any text among children means mixed content — render flat.
    if children.is_empty() || children.iter().any(|e| e.as_str().is_some()) {
        let inner: String = children.iter().map(|e| render(e, 0)).collect();
        return format!("{}{open}{inner}</{tag}>", indent(depth));
    }

    // Block: render each child on its own indented line.
    let inner = children
        .iter()
        .map(|e| render(e, depth + 1))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "{}{open}\n{inner}\n{}</{tag}>",
        indent(depth),
        indent(depth)
    )
}

fn indent(depth: usize) -> String {
    "  ".repeat(depth)
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
