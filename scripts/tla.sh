#!/bin/bash
# Checks the TLA+ models with TLC, after a check that this machine has a Java and the tla2tools.jar that tla.env names.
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
for cfg in src/*/model/*.cfg; do
    java -XX:+UseParallelGC -XX:-UsePerfData -Djava.io.tmpdir="$tmp" -cp "$jar" tlc2.TLC -metadir "$tmp/states" -config "$cfg" "${cfg%.cfg}.tla"
done
