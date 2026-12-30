//! A module is proved whole when every function that ships in it has a Verus contract. Verus does not check that: a
//! function that loses its contract line only makes it verify less. This test does, for the files in `WHOLE`.
//!
//! It reads the text of a file, as `tests/contracts/mod.rs` says, so it needs neither Verus nor the feature `verify`.
//!
//! It says only that a contract is there, not that the contract says enough or that Verus proves the body.

#![forbid(unsafe_code)]

mod contracts;

use contracts::{ASYNC, State, UNREADABLE, WHOLE};
use std::fs;
use std::path::Path;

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
    contracts::functions("", text)
        .into_iter()
        .map(|f| (f.line, f.name, f.state == State::Contract))
        .collect()
}

#[test]
fn each_function_is_in_one_state() {
    let state = |file, code: &str| contracts::functions(file, code).pop().unwrap().state;
    let contract = r#"#[cfg_attr(feature = "verify", verus_spec(requires proof::pre(p)))]"#;
    let external = r#"#[cfg_attr(feature = "verify", verus_verify(external))]"#;
    let external_body = r#"#[cfg_attr(feature = "verify", verus_verify(external_body))]"#;
    let uring = State::Unreadable(UNREADABLE.iter().find(|e| e.0 == "src/uring.rs").unwrap().2);

    for above in [
        external,
        external_body,
        r#"#[cfg_attr(feature = "verify", vstd::prelude::verus_verify(external))]"#,
        r#"#[cfg_attr(feature = "verify", verus_verify(external, rlimit(40)))]"#,
        "#[verifier::external]",
    ] {
        for code in ["fn f() {}", "#[inline]\npub async fn f() {}"] {
            for file in ["src/wal.rs", "src/uring.rs"] {
                assert_eq!(state(file, &format!("{above}\n{code}")), State::External, "{above}");
            }
        }
    }
    for above in [
        "",
        r#"#[cfg_attr(feature = "verify", verus_verify)]"#,
        r#"#[cfg_attr(feature = "verify", verus_verify(rlimit(40)))]"#,
        r#"#[cfg_attr(feature = "verify", verus_verify(external_derive))]"#,
        "#[verifier::external_type_specification]",
        "// #[verifier::external]",
        r#"#[doc = "external"]"#,
        // the mark of another item
        "#[verifier::external]\nstruct S;",
        "#[verifier::external]\nfn other() {}",
        "#[verifier::external]\n#[cfg(test)]\nfn t() {}",
    ] {
        let code = format!("{above}\nfn f() {{}}");
        assert_eq!(state("src/wal.rs", &code), State::None, "{above}");
        assert_eq!(state("src/uring.rs", &code), uring, "{above}");
    }
    for code in ["async fn f() {}", "    pub(crate) async fn f(&self) {"] {
        assert_eq!(state("src/wal.rs", code), State::Unreadable(ASYNC), "{code}");
        assert_eq!(state("src/uring.rs", code), State::Unreadable(ASYNC), "{code}");
    }
    for more in [external, external_body, "#[inline]"] {
        for code in ["fn f() {}", "async fn f() {}"] {
            let code = format!("{more}\n{contract}\n{code}");
            assert_eq!(state("src/uring.rs", &code), State::Contract, "{code}");
            let marked = contracts::functions("", &code).pop().unwrap().external;
            assert_eq!(marked, more != "#[inline]", "{code}");
        }
    }
}

#[test]
fn a_function_has_an_owner_and_lines_of_code() {
    let text = r#"
impl<D: Device<Buf = Vec<u8>>> fmt::Display for a::Slice<'_, D> {
    #[cfg_attr(feature = "verify", verus_spec(r => requires proof::pre(p) ensures proof::post(p, r)))]
    fn long(
        &self,
    ) -> u32 {
        // a comment

        #[cfg(feature = "verify")]
        proof!(
            proof::lemma()
        );
        #[cfg_attr(verus_only, verus_spec(invariant proof::inv(p)))]
        while self.goes_on() {
        }
        1
    }

    fn short(&self) {}
}
#[cfg_attr(feature = "verify", verus_spec(requires proof::ensures_nothing(p)))]
fn free() {
    1;
}
pub(crate) trait Clock: Clone {
    fn now(&self) -> u64;
}
unsafe impl Plain {
    fn f() {}
}
"#;
    let functions = contracts::functions("", text);
    let got: Vec<_> = functions
        .iter()
        .map(|f| (f.owner.as_deref(), &f.name[..], f.lines, f.ensures))
        .collect();
    let expected = [
        (Some("Slice"), "long", 7, true),
        (Some("Slice"), "short", 1, false),
        (None, "free", 3, false),
        (Some("Clock"), "now", 1, false),
        (Some("Plain"), "f", 1, false),
    ];
    assert_eq!(got, expected);
}

/// An entry for a function that is gone, or that has a contract by now, is out of date.
#[test]
fn the_list_of_what_verus_cannot_read_names_what_is_there() {
    for &(file, names, reason) in UNREADABLE {
        let text = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(file)).unwrap();
        let functions = contracts::functions(file, &text);
        for &name in names {
            assert!(
                functions
                    .iter()
                    .any(|f| (name == "*" || f.name == name) && f.state == State::Unreadable(reason)),
                "{file}: {name}"
            );
        }
    }
}
