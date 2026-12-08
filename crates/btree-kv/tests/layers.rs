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

#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};

/// Each layer, and the layers it must not name.
const RULES: &[(&str, &[&str])] = &[
    ("io", &["wal", "tree", "kv", "uring"]),
    ("wal", &["tree", "kv", "uring"]),
    ("tree", &["wal", "kv", "uring"]),
    ("kv", &["uring"]),
    ("uring", &["wal", "tree", "kv"]),
];

#[test]
fn no_layer_names_one_above_it() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut bad = Vec::new();
    for (layer, banned) in RULES {
        let files = rust_files(&src, layer);
        assert!(
            !files.is_empty(),
            "no source files for the layer `{layer}`: the check would pass for nothing"
        );
        for file in files {
            let text = fs::read_to_string(&file).unwrap();
            for (n, line) in text.lines().enumerate() {
                for other in *banned {
                    if names_layer(line, other) {
                        bad.push(format!(
                            "{}:{}: `{layer}` names `{other}`: {}",
                            file.display(),
                            n + 1,
                            line.trim()
                        ));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "a lower layer names a higher one:\n{}", bad.join("\n"));
}

/// The check must see every way Rust code can reach another module, and must not trip on plain words.
#[test]
fn the_check_sees_every_path_form() {
    for line in [
        "use crate::wal::Wal;",
        "use crate::{io::Device, wal::Wal};",
        "    let lsn: super::super::wal::Lsn = 0;",
        "fn f(e: crate::kv::Error) {}",
        "use super::wal;",
        "use crate::{io, wal};",
        "/// Called by [`Store`](crate::kv::Store) at every checkpoint.",
    ] {
        assert!(names_layer(line, "wal") || names_layer(line, "kv"), "missed: {line}");
    }
    for line in [
        "// the tree is consistent at every `.await`",
        "let tree = Tree::new();",
        "fn walk() {}",
    ] {
        assert!(
            !names_layer(line, "tree") && !names_layer(line, "wal"),
            "false alarm: {line}"
        );
    }
}

/// The files of one layer: `src/<layer>.rs` and everything under `src/<layer>/`.
fn rust_files(src: &Path, layer: &str) -> Vec<PathBuf> {
    let mut out = vec![src.join(format!("{layer}.rs"))];
    let mut dirs = vec![src.join(layer)];
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }
    out.retain(|p| p.is_file());
    out
}

/// Does this line of source name the module `layer` of this crate?
///
/// The word counts where it is a path segment: followed by `::` (`wal::Wal`, `super::super::wal::Lsn`), after `::`
/// (`use super::wal;`), or anywhere in a `use` line (`use crate::{io, wal};`). Comments count too: a doc link up to a
/// higher layer could not resolve when the layers were crates, and it should not now. Not seen: a `use` group spread
/// over several lines, on a line of its own.
fn names_layer(line: &str, layer: &str) -> bool {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let code = line.trim_start();
    let is_use = ["use ", "pub use ", "pub(crate) use "]
        .iter()
        .any(|u| code.starts_with(u));
    line.match_indices(layer).any(|(at, _)| {
        let (before, after) = (&line[..at], &line[at + layer.len()..]);
        let whole_word = !before.ends_with(ident) && !after.starts_with(ident);
        whole_word && (after.starts_with("::") || before.ends_with("::") || is_use)
    })
}
