//! Finds the functions that ship in a source file and their Verus contracts, from the text alone. It relies on the
//! shape that `cargo fmt` gives the code:
//!
//! | What | How it is found |
//! |---|---|
//! | A function | The word `fn` and a name, at any depth |
//! | Its contract line | `#[cfg_attr(feature = "verify", verus_spec(...))]` among its attributes. A bare `verus_spec` states no contract |
//! | Test code | The item under `#[cfg(test)]`: it ends before the next line with the same indentation that begins something |

/// The files that are proved whole. A module in a file of its own needs its own entry.
pub const WHOLE: &[&str] = &[
    "src/tree/alloc.rs",
    "src/tree/batch.rs",
    "src/tree/meta.rs",
    "src/wal/ring.rs",
];

/// The functions that ship in a file: (line number, name, has a contract line).
pub fn functions(text: &str) -> Vec<(usize, String, bool)> {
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
