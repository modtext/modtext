# Task runner for modtext.  `just` on its own lists everything.
#
# The recipes are thin on purpose: the logic lives in scripts/, so it is equally runnable from a
# terminal, from CI, or from another script without going through just at all.  Releasing is
# described in RELEASING.mt.

set positional-arguments

_default:
    @just --list --unsorted

# Build the workspace.
build *args:
    cargo build --workspace "$@"

# Run the tests.
test *args:
    cargo test --workspace "$@"

# Format the Rust code.
fmt:
    cargo fmt --all

# Run clippy, with warnings as errors.
lint:
    cargo clippy --workspace --all-targets -- -D warnings

# Write each README's MarkDown again from its %Text.
readmes:
    ./scripts/readmes.sh

# Write the tree-sitter parser again from its grammar, and test it.
grammar:
    cd editors/tree-sitter-modtext && tree-sitter generate && tree-sitter test

# Write the code for the stored form again from its schema.
schema:
    ./schema/regenerate.sh

# Fetch what a release is checked against.  This may use the network.
release-prepare:
    ./scripts/prepare-release.sh

# Run every check a release must pass.  Publishes and tags nothing.
release-check:
    ./scripts/check-release.sh

# List what would be published, in order.  Reads nothing from the network.
release-plan *args:
    ./scripts/release.sh --plan "$@"

# Check the registry and run every check.  Publishes and tags nothing.
release-dry-run *args:
    ./scripts/release.sh --dry-run "$@"

# Ask the registry what is published, and record it.
release-status *args:
    ./scripts/release.sh --status "$@"

# Publish to crates.io and tag each crate.  This cannot be undone.
release *args:
    ./scripts/release.sh "$@"
