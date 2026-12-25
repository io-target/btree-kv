#!/bin/bash
# Runs the Verus proofs, after a check that this machine has the Verus release and the Rust that verus.env names.
set -euo pipefail
cd "$(dirname "$0")/.."
. scripts/verus.env

die() {
    printf 'scripts/verus.sh: %s\n' "$@" >&2
    exit 1
}

# First: without its Rust, even `verus --version` fails. `list`, because `rustup which` installs what is missing.
rustup toolchain list | grep "^$VERUS_RUST-" >/dev/null ||
    die "Rust $VERUS_RUST is not installed" "run: rustup toolchain install $VERUS_RUST --profile minimal"

get="get it from https://github.com/verus-lang/verus/releases/tag/release/$VERUS and put its folder first on the PATH"
command -v verus >/dev/null || die "Verus $VERUS is not on the PATH" "$get"
found=$(verus --version 2>&1) || true
[[ $found == *"Version: $VERUS"* ]] ||
    die "wanted: Verus $VERUS" "found:  $(command -v verus), which says:" "$found" "$get"

exec cargo verus verify --features verify
