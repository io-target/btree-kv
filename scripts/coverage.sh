#!/bin/bash
# Writes target/coverage.html: where the Verus contracts are in the source, what the TLA+ models check, which tests are
# replayed against them, and what the proofs trust. It only reads files: it runs no proof and no TLC, and needs only
# cargo. It fails if docs/coverage.md names a proof, a model rule or a test that is not there.
set -euo pipefail
cd "$(dirname "$0")/.."
exec cargo run --quiet --example coverage
