#!/bin/bash
# Checks the TLA+ models with TLC, and that TLC reports the mistakes in their .mistakes files.
# Then it runs the crash tests of each layer with a model, and TLC must accept what they recorded as runs of the model.
# First it checks that this machine has a Java, the tla2tools.jar that tla.env names, and cargo.
set -euo pipefail
cd "$(dirname "$0")/.."
. scripts/tla.env

die() {
    printf 'scripts/tla.sh: %s\n' "$@" >&2
    exit 1
}

jar=${TLA_JAR:-$HOME/.cache/tla2tools-$TLA.jar}
url=https://github.com/tlaplus/tlaplus/releases/download/v$TLA/tla2tools.jar
command -v java >/dev/null || die "java is not on the PATH" "install a Java runtime, 11 or later"
command -v cargo >/dev/null || die "cargo is not on the PATH" "install Rust: https://rustup.rs"
[[ -f $jar ]] || die "tla2tools.jar of TLA+ $TLA is not at $jar" "run: curl -sSfL --create-dirs -o $jar $url" "or set TLA_JAR to its absolute path"
found=$(sha256sum <"$jar" | cut -d' ' -f1)
[[ $found == "$TLA_SHA256" ]] ||
    die "$jar is not the tla2tools.jar of TLA+ $TLA" "wanted sha256: $TLA_SHA256" "found:         $found" "get it from $url"

# TLC writes its states, and unpacks its standard modules, here and not beside the model or in /tmp.
# UsePerfData is off because Java would leave a folder in /tmp for it.
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
# Runs TLC on $1.tla with $1.cfg. The stack is large because a real log has many units, and the model of `wal` walks them
# with a recursive operator.
tlc() {
    java -Xss64m -XX:+UseParallelGC -XX:-UsePerfData -Djava.io.tmpdir="$tmp" -cp "$jar" tlc2.TLC -metadir "$(mktemp -d -p "$tmp")" -config "$1.cfg" "$1.tla"
}
for cfg in src/*/model/*.cfg; do
    model=${cfg%.cfg}
    tlc "$model"
    [[ -f $model.mistakes ]] || continue
    # each mistake goes into a copy of the model, and TLC must report the rule that the line names
    bad=$tmp/${model##*/}
    cp "$cfg" "$bad.cfg"
    while IFS=$'\t' read -r rule edit || [[ -n $rule ]]; do # also a last line with no newline
        if [[ $rule == '#'* ]]; then
            what=${rule#\# }
            continue
        fi
        sed "$edit" "$model.tla" >"$bad.tla"
        ! cmp -s "$model.tla" "$bad.tla" || die "$model.mistakes: this changes nothing in the model: $edit"
        out=$(tlc "$bad") || true # TLC fails when a rule is broken
        grep -qE "(Invariant|Action property) $rule is violated" <<<"$out" || die "$rule does not report this mistake: $what" "$out"
        printf 'mistake reported by %s: %s\n' "$rule" "$what"
        sed -nE 's/^(State [0-9]+): <(\w+).*/  \1: \2/p' <<<"$out"
    done <"$model.mistakes"
done

# ---------------------------------------------------------------- the traces of the crash tests

# Gives the tape on stdin to TLC, in the folder $1. Leaves its output in $out; fails if TLC did not get to its end, or
# if a rule of the model is broken.
replay() {
    mkdir -p "$1"
    cat >"$1/${model}Tape.tla"
    cp "src/$layer/model/$model.tla" "$trace.tla" "$trace.cfg" "$1"
    out=$(tlc "$1/${model}Trace") && grep -q 'No error has been found' <<<"$out" || die "TLC failed, or a rule of the model is broken in a trace" "$out"
}
# The trace number $2 of the tape $1, as a tape of its own.
cut_trace() {
    sed '/^Traces == <<$/q' "$1"
    awk -v want="$2" '$0 == "<<" { n++ } n == want { if (/^>>,?$/) { print ">>"; exit } print }' "$1"
    printf '>>\n====\n'
}
# The event at which TLC stopped in the tape $1, which has one trace: as many events as there are states in a row.
refused_at() {
    local depth
    depth=$(sed -nE 's/^The depth of the complete state graph search is ([0-9]+)\.$/\1/p' <<<"$out")
    [[ -n $depth ]] || die "TLC did not say how far it got" "$out"
    grep '^<<"' "$1" | sed -n "${depth}{s/,\$//;p}"
}

for cfg in src/*/model/*.cfg; do # not the trace folders: a model without one must fail
    layer=${cfg#src/}
    layer=${layer%%/*}
    model=${cfg##*/}
    model=${model%.cfg}
    trace=src/$layer/model/trace/${model}Trace
    [[ -f $trace.cfg ]] || die "no $trace.cfg"
    env "${layer^^}_TRACES=$tmp/traces" cargo test --lib "$layer::tests::a_crash_" | tee "$tmp/tests"
    # from the names of the tests that ran, so that one which is ignored or records nothing fails here
    tests=$(sed -nE "s/^test $layer::tests::(a_crash_\w+) \.\.\. .*/\1/p" "$tmp/tests")
    [[ -n $tests ]] || die "no crash test of $layer ran"
    for test in $tests; do
        tape=$tmp/traces/$test/${model}Tape.tla
        [[ -f $tape ]] || die "$test recorded no traces"
        count=$(grep -c '^<<$' "$tape") || die "$test recorded no traces"
        ! grep -qx '' "$tape" || die "$test recorded a trace with no events"
        replay "$tmp/replay" <"$tape"
        accepted=$out
        for ((n = 1; n <= count; n++)); do
            grep -qxF "<<\"accepted\", $n>>" <<<"$accepted" && continue
            cut_trace "$tape" "$n" >"$tmp/one"
            replay "$tmp/replay" <"$tmp/one"
            die "the model refuses trace $n of $test" "at this event: $(refused_at "$tmp/one")"
        done
        printf 'accepted by the model: %s traces of %s\n' "$count" "$test"
    done

    good=
    while IFS=$'\t' read -r event edit || [[ -n $event ]]; do
        if [[ $event == '#'* ]]; then
            what=${event#\# }
            continue
        fi
        if [[ $event == in ]]; then
            # the changes below go into the last trace of this test
            tape=$tmp/traces/$edit/${model}Tape.tla
            [[ -f $tape ]] || die "$trace.mistakes: no such crash test: $edit"
            good=$tmp/good
            cut_trace "$tape" "$(grep -c '^<<$' "$tape")" >"$good"
            continue
        fi
        [[ -n $good ]] || die "$trace.mistakes: no line says which test this change is for: $edit"
        sed "$edit" "$good" >"$tmp/bad"
        ! cmp -s "$good" "$tmp/bad" || die "$trace.mistakes: this changes nothing in the trace: $edit"
        replay "$tmp/replay" <"$tmp/bad"
        ! grep -q '^<<"accepted"' <<<"$out" || die "the model accepts this changed trace: $what"
        at=$(refused_at "$tmp/bad")
        [[ $at == "<<\"$event\""* ]] || die "this changed trace is not refused at $event but at $at: $what"
        printf 'changed trace refused at %s: %s\n' "$at" "$what"
    done <"$trace.mistakes"
done
