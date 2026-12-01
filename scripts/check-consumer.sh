#!/usr/bin/env bash
# Build and run a crate which depends on the packaged archives and nothing else of this checkout:
# what a user of the published crates would have.  `cargo package --workspace` must have run.
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(cargo metadata --locked --offline --no-deps --format-version=1 |
    python3 -c 'import json, sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"] == "modtext"))')
packages="$PWD/target/package"
for crate in modtext-schema modtext; do
    [[ -f "$packages/$crate-$version/Cargo.toml" ]] || {
        echo "error: $crate $version has not been packaged; run cargo package --workspace" >&2
        exit 1
    }
done

# The consumer is copied out, so that it is no part of this workspace, and pointed at the
# archives.  It shares the lockfile so that it resolves offline to what was just tested.
work="$PWD/target/release-consumer"
rm -rf "$work"
mkdir -p "$work"
cp -R scripts/consumer/. "$work/"
cp Cargo.lock "$work/Cargo.lock"
cat >>"$work/Cargo.toml" <<TOML

[dependencies]
modtext = { path = "$packages/modtext-$version" }

[patch.crates-io]
modtext-schema = { path = "$packages/modtext-schema-$version" }
TOML
cargo run --quiet --manifest-path "$work/Cargo.toml" --offline --target-dir "$PWD/target/release-consumer-build"
