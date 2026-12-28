//! A module is proved whole when every function that ships in it has a Verus contract. Verus does not check that: a
//! function that loses its contract line only makes it verify less. This test does, for the files in `WHOLE`.
//!
//! It reads the text of a file, so it needs neither Verus nor the feature `verify`. It relies on the shape that
//! `cargo fmt` gives the code:
//!
//! | What | How it is found |
//! |---|---|
//! | A function | The word `fn` and a name, at any depth |
//! | Its contract line | `#[cfg_attr(feature = "verify", verus_spec(...))]` among its attributes. A bare `verus_spec` states no contract |
//! | Test code | The item under `#[cfg(test)]`: it ends before the next line with the same indentation that begins something |
//!
//! It says only that a contract is there, not that the contract says enough or that Verus proves the body.

#![forbid(unsafe_code)]

use std::fs;
use std::path::Path;

/// The files that are proved whole. A module in a file of its own needs its own entry.
const WHOLE: &[&str] = &[
    "src/tree/alloc.rs",
    "src/tree/batch.rs",
    "src/tree/meta.rs",
    "src/wal/ring.rs",
];

#[test]
fn every_function_of_a_whole_module_has_a_contract_line() {
    let mut bad = Vec::new();
    for file in WHOLE {
        let text = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(file)).unwrap();
        let functions = functions(&text);
        assert!(
            !functions.is_empty(),
            "no function found in {file}: the check would pass for nothing"
        );
        for (n, name, contract) in functions {
            if !contract {
                bad.push(format!("{file}:{n}: `{name}`"));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "a function of a module that is proved whole has no contract line:\n{}",
        bad.join("\n")
    );
}

/// The check must see every function that ships, and take nothing else for its contract.
#[test]
fn the_check_sees_every_function_and_its_contract() {
    let contract =
        r#"#[cfg_attr(feature = "verify", verus_spec(r => requires proof::pre(p) ensures proof::post(p, r)))]"#;
    let long = r#"#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(requires proof::pre(p)))]"#;
    for above in [
        contract.to_string(),
        long.to_string(),
        format!("{contract}\n#[inline(never)]"),
        format!("{contract}\n/// What it does."),
    ] {
        let got = functions(&format!("{above}\nfn f() {{}}\n"));
        assert!(matches!(&got[..], [(_, name, true)] if name == "f"), "{above}: {got:?}");
    }
    for above in [
        String::new(),
        r#"#[cfg_attr(feature = "verify", vstd::prelude::verus_spec)]"#.to_string(),
        r#"#[cfg_attr(feature = "verify", verus_verify(external))]"#.to_string(),
        format!("// {contract}"),
        format!("{contract}\nfn other() {{}}\n"),
        format!("{contract}\nconst N: u32 = 1;"),
        // the end of test code, in each form; its contract is not the next function's
        format!("#[cfg(test)]\nmod tests {{\n    {contract}\n    fn t() {{}}\n}}"),
        format!("{contract}\n#[cfg(test)]\nfn t(\n    a: u32,\n) {{\n    g();\n}}"),
        "#[cfg(test)]\nmod tests;".to_string(),
        "#[cfg(test)]\nuse a::b; // for the tests".to_string(),
        "#[cfg(test)]\nconst URL: &str = \"http://x\";".to_string(),
        "#[cfg(test)]\nconst LONG: &str =\n    \"a\";".to_string(),
        "#[cfg(test)]\n#[inline]\nfn t<T>(a: T)\nwhere\n    T: Copy,\n{\n    g();\n}".to_string(),
    ] {
        let got = functions(&format!("{above}\nfn f() {{}}\n"));
        assert!(
            matches!(got.last(), Some((_, name, false)) if name == "f"),
            "{above}: {got:?}"
        );
        assert!(got.iter().all(|(_, name, _)| name != "t"), "test code: {got:?}");
    }
    for code in [
        "pub(super) fn f(p: &[u8]) -> u32 {",
        "pub(crate) const fn f<const N: usize>() {",
        "    pub async fn f(&self) {",
        "unsafe extern \"C\" fn f();",
    ] {
        let got = functions(&format!("\n{code}\n"));
        assert_eq!(got, [(2, "f".to_string(), false)], "{code}");
    }
    for code in ["/// a fn in a comment", "let f: fn(u8) -> u8 = g;", "impl Fn(u8)"] {
        assert_eq!(functions(code), [], "false alarm: {code}");
    }
}

/// The functions that ship in a file: (line number, name, has a contract line).
fn functions(text: &str) -> Vec<(usize, String, bool)> {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = Vec::new();
    let mut contract = false;
    // inside test code: the indentation of its `#[cfg(test)]`, and whether the item under it has begun
    let mut test: Option<(usize, bool)> = None;
    for (n, line) in text.lines().enumerate() {
        let indent = line.len() - line.trim_start().len();
        let code = line.split("//").next().unwrap().trim();
        if code.is_empty() {
            continue;
        }
        if let Some((at, begun)) = test {
            // a line that goes on with the item: the end of its arguments or body, or its `where`
            let goes_on = code.starts_with(['}', ')', ']', '>', '{']) || code.starts_with("where");
            if indent > at || indent == at && (!begun || goes_on) {
                test = Some((at, begun || indent == at && !code.starts_with('#')));
                continue;
            }
            test = None;
        }
        if code == "#[cfg(test)]" {
            test = Some((indent, false));
            contract = false;
        } else if code.starts_with("#[") {
            contract |= code.starts_with(r#"#[cfg_attr(feature = "verify", "#) && code.contains("verus_spec(");
        } else {
            for (at, _) in code
                .match_indices("fn ")
                .filter(|&(at, _)| !code[..at].ends_with(ident))
            {
                let name = code[at + 3..].chars().take_while(|&c| ident(c)).collect();
                out.push((n + 1, name, contract));
            }
            contract = false;
        }
    }
    out
}
