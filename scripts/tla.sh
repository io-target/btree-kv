#!/bin/bash
# Checks the TLA+ models with TLC, and that TLC reports the mistakes in their .mistakes files.
# First it checks that this machine has a Java and the tla2tools.jar that tla.env names.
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
[[ -f $jar ]] || die "tla2tools.jar of TLA+ $TLA is not at $jar" "run: curl -sSfL --create-dirs -o $jar $url" "or set TLA_JAR to its absolute path"
found=$(sha256sum <"$jar" | cut -d' ' -f1)
[[ $found == "$TLA_SHA256" ]] ||
    die "$jar is not the tla2tools.jar of TLA+ $TLA" "wanted sha256: $TLA_SHA256" "found:         $found" "get it from $url"

# TLC writes its states, and unpacks its standard modules, here and not beside the model or in /tmp.
# UsePerfData is off because Java would leave a folder in /tmp for it.
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
# Runs TLC on $1.tla with $1.cfg.
tlc() {
    java -XX:+UseParallelGC -XX:-UsePerfData -Djava.io.tmpdir="$tmp" -cp "$jar" tlc2.TLC -metadir "$(mktemp -d -p "$tmp")" -config "$1.cfg" "$1.tla"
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
