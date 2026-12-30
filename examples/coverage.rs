//! Writes `target/coverage.html`: where the Verus contracts are in the source, what the TLA+ models check, which tests
//! are replayed against them, what checks each rule of the project, and what the proofs trust. Run it with
//! `scripts/coverage.sh`. It fails if the table of the rules, `docs/coverage.md`, names what is not there.
//!
//! It only reads files of the repository, and asks git for the commit, so it needs neither Verus nor Java. What a function and a contract line are,
//! it takes from the parser of the gate, `tests/proved.rs`.

#![forbid(unsafe_code)]

#[path = "../tests/contracts/mod.rs"]
mod contracts;

use contracts::{Function, State, WHOLE, functions};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::Path;
use std::process::{Command, ExitCode};

const LAYERS: &[&str] = &["io", "wal", "tree", "kv", "uring"];

/// How strongly a function is proved, the strongest first: the letter in the bars, which is also the CSS class, the
/// name, and the rule. The letters and colors are those of the page of librados-rs.
const LEVELS: [(char, &str, &str); 5] = [
    ('C', "Contract", "Verified, with an `ensures` in its contract"),
    (
        'S',
        "Safe only",
        "Verified, but nothing is promised about its result: its contract has only a `requires`",
    ),
    (
        'T',
        "Trusted",
        "Has a contract that Verus believes and does not prove: `external` or `external_body`",
    ),
    (
        'O',
        "Outside Verus, open",
        "No contract, or marked `external` without one: a possible gap",
    ),
    (
        'E',
        "Outside Verus, unreadable",
        "Verus cannot read it today: an `async fn`, or an entry of `UNREADABLE` in `tests/contracts/mod.rs`",
    ),
];

/// What the page cannot show.
const LIMITS: [&str; 4] = [
    "The levels are what the source declares. `scripts/verus.sh` and `scripts/tla.sh` are what proves and checks them.",
    "A contract can be weak. No count shows that, and no test here pins a contract, so there is no level “Pinned” as \
     in librados-rs.",
    "Code that calls trusted code is not marked.",
    "An `assume` or `admit` inside a proof, and a trait or type that a proof file declares to Verus, are not looked for.",
];

const COUNTING: [&str; 4] = [
    "Lines are the lines of code of a function from its `fn` to its closing brace. Blank lines, comments, contracts and \
     proofs are left out.",
    "Test code is not counted, nor are the files of proofs.",
    "A function that a trait declares without a body is counted.",
    "A function in a macro is counted once, however often the macro is used.",
];

const RULES: &str = "docs/coverage.md";

/// The columns of the table of the rules.
const COLUMNS: [&str; 8] = [
    "Rule",
    "From",
    "Verus proof",
    "TLA+ rule",
    "Traced test",
    "Plain test",
    "Lint",
    "Not covered",
];

/// The columns of `COLUMNS` whose names must exist.
const CHECKED: std::ops::Range<usize> = 2..6;

fn main() -> ExitCode {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = root.join("target/coverage.html");
    let _ = fs::remove_file(&out); // an old page must not pass for the new one if this run fails
    let done = page(root, &commit(root)).and_then(|html| {
        fs::create_dir_all(root.join("target")).map_err(|e| e.to_string())?;
        fs::write(&out, html).map_err(|e| format!("{}: {e}", out.display()))
    });
    match done {
        Ok(()) => {
            println!("{}", out.display());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

/// A Rust file of the repository.
struct Source {
    /// From the root of the repository.
    path: String,
    text: String,
}

/// The whole page, from the files below `root`.
fn page(root: &Path, commit: &str) -> Result<String, String> {
    // the rows of the files, by their folder
    let mut folders: BTreeMap<String, String> = BTreeMap::new();
    let mut models_view = String::new();
    let mut trusted_view = String::new();
    let mut total = [(0, 0); LEVELS.len()];
    // for each column of `CHECKED`, what a row may name
    let mut known: [HashSet<String>; 4] = Default::default();
    for layer in LAYERS {
        let sources = sources_of(root, layer)?;
        let mut external = String::new();
        for s in sources.iter().filter(|s| ships(&s.path)) {
            let found = functions(&s.path, &s.text);
            for (total, n) in total.iter_mut().zip(count(&found)) {
                *total = (total.0 + n.0, total.1 + n.1);
            }
            if !found.is_empty() {
                let (folder, _) = s.path.rsplit_once('/').unwrap();
                *folders.entry(folder.into()).or_default() += &row(&s.path, &found);
            }
            // a contract with `external_body` is believed, not proved
            let proved = found.iter().filter(|f| f.state == State::Contract && !f.external);
            known[0].extend(proved.map(|f| format!("{}::{}", s.path, f.name)));
        }
        // proof files too: a lemma can be believed without a proof
        for s in &sources {
            for f in functions(&s.path, &s.text).iter().filter(|f| f.external) {
                external += &format!("<li><code>{}</code> {}:{}</li>", esc(&f.name), esc(&s.path), f.line);
            }
        }

        let models = models(root, layer)?;
        models_view += &models_of_layer(layer, &models, &sources);
        for m in &models {
            known[1].extend(m.rules.iter().map(|rule| format!("{}::{rule}", m.cfg)));
        }
        for s in &sources {
            for test in tests_of(&s.text) {
                let traced = !models.is_empty() && is_traced(&s.path, layer, test);
                known[if traced { 2 } else { 3 }].insert(format!("{}::{test}", s.path));
            }
        }

        trusted_view += &format!("<h3>{layer}</h3>");
        let trusted = format!("src/{layer}/trusted.rs");
        trusted_view += &match sources.iter().find(|s| s.path == trusted) {
            Some(s) => format!(
                "<details><summary><code>{trusted}</code> {} lines</summary><pre>{}</pre></details>",
                s.text.lines().count(),
                esc(&s.text)
            ),
            None => "<p>No trusted file.</p>".into(),
        };
        trusted_view += &if external.is_empty() {
            "<p>No function is marked <code>external</code>.</p>".into()
        } else {
            format!("<p>Marked <code>external</code>:</p><ul>{external}</ul>")
        };
    }
    let mut others = Vec::new();
    rust_files(root, "tests", &mut others)?;
    for s in &others {
        known[3].extend(tests_of(&s.text).iter().map(|test| format!("{}::{test}", s.path)));
    }
    let rules_view = rules_table(&rules(&read(root, RULES)?, &known)?);
    let files: String = folders
        .iter()
        .map(|(folder, rows)| format!("<h3>{}/</h3>\n{rows}", esc(folder)))
        .collect();
    let list = |lines: &[&str]| -> String { lines.iter().map(|l| format!("<li>{}</li>\n", code(l))).collect() };
    Ok(format!(
        "<!DOCTYPE html>
<html lang=en><head><meta charset=utf-8><meta name=viewport content=\"width=device-width\">
<title>Verification coverage of btree-kv</title><style>{STYLE}</style></head><body>
<h1>Verification coverage of btree-kv</h1>
<p>Which functions of <code>src/</code> are proven, and how strongly, and what the TLA+ models check. {commit}</p>
<h2>Totals</h2>
<table><tr><th>Level<th>Rule<th>Functions<th>Lines</tr>
{totals}</table>
<h2>Files</h2>
<p>A bar shows the share of each level in the functions of a file. Click on it for the functions. A file is
<b>whole</b> if the gate, <code>tests/proved.rs</code>, keeps a contract on each of its functions.</p>
{files}<h2>Models</h2>
<p>The TLA+ models. A planted mistake is a change that breaks the model, and that TLC must report. A traced test is a
crash test whose runs <code>scripts/tla.sh</code> replays against the model of its layer.</p>
{models_view}
<h2>Rules</h2>
<p>What checks each rule of the project: the table of <code>{RULES}</code>, kept by hand. That a name in it exists is
checked, not that it proves the rule. A rule with a mark has no proof and no model rule.</p>
{rules_view}
<h2>Trusted</h2>
<p>What the proofs rest on and Verus does not check: the trusted file of each layer, and each function marked
<code>external</code> or <code>external_body</code>, in proof files too.</p>
{trusted_view}
<h2>Limits</h2>
<ul>{limits}</ul>
<h2>How it is counted</h2>
<ul>{counting}</ul>
</body></html>
",
        commit = esc(commit),
        totals = totals(total),
        limits = list(&LIMITS),
        counting = list(&COUNTING),
    ))
}

/// The commit that the source is of, and whether it was changed since.
fn commit(root: &Path) -> String {
    let git = |args: &[&str]| {
        let out = Command::new("git").args(args).current_dir(root).output().ok()?;
        let text = String::from_utf8(out.stdout).ok()?;
        out.status.success().then(|| text.trim().to_string())
    };
    match (git(&["rev-parse", "HEAD"]), git(&["status", "--porcelain"])) {
        (Some(commit), Some(changes)) if changes.is_empty() => format!("Commit {commit}, with no uncommitted changes."),
        (Some(commit), Some(_)) => format!("Commit {commit}, with uncommitted changes."),
        _ => "The commit is unknown.".into(),
    }
}

/// Every Rust file of a layer, also its proofs and tests: `src/<layer>.rs` and what is below `src/<layer>/`.
fn sources_of(root: &Path, layer: &str) -> Result<Vec<Source>, String> {
    let mut out = vec![Source {
        path: format!("src/{layer}.rs"),
        text: read(root, &format!("src/{layer}.rs"))?,
    }];
    let dir = format!("src/{layer}");
    if root.join(&dir).is_dir() {
        rust_files(root, &dir, &mut out)?;
    }
    Ok(out)
}

/// The Rust files below the folder `dir`, in the order of their names.
fn rust_files(root: &Path, dir: &str, out: &mut Vec<Source>) -> Result<(), String> {
    for name in names_in(root, dir)? {
        let path = format!("{dir}/{name}");
        if root.join(&path).is_dir() {
            rust_files(root, &path, out)?;
        } else if name.ends_with(".rs") {
            let text = read(root, &path)?;
            out.push(Source { path, text });
        }
    }
    Ok(())
}

/// A TLA+ model, as `scripts/tla.sh` reads it.
struct Model {
    /// Its `.cfg`, from the root of the repository.
    cfg: String,
    rules: Vec<String>,
    /// For each planted mistake, the rule that must report it.
    mistakes: Vec<String>,
    /// For each changed trace, the event at which it must be refused.
    changed_traces: Vec<String>,
}

fn models(root: &Path, layer: &str) -> Result<Vec<Model>, String> {
    let dir = format!("src/{layer}/model");
    if !root.join(&dir).is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for name in names_in(root, &dir)? {
        let Some(model) = name.strip_suffix(".cfg") else {
            continue;
        };
        // `scripts/tla.sh` takes a model with no planted mistakes, too
        let mistakes = format!("{dir}/{model}.mistakes");
        let mistakes = if root.join(&mistakes).exists() {
            mistakes_of(&read(root, &mistakes)?)
        } else {
            Vec::new()
        };
        out.push(Model {
            rules: rules_of(&read(root, &format!("{dir}/{name}"))?),
            mistakes,
            changed_traces: mistakes_of(&read(root, &format!("{dir}/trace/{model}Trace.mistakes"))?),
            cfg: format!("{dir}/{name}"),
        });
    }
    Ok(out)
}

/// The invariants and properties that a `.cfg` file names.
fn rules_of(cfg: &str) -> Vec<String> {
    let mut rules = Vec::new();
    let mut in_rules = false;
    for word in cfg
        .lines()
        .flat_map(|l| l.split("\\*").next().unwrap().split_whitespace())
    {
        // a keyword of TLC, such as CHECK_DEADLOCK; a rule has a small letter
        if word.chars().all(|c| c.is_ascii_uppercase() || c == '_') {
            in_rules = matches!(word, "INVARIANT" | "INVARIANTS" | "PROPERTY" | "PROPERTIES");
        } else if in_rules {
            rules.push(word.to_string());
        }
    }
    rules
}

/// The first field of each line of a `.mistakes` file that plants a mistake. A line with `in` only names a test.
fn mistakes_of(text: &str) -> Vec<String> {
    text.lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('\t'))
        .filter(|(first, _)| *first != "in")
        .map(|(first, _)| first.to_string())
        .collect()
}

/// The names of the functions under `#[test]`.
fn tests_of(text: &str) -> Vec<&str> {
    let mut tests = Vec::new();
    let mut lines = text.lines().map(str::trim);
    while lines.any(|line| line == "#[test]") {
        let name = lines.find_map(|line| line.strip_prefix("fn ")?.split('(').next());
        tests.extend(name);
    }
    tests
}

/// Whether `scripts/tla.sh` replays this test of a layer that has a model.
fn is_traced(path: &str, layer: &str, test: &str) -> bool {
    path == format!("src/{layer}/tests.rs") && test.starts_with("a_crash_")
}

/// The part of the model view for one layer: its models, and its tests that are not replayed against one.
fn models_of_layer(layer: &str, models: &[Model], sources: &[Source]) -> String {
    let mut out = format!("<h3>{layer}</h3>");
    if models.is_empty() {
        out += "<p>No model.</p>";
    }
    for m in models {
        let rules: String = m
            .rules
            .iter()
            .map(|rule| {
                let n = m.mistakes.iter().filter(|r| *r == rule).count();
                format!("<li><code>{}</code>, planted mistakes: {n}</li>", esc(rule))
            })
            .collect();
        out += &format!(
            "<p><code>{}</code>: {} rules, {} planted mistakes, {} changed traces that must be refused</p><ul class=names>{rules}</ul>",
            esc(&m.cfg),
            m.rules.len(),
            m.mistakes.len(),
            m.changed_traces.len(),
        );
    }
    let (mut all, mut traced, mut lists) = (0, String::new(), String::new());
    let mut traced_count = 0;
    for s in sources {
        let mut others = String::new();
        for test in tests_of(&s.text) {
            all += 1;
            if !models.is_empty() && is_traced(&s.path, layer, test) {
                traced_count += 1;
                traced += &format!("<li><code>{}</code></li>", esc(test));
            } else {
                others += &format!("<li><code>{}</code></li>", esc(test));
            }
        }
        if !others.is_empty() {
            lists += &format!(
                "<p>Not traced, in <code>{}</code></p><ul class=names>{others}</ul>",
                esc(&s.path)
            );
        }
    }
    if !traced.is_empty() {
        lists = format!("<p>Traced</p><ul class=names>{traced}</ul>{lists}");
    }
    out + &format!("<details><summary>{traced_count} of {all} tests are traced</summary>{lists}</details>")
}

/// The rows of the table of the rules in `text`, as cells of Markdown. The error says which rows name something that
/// is not in the set of its column in `known`.
fn rules(text: &str, known: &[HashSet<String>; 4]) -> Result<Vec<Vec<String>>, String> {
    let cells = |line: &str| -> Vec<String> {
        let line = line.trim().trim_start_matches('|').trim_end_matches('|');
        line.split('|').map(|cell| cell.trim().to_string()).collect()
    };
    let mut lines = (1..).zip(text.lines()).skip_while(|(_, line)| cells(line) != COLUMNS);
    if lines.next().is_none() {
        return Err(format!("{RULES}: no table with the columns {}", COLUMNS.join(", ")));
    }
    let mut rows = Vec::new();
    let mut errors = Vec::new();
    // the line under the names of the columns is no row; the table ends at an empty line, as on GitHub
    for (n, line) in lines.skip(1).take_while(|(_, line)| !line.trim().is_empty()) {
        let row = cells(line);
        if !line.starts_with('|') {
            errors.push(format!("{RULES}:{n}: a row begins with `|`"));
            continue;
        }
        if row.len() != COLUMNS.len() {
            errors.push(format!("{RULES}:{n}: {} cells, not {}", row.len(), COLUMNS.len()));
            continue;
        }
        for (i, known) in CHECKED.zip(known) {
            for item in row[i].split("<br>").map(str::trim).filter(|item| !item.is_empty()) {
                let name = item.strip_prefix('`').and_then(|item| item.strip_suffix('`'));
                if !name.is_some_and(|name| known.contains(name)) {
                    errors.push(format!("{RULES}:{n}: {}: not there: {item}", COLUMNS[i]));
                }
            }
        }
        rows.push(row);
    }
    if rows.is_empty() && errors.is_empty() {
        errors.push(format!("{RULES}: the table has no row"));
    }
    if errors.is_empty() {
        Ok(rows)
    } else {
        Err(errors.join("\n"))
    }
}

fn rules_table(rows: &[Vec<String>]) -> String {
    let head: String = COLUMNS.iter().map(|c| format!("<th scope=\"col\">{c}</th>")).collect();
    let mut out = format!("<div class=\"wide\"><table><tr>{head}</tr>");
    for row in rows {
        let formal = !row[2].is_empty() || !row[3].is_empty();
        out += if formal { "<tr>" } else { "<tr class=\"informal\">" };
        for (i, cell) in row.iter().enumerate() {
            let mut html = code(cell).replace("&lt;br&gt;", "<br>");
            if i == 0 && !formal {
                html += "<br><b>no proof, no model rule</b>";
            }
            out += &format!("<td>{html}</td>");
        }
        out += "</tr>";
    }
    out + "</table></div>"
}

fn names_in(root: &Path, dir: &str) -> Result<Vec<String>, String> {
    let mut names = Vec::new();
    for entry in fs::read_dir(root.join(dir)).map_err(|e| format!("{dir}: {e}"))? {
        let entry = entry.map_err(|e| format!("{dir}: {e}"))?;
        names.push(entry.file_name().to_string_lossy().into_owned());
    }
    names.sort();
    Ok(names)
}

fn read(root: &Path, path: &str) -> Result<String, String> {
    fs::read_to_string(root.join(path)).map_err(|e| format!("{path}: {e}"))
}

/// Whether a file holds code that ships, by the names that `CLAUDE.md` gives the files of proofs and tests.
fn ships(path: &str) -> bool {
    !path
        .split('/')
        .any(|part| matches!(part, "proof.rs" | "trusted.rs" | "tests.rs" | "tests"))
}

/// The place of a function in `LEVELS`.
fn level(f: &Function) -> usize {
    match f.state {
        State::Contract if f.external => 2,
        State::Contract if f.ensures => 0,
        State::Contract => 1,
        State::External | State::None => 3,
        State::Unreadable(_) => 4,
    }
}

/// How many functions, and lines of them, are at each level.
fn count(functions: &[Function]) -> [(usize, usize); LEVELS.len()] {
    let mut n = [(0, 0); LEVELS.len()];
    for f in functions {
        let n = &mut n[level(f)];
        *n = (n.0 + 1, n.1 + f.lines);
    }
    n
}

/// The rows of the table of the totals.
fn totals(n: [(usize, usize); LEVELS.len()]) -> String {
    let rows: String = LEVELS
        .iter()
        .zip(n)
        .map(|((letter, name, rule), (functions, lines))| {
            format!(
                "<tr><td><span class=\"key {letter}\"><b class=l>{letter}</b></span> {name}</td><td>{}</td>\
                 <td>{functions}</td><td>{lines}</td></tr>\n",
                code(rule)
            )
        })
        .collect();
    let (functions, lines) = n.iter().fold((0, 0), |sum, n| (sum.0 + n.0, sum.1 + n.1));
    format!("{rows}<tr><th>Total</th><td></td><td>{functions}</td><td>{lines}</td></tr>\n")
}

/// What a file is marked with: whole only if the gate lists it.
fn mark(path: &str, functions: &[Function]) -> &'static str {
    if WHOLE.contains(&path) {
        " · <b>whole</b>"
    } else if !functions.is_empty() && functions.iter().all(|f| f.state == State::Contract) {
        " · all, but not in the gate"
    } else {
        ""
    }
}

/// The row of a file. Opened, it lists its functions, and why Verus does not prove some.
fn row(path: &str, functions: &[Function]) -> String {
    let (mut bar, mut numbers) = (String::new(), Vec::new());
    for ((letter, name, _), (n, _)) in LEVELS.iter().zip(count(functions)).filter(|(_, (n, _))| *n > 0) {
        bar += &format!("<span class={letter} style=\"flex:{n}\" title=\"{name}: {n}\"><b class=l>{letter}</b></span>");
        numbers.push(format!("{letter} {n}"));
    }
    let rows: String = functions
        .iter()
        .map(|f| {
            let owner = f.owner.iter().map(|o| format!("{o}::"));
            let name: String = owner.chain([f.name.clone()]).collect();
            let why = match f.state {
                State::Unreadable(why) => code(why),
                _ if f.external => "Marked <code>external</code>".into(),
                _ => String::new(),
            };
            format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{why}</td></tr>\n",
                f.line,
                esc(&name),
                LEVELS[level(f)].1,
                f.lines
            )
        })
        .collect();
    format!(
        "<details><summary class=file><span>{}</span><span class=bar>{bar}</span><span>{}{}</span></summary>\n\
         <table><tr><th>Line<th>Function<th>Level<th>Lines<th>Why not proved</tr>\n{rows}</table></details>\n",
        esc(path.rsplit('/').next().unwrap()),
        numbers.join(" · "),
        mark(path, functions),
    )
}

fn esc(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// HTML of a text in which backticks mark code.
fn code(text: &str) -> String {
    let parts = text.split('`').enumerate();
    parts
        .map(|(i, part)| match i % 2 {
            0 => esc(part),
            _ => format!("<code>{}</code>", esc(part)),
        })
        .collect()
}

/// The style of the page of librados-rs, and of the views that only this page has. Each level has a pattern besides its
/// color.
const STYLE: &str = "
:root { color-scheme: light dark }
body { font: 15px/1.5 system-ui, sans-serif; max-width: 72rem; margin: 2rem auto; padding: 0 1rem }
table { border-collapse: collapse; margin: .5rem 0 1rem }
th, td { text-align: left; vertical-align: top; padding: .15rem .8rem .15rem 0; border-bottom: 1px solid #8884 }
summary { cursor: pointer }
.file { display: grid; grid-template-columns: 1rem 14rem 1fr 20rem; gap: 1rem; align-items: center }
.file::before { content: \"▸\" }
details[open] > .file::before { content: \"▾\" }
details { margin: .2rem 0 }
details[open] { margin-bottom: 1rem }
.bar { display: flex; gap: 2px; height: 1.2rem }
.bar span { overflow: hidden; min-width: 3px; text-align: center }
.key { display: inline-block; width: 2rem; text-align: center }
b.l { background: #fff; color: #000; padding: 0 .25em; font-size: .75rem }
.C { background: repeating-linear-gradient(45deg, #f47230 0 5px, #b9440a 5px 7px) }
.S { background: repeating-linear-gradient(135deg, #00b894 0 5px, #00705a 5px 7px) }
.T { background: radial-gradient(#7a5300 1.5px, #f2a600 2px) 0 0 / 7px 7px }
.O { background: repeating-linear-gradient(0deg, #ee7fac 0 4px, #a3205a 4px 6px) }
.E { background: repeating-linear-gradient(90deg, #999 0 5px, #555 5px 7px) }
.C, .S, .T, .O, .E { print-color-adjust: exact; forced-color-adjust: none }
pre, .wide { overflow-x: auto }
.wide table { min-width: 90rem }
.wide code { overflow-wrap: anywhere }
.informal td:first-child { border-left: 4px solid #b9440a; padding-left: .5rem }
.names { columns: 18rem; margin-top: 0 }
";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_whole_only_if_the_gate_lists_it() {
        let with = "#[cfg_attr(feature = \"verify\", verus_spec(requires proof::pre(p)))]\nfn f() {}\n";
        let mark = |path, text: &str| mark(path, &functions(path, text));
        assert!(mark(WHOLE[0], with).contains("<b>whole</b>"));
        assert!(mark("src/a.rs", with).contains("not in the gate"));
        assert_eq!(mark("src/a.rs", &format!("{with}fn g() {{}}\n")), "");
        assert_eq!(mark("src/a.rs", "mod b;"), "");
    }

    #[test]
    fn a_row_and_the_totals_show_the_level_of_each_function() {
        let text = "#[cfg_attr(feature = \"verify\", verus_spec(r => ensures proof::post(r)))]\nfn proved() {}\n\
                    #[cfg_attr(feature = \"verify\", verus_spec(requires proof::pre(p)))]\nfn safe() {}\n\
                    #[verifier::external_body]\n\
                    #[cfg_attr(feature = \"verify\", verus_spec(r => ensures proof::post(r)))]\nfn believed() {}\n\
                    impl A {\n    fn open() {\n    }\n}\n\
                    #[verifier::external]\nfn marked() {}\nasync fn waits() {}\n";
        let functions = functions("src/a.rs", text);
        let row = row("src/a.rs", &functions);
        for part in [
            "<span>a.rs</span>",
            "<span>C 1 · S 1 · T 1 · O 2 · E 1</span>",
            "<span class=O style=\"flex:2\" title=\"Outside Verus, open: 2\">",
            "<tr><td>2</td><td>proved</td><td>Contract</td><td>1</td><td></td></tr>",
            "<td>safe</td><td>Safe only</td>",
            "<td>believed</td><td>Trusted</td><td>1</td><td>Marked <code>external</code></td>",
            "<td>A::open</td><td>Outside Verus, open</td><td>2</td><td></td>",
            "<td>marked</td><td>Outside Verus, open</td><td>1</td><td>Marked <code>external</code></td>",
            "<td>waits</td><td>Outside Verus, unreadable</td><td>1</td><td>An <code>async fn</code>",
        ] {
            assert!(row.contains(part), "{part}: {row}");
        }
        let totals = totals(count(&functions));
        assert!(totals.contains("a possible gap</td><td>2</td><td>3</td>"), "{totals}");
        assert!(
            totals.contains("<th>Total</th><td></td><td>6</td><td>7</td>"),
            "{totals}"
        );
    }

    #[test]
    fn the_models_are_read_as_tla_sh_reads_them() {
        let cfg = "SPECIFICATION Spec\nCONSTANTS\n    Ring = 2 \\* INVARIANT No\nINVARIANTS One Two\nPROPERTY Three\n\
                   CHECK_DEADLOCK FALSE\n";
        assert_eq!(rules_of(cfg), ["One", "Two", "Three"]);
        // the last line has no newline
        let mistakes = "# what it is\nOne\ts/a/b/\n# another\nOne\ts/c/d/\nTwo\ts/e/f/";
        assert_eq!(mistakes_of(mistakes), ["One", "One", "Two"]);
        let changed = "# the test\nin\ta_crash_x\n# what it did\nret\ts/a/b/\n";
        assert_eq!(mistakes_of(changed), ["ret"]);
    }

    #[test]
    fn a_layer_shows_its_traced_tests_and_the_others() {
        let source = |path: &str| Source {
            path: path.into(),
            text: "fn helper() {}\n#[test]\nfn a_crash_x() {}\n    #[test]\n    #[should_panic]\n    fn b() {}\n\
                   fn a_crash_helper() {}\n"
                .into(),
        };
        let sources = [source("src/kv.rs"), source("src/kv/tests.rs")];
        assert_eq!(tests_of(&sources[0].text), ["a_crash_x", "b"]);
        let model = Model {
            cfg: "src/kv/model/Kv.cfg".into(),
            rules: vec!["One".into(), "Two".into()],
            mistakes: vec!["One".into(), "One".into()],
            changed_traces: vec!["ret".into()],
        };
        let html = models_of_layer("kv", &[model], &sources);
        for part in [
            "2 rules, 2 planted mistakes, 1 changed traces",
            "<code>One</code>, planted mistakes: 2",
            "<code>Two</code>, planted mistakes: 0",
            "1 of 4 tests are traced",
            "<p>Traced</p><ul class=names><li><code>a_crash_x</code></li></ul>",
            "in <code>src/kv/tests.rs</code></p><ul class=names><li><code>b</code></li></ul>",
        ] {
            assert!(html.contains(part), "{part}: {html}");
        }
        let html = models_of_layer("tree", &[], &[source("src/tree/tests.rs")]);
        assert!(
            html.contains("No model") && html.contains("0 of 2 tests are traced"),
            "{html}"
        );
    }

    #[test]
    fn a_row_that_names_what_is_not_there_fails() {
        let known = [
            "src/a.rs::f",
            "src/a/model/A.cfg::R",
            "src/a/tests.rs::a_crash_t",
            "src/a.rs::t",
        ]
        .map(|name| HashSet::from([name.to_string()]));
        let head = format!(
            "# Title\n\n| A | B |\n|---|---|\n\n| {} |\n|---|\n",
            COLUMNS.join(" | ")
        );
        let good = "| No `x` | #1 | `src/a.rs::f` | `src/a/model/A.cfg::R` | `src/a/tests.rs::a_crash_t` \
                    | `src/a.rs::t`<br>`src/a.rs::t` | `any::lint` | All `else` |";
        let empty = "| Rule | #2 | | | | | | |";
        let table = |row: &str| format!("{head}{empty}\n{row}\n\nMore text.\n");

        let rows = rules(&table(good), &known).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(
            (&rows[0][..2], &rows[1][7][..]),
            (&["Rule".into(), "#2".into()][..], "All `else`")
        );
        let html = rules_table(&rows);
        assert_eq!(html.matches("no proof, no model rule").count(), 1, "{html}");
        assert!(
            html.contains("<code>src/a.rs::t</code><br><code>src/a.rs::t</code>"),
            "{html}"
        );

        // the row is line 9
        for (from, to, column) in [
            ("`src/a.rs::f`", "`src/a.rs::gone`", "Verus proof"),
            ("A.cfg::R", "A.cfg::Gone", "TLA+ rule"),
            ("a_crash_t", "a_crash_gone", "Traced test"),
            ("`src/a/tests.rs::a_crash_t`", "`src/a.rs::t`", "Traced test"),
            ("<br>`src/a.rs::t`", "<br>`src/a.rs::gone`", "Plain test"),
            ("`src/a.rs::f`", "src/a.rs::f", "Verus proof"),
            ("`src/a.rs::f`", "`src/a.rs::f` in part", "Verus proof"),
        ] {
            let bad = good.replacen(from, to, 1);
            assert_ne!(bad, good);
            let error = rules(&table(&bad), &known).unwrap_err();
            let start = format!("docs/coverage.md:9: {column}: not there: ");
            assert!(error.starts_with(&start) && error.lines().count() == 1, "{to}: {error}");
        }
        assert!(
            rules(&table("| Rule | #3 |"), &known)
                .unwrap_err()
                .contains(":9: 2 cells")
        );
        let bare = good.trim_start_matches("| ");
        assert!(
            rules(&table(bare), &known)
                .unwrap_err()
                .contains(":9: a row begins with")
        );
        assert!(rules(&head, &known).unwrap_err().contains("no row"));
        assert!(
            rules(&table(good).replace("Lint", "Lints"), &known)
                .unwrap_err()
                .contains("no table")
        );
    }

    /// The whole run, on the repository as it is.
    #[test]
    fn the_page_of_the_repository_is_made() {
        let page = page(Path::new(env!("CARGO_MANIFEST_DIR")), "Commit x.").unwrap();
        for part in [
            "what the TLA+ models check. Commit x.</p>",
            "<h3>src/tree/</h3>\n<details><summary class=file><span>addr.rs</span>",
            "<td>Bitmap::",
            "<li>The levels are what the source declares. <code>scripts/verus.sh</code>",
            "<h3>uring</h3>",
            "<code>VisibleBeforeDurable</code>",
            "<code>src/kv/model/Kv.cfg::VisibleBeforeDurable</code>",
            "Seq&lt;u8&gt;", // from a trusted file
        ] {
            assert!(page.contains(part), "{part}");
        }
    }
}
