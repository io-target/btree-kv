//! Finds the functions that ship in a source file and their Verus contracts, from the text alone. It relies on the
//! shape that `cargo fmt` gives the code:
//!
//! | What | How it is found |
//! |---|---|
//! | A function | The word `fn` and a name, at any depth |
//! | Its contract line | `#[cfg_attr(feature = "verify", verus_spec(...))]` among its attributes. A bare `verus_spec` states no contract |
//! | Its mark `external` | `verus_verify(external)` or `verifier::external`, also `external_body`, among its attributes. `external_derive` and `external_type_specification` are about types |
//! | Test code | The item under `#[cfg(test)]`: it ends before the next line with the same indentation that begins something |

/// The files that are proved whole. A module in a file of its own needs its own entry.
pub const WHOLE: &[&str] = &[
    "src/tree/alloc.rs",
    "src/tree/batch.rs",
    "src/tree/meta.rs",
    "src/wal/ring.rs",
];

/// What Verus cannot read today, and why: (file, functions, reason). `*` is every function of the file; a name is every
/// function of that name in it that has no contract. An `async fn` needs no entry.
/// Three functions that use a `RefCell` are not here, because another one of their name in the file uses none:
/// `SimDevice::new`, `Sleep::poll` and the `fmt` of `Wal`.
pub const UNREADABLE: &[(&str, &[&str], &str)] = &[
    (
        "src/uring.rs",
        &["*"],
        "`unsafe` code around the system calls of io_uring. `scripts/verus.sh` runs without the feature `uring`, so \
         Verus does not see this file",
    ),
    ("src/io/event.rs", &["notify", "poll"], REF_CELL),
    (
        "src/io/sim.rs",
        &[
            "crash_at_write",
            "delay_up_to",
            "lose_write",
            "is_dead",
            "restart",
            "stats",
            "flip_byte",
            "advance",
        ],
        REF_CELL,
    ),
    (
        "src/wal.rs",
        &[
            "with",
            "free_blocks",
            "check_room",
            "append",
            "bytes_written",
            "last_lsn",
            "position_after",
            "release",
        ],
        REF_CELL,
    ),
    (
        "src/tree/tree.rs",
        &[
            "fmt",
            "with",
            "freeze_step",
            "meta",
            "free_pages",
            "fold_skipped",
            "delta_stats",
            "dirty_pages",
        ],
        REF_CELL,
    ),
    ("src/kv.rs", &["set_checkpoint_hook"], REF_CELL),
];

const REF_CELL: &str = "Its body uses a `RefCell`, which Verus refuses (docs/research/verus-tla-proof-plan.md, \
                        section 3.2)";

/// Why Verus reads no `async fn`.
pub const ASYNC: &str = "An `async fn`. Verus refuses `RefCell` and an `async fn` of a trait, such as `Device`, and \
                         nearly every `async fn` here needs one of them (docs/research/verus-tla-proof-plan.md, \
                         section 3.2)";

/// The state of a function: the first that fits, in this order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Contract,
    External,
    /// Verus cannot read it today, for this reason.
    Unreadable(&'static str),
    None,
}

#[derive(Debug, PartialEq)]
pub struct Function {
    pub line: usize,
    pub name: String,
    pub state: State,
    /// Has the mark `external`, in whatever state: with `external_body`, Verus believes a contract and proves nothing.
    pub external: bool,
}

/// The functions that ship in `file`, a path from the root of the repository, whose text is `text`.
pub fn functions(file: &str, text: &str) -> Vec<Function> {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = Vec::new();
    let mut contract = false;
    let mut external = false;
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
            (contract, external) = (false, false);
        } else if code.starts_with("#[") {
            contract |= code.starts_with(r#"#[cfg_attr(feature = "verify", "#) && code.contains("verus_spec(");
            let has = |names: [&str; 2]| code.split(|c| !ident(c)).any(|word| names.contains(&word));
            external |= has(["verus_verify", "verifier"]) && has(["external", "external_body"]);
        } else {
            for (at, _) in code
                .match_indices("fn ")
                .filter(|&(at, _)| !code[..at].ends_with(ident))
            {
                let name: String = code[at + 3..].chars().take_while(|&c| ident(c)).collect();
                let state = if contract {
                    State::Contract
                } else if external {
                    State::External
                } else if code[..at].split_whitespace().any(|word| word == "async") {
                    State::Unreadable(ASYNC)
                } else {
                    UNREADABLE
                        .iter()
                        .find(|(f, names, _)| *f == file && names.iter().any(|n| *n == "*" || *n == name))
                        .map_or(State::None, |&(_, _, reason)| State::Unreadable(reason))
                };
                out.push(Function {
                    line: n + 1,
                    name,
                    state,
                    external,
                });
            }
            (contract, external) = (false, false);
        }
    }
    out
}
