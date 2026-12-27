//! The layers of the engine are modules of one crate, so Cargo no longer keeps them apart. This test does: a lower
//! layer never names a higher one (`docs/plan.md` section 2).
//!
//! | Module | May name |
//! |---|---|
//! | `io` | nothing |
//! | `wal` | `io` |
//! | `tree` | `io` |
//! | `kv` | `io`, `wal`, `tree` |
//! | `uring` (feature) | `io`: it is one more device, and the engine stays generic over `Device` |
//!
//! A path names a module in two ways:
//!
//! - A segment is its name: `crate::wal::Wal`, `super::super::wal::Lsn`, `use super::wal;`, `use crate::{io, wal};`.
//! - It starts at the crate root and goes on with an item that `lib.rs` re-exports from the module: `crate::Error` is
//!   `kv::Error`. A chain of `super::` that climbs to the crate root starts there too.
//!
//! A `use` over several lines is read as one. Comments count: a doc link up to a higher layer could not resolve when
//! the layers were crates, and it should not now.
//!
//! The TLA+ models of a layer (`src/<layer>/model/`) follow the same table, and there every word counts.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

const LAYERS: &[&str] = &["io", "wal", "tree", "kv", "uring"];

/// Each layer, and the layers it may name: itself and those below it.
const MAY_NAME: &[(&str, &[&str])] = &[
    ("io", &["io"]),
    ("wal", &["wal", "io"]),
    ("tree", &["tree", "io"]),
    ("kv", &["kv", "tree", "wal", "io"]),
    ("uring", &["uring", "io"]),
];

#[test]
fn no_layer_names_one_above_it() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let roots = root_items(&fs::read_to_string(src.join("lib.rs")).unwrap());
    assert!(roots.contains_key("Error"), "the re-exports of lib.rs were not found");
    let mut bad = Vec::new();
    for (layer, may) in MAY_NAME {
        let files = rust_files(&src, layer);
        assert!(
            !files.is_empty(),
            "no source files for the layer `{layer}`: the check would pass for nothing"
        );
        for file in files {
            let depth = file.strip_prefix(&src).unwrap().components().count();
            for (n, text, inner) in statements(&fs::read_to_string(&file).unwrap()) {
                let mut names = named(&text, depth + inner, &roots);
                names.sort();
                names.dedup();
                for named in names {
                    if !may.contains(&named.as_str()) {
                        bad.push(format!("{}:{n}: `{layer}` names {named}: {text}", file.display()));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "a lower layer names a higher one:\n{}", bad.join("\n"));
}

#[test]
fn no_model_names_a_layer_above_it() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    if !root.join("scripts/tla.sh").exists() {
        return; // the package on crates.io has this test, but neither the models nor their script
    }
    let src = root.join("src");
    let mut bad = Vec::new();
    for (layer, may) in MAY_NAME {
        let files = files_under(&src.join(layer).join("model"));
        assert!(
            !files.is_empty() || !["wal", "kv"].contains(layer),
            "no model of `{layer}`: the check would pass for nothing"
        );
        for file in files {
            for (n, line) in fs::read_to_string(&file).unwrap().lines().enumerate() {
                for word in line.to_lowercase().split(|c: char| !c.is_alphanumeric()) {
                    if LAYERS.contains(&word) && !may.contains(&word) {
                        bad.push(format!("{}:{}: `{layer}` names {word}: {line}", file.display(), n + 1));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "a model names a higher layer:\n{}", bad.join("\n"));
}

/// The check must see every way Rust code can reach another module, and must not trip on plain words.
#[test]
fn the_check_sees_every_path_form() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let roots = root_items(&fs::read_to_string(src.join("lib.rs")).unwrap());
    // (code, module depth where it stands, a layer it names)
    for (code, depth, layer) in [
        ("use crate::wal::Wal;", 2, "wal"),
        ("use crate::{io::Device, wal::Wal};", 2, "wal"),
        ("    let lsn: super::super::wal::Lsn = 0;", 2, "wal"),
        ("fn f(e: crate::kv::Error) {}", 2, "kv"),
        ("use super::wal;", 1, "wal"),
        ("use crate::{io, wal};", 2, "wal"),
        (
            "/// Called by [`Store`](crate::kv::Store) at every checkpoint.",
            2,
            "kv",
        ),
        // re-exports at the crate root
        ("use crate::{Error, Result};", 2, "kv"),
        ("    let lsn: crate::Lsn = 0;", 2, "wal"),
        ("/// See [`Config`](crate::Config).", 2, "kv"),
        ("use super::Error;", 1, "kv"),
        ("    super::super::Store::create(dev, cfg)", 2, "kv"),
        ("use crate::{io::{Device, Slice}, WriteBatch};", 3, "kv"),
    ] {
        let got = named(code, depth, &roots);
        assert!(
            got.iter().any(|n| n == layer),
            "missed `{layer}` in: {code} (got {got:?})"
        );
    }
    // a glob or an item of the crate root that lib.rs does not re-export from a layer is not allowed either
    assert!(
        !named("use super::*;", 1, &roots).is_empty(),
        "a glob of the crate root"
    );
    for (code, depth) in [
        ("// the tree is consistent at every `.await`", 2),
        ("let tree = Tree::new();", 2),
        ("fn walk() {}", 2),
        ("pub(crate) fn f() -> Result<()> {", 2),
        ("use super::page;", 2),
        ("use super::{Error, Result};", 2),
        ("use super::*;", 2),
        ("use crate::io::{Device, sim::SimDevice};", 2),
        ("pub use crate::sim;", 1),
    ] {
        let got = named(code, depth, &roots);
        assert!(got.iter().all(|n| n == "io"), "false alarm: {code} (got {got:?})");
    }
    // a use over several lines is one statement, and the body of an inline module is one level deeper
    let text = "use crate::{\n    io::Device,\n    wal,\n};\nmod tests {\n    use super::*;\n    let s = \"}\";\n}\nuse super::Error;\n";
    let got = statements(text);
    assert_eq!(got[0], (1, "use crate::{ io::Device, wal, };".to_string(), 0));
    assert_eq!(got[2].2, 1, "inside `mod tests`: {got:?}");
    assert_eq!(
        got.last().unwrap(),
        &(9, "use super::Error;".to_string(), 0),
        "after it, despite the brace in a string"
    );
}

/// The files of one layer: `src/<layer>.rs` and everything under `src/<layer>/`.
fn rust_files(src: &Path, layer: &str) -> Vec<PathBuf> {
    let mut out = vec![src.join(format!("{layer}.rs"))];
    out.extend(files_under(&src.join(layer)));
    out.retain(|p| p.is_file() && p.extension().is_some_and(|e| e == "rs"));
    out
}

/// Every file under `dir`; none if there is no such folder.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let (mut out, mut dirs) = (Vec::new(), vec![dir.to_path_buf()]);
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out
}

/// What `lib.rs` re-exports at the crate root, and from which layer: `Error` -> `kv`.
fn root_items(lib: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for line in lib.lines().map(str::trim) {
        let Some(path) = line.strip_prefix("pub use ").and_then(|p| p.strip_suffix(';')) else {
            continue;
        };
        let Some((module, rest)) = path.split_once("::") else {
            continue;
        };
        let rest = rest.trim_start_matches('{').trim_end_matches('}');
        for item in rest.split(',').map(str::trim).filter(|i| !i.is_empty()) {
            let name = item.rsplit([' ', ':']).next().unwrap();
            out.insert(name.to_string(), module.to_string());
        }
    }
    out
}

/// The lines of a file as statements: (line number, text, depth of inline modules around it). A `use` over several
/// lines becomes one, its lines joined with a space.
fn statements(text: &str) -> Vec<(usize, String, usize)> {
    let mut out: Vec<(usize, String, usize)> = Vec::new();
    // the brace depth now, and the depth at which each open inline module began
    let (mut braces, mut mods) = (0usize, Vec::new());
    let mut open_use = false;
    for (n, line) in text.lines().enumerate() {
        let code = code_of(line);
        let trimmed = code.trim();
        if open_use {
            let last = out.last_mut().unwrap();
            last.1.push(' ');
            last.1.push_str(line.trim());
        } else {
            out.push((n + 1, line.trim().to_string(), mods.len()));
            open_use = ["use ", "pub use ", "pub(crate) use "]
                .iter()
                .any(|u| trimmed.starts_with(u));
        }
        if open_use && trimmed.contains(';') {
            open_use = false;
        }
        let starts_mod = {
            let t = trimmed
                .strip_prefix("pub(crate) ")
                .or_else(|| trimmed.strip_prefix("pub "))
                .unwrap_or(trimmed);
            t.starts_with("mod ") && t.ends_with('{')
        };
        if starts_mod {
            mods.push(braces);
        }
        for c in code.chars() {
            match c {
                '{' => braces += 1,
                '}' => {
                    braces -= 1;
                    if mods.last() == Some(&braces) {
                        mods.pop();
                    }
                }
                _ => {}
            }
        }
    }
    out
}

/// A line without its comment and with the insides of string and character literals left out, for counting braces.
fn code_of(line: &str) -> String {
    let (mut out, mut chars) = (String::new(), line.chars().peekable());
    while let Some(c) = chars.next() {
        match c {
            '/' if chars.peek() == Some(&'/') => break,
            '"' => {
                while let Some(s) = chars.next() {
                    match s {
                        '\\' => {
                            chars.next();
                        }
                        '"' => break,
                        _ => {}
                    }
                }
                out.push_str("\"\"");
            }
            // a character literal: 'x' or '\x'; a lifetime has no closing quote
            '\'' => {
                let rest: String = chars.clone().take(4).collect();
                let len = if rest.starts_with('\\') {
                    // '\n', '\'': the closing quote comes after the escaped character
                    rest.get(2..).and_then(|r| r.find('\'')).map(|i| i + 3)
                } else if rest.chars().nth(1) == Some('\'') {
                    Some(2)
                } else {
                    None
                };
                if let Some(len) = len {
                    for _ in 0..len {
                        chars.next();
                    }
                }
                out.push('\'');
            }
            c => out.push(c),
        }
    }
    out
}

/// The layers a statement names, and anything it takes from the crate root that is not a layer's (by its name).
/// `depth` is the module depth where it stands: 1 in `src/tree.rs`, 2 in `src/tree/core.rs` or in `mod tests` of
/// `src/tree.rs`.
fn named(text: &str, depth: usize, roots: &HashMap<String, String>) -> Vec<String> {
    let mut out: Vec<String> = LAYERS
        .iter()
        .filter(|layer| names_layer(text, layer))
        .map(|layer| layer.to_string())
        .collect();
    for item in root_paths(text, depth) {
        match roots.get(&item) {
            Some(layer) => out.push(layer.clone()),
            None if LAYERS.contains(&item.as_str()) => {}
            None => out.push(format!("`crate::{item}`, which is no layer's")),
        }
    }
    out
}

/// Does this text name the module `layer` by a path segment?
///
/// The word counts where it is a path segment: followed by `::` (`wal::Wal`), after `::` (`use super::wal;`), or
/// anywhere in a `use` statement (`use crate::{io, wal};`).
fn names_layer(text: &str, layer: &str) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let code = text.trim_start();
    let is_use = ["use ", "pub use ", "pub(crate) use "]
        .iter()
        .any(|u| code.starts_with(u));
    text.match_indices(layer).any(|(at, _)| {
        let (before, after) = (&text[..at], &text[at + layer.len()..]);
        let whole_word = !before.ends_with(ident) && !after.starts_with(ident);
        whole_word && (after.starts_with("::") || before.ends_with("::") || is_use)
    })
}

/// The first item of every path in `text` that starts at the crate root: `crate::Error` gives `Error`,
/// `crate::{io::Device, Store}` gives `io` and `Store`, and at depth 2 `super::super::Lsn` gives `Lsn`.
fn root_paths(text: &str, depth: usize) -> Vec<String> {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = Vec::new();
    let mut at = 0;
    while at < text.len() {
        let rest = &text[at..];
        let starts_word = !text[..at].ends_with(|c: char| ident(c) || c == '$');
        let after_root = if !starts_word {
            None
        } else if let Some(r) = rest.strip_prefix("crate::") {
            Some(r)
        } else if rest.starts_with("super::") {
            let mut r = rest;
            let mut climbs = 0;
            while let Some(next) = r.strip_prefix("super::") {
                r = next;
                climbs += 1;
            }
            at += rest.len() - r.len() - 1;
            (climbs == depth).then_some(r)
        } else {
            None
        };
        if let Some(r) = after_root {
            if let Some(group) = r.strip_prefix('{') {
                // the items of the group at its top level
                let (mut level, mut item) = (0, String::new());
                for c in group.chars() {
                    match c {
                        '{' => level += 1,
                        '}' if level == 0 => break,
                        '}' => level -= 1,
                        ',' if level == 0 => {
                            out.push(first_segment(&item));
                            item.clear();
                            continue;
                        }
                        _ => {}
                    }
                    item.push(c);
                }
                out.push(first_segment(&item));
            } else {
                out.push(first_segment(r));
            }
        }
        at += rest.chars().next().map_or(1, char::len_utf8);
    }
    out.retain(|i| !i.is_empty());
    out
}

/// The first segment of a path: `io::Device` gives `io`, `*` gives `*`.
fn first_segment(path: &str) -> String {
    let path = path.trim();
    if path.starts_with('*') {
        return "*".to_string();
    }
    path.chars().take_while(|&c| c.is_alphanumeric() || c == '_').collect()
}
