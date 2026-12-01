#!/usr/bin/env bash
# The checks a candidate for release must pass, here and in CI.  Nothing is published or tagged.
set -euo pipefail
cd "$(dirname "$0")/.."

PYTHONDONTWRITEBYTECODE=1 python3 -m unittest discover -s scripts -p 'test_release.py'
cargo fmt --all -- --check

cargo test --workspace --all-features --locked --offline
cargo clippy --workspace --all-features --all-targets --locked --offline -- -D warnings
RUSTDOCFLAGS='-D warnings' cargo doc --workspace --all-features --no-deps --locked --offline

# The tree-sitter grammar, where there is the tool to test it with.
if command -v tree-sitter >/dev/null; then
    (cd editors/tree-sitter-modtext && tree-sitter test >/dev/null) || {
        echo "error: the tree-sitter grammar's tests fail" >&2
        exit 1
    }
fi

# What is published is crates and nothing else, each with its licenses and a README.
for crate in modtext-schema modtext; do
    files=$(cargo package -p "$crate" --list --allow-dirty --locked --offline)
    for needed in LICENSE-MIT LICENSE-APACHE README.md; do
        grep -qx "$needed" <<<"$files" || {
            echo "error: the $crate package does not hold $needed" >&2
            exit 1
        }
    done
    if grep -E '^(editors|plugin|scripts|tests|examples|\.github)/' <<<"$files"; then
        echo "error: the $crate package holds the files listed above, which are not the crate's" >&2
        exit 1
    fi
done

# Build each crate from the archive which would be uploaded, the later against the earlier.
cargo package --workspace --allow-dirty --locked --offline

# Then use those archives as someone depending on them would.
scripts/check-consumer.sh
