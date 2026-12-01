#!/bin/sh
# Writes src/generated from flatbuffers/storage.fbs.  The flatc used must be the version of the
# flatbuffers crate named in the workspace's Cargo.toml: the generated code checks this when
# it is compiled.
set -eu
cd "$(dirname "$0")"
rm -rf src/generated
flatc --rust --rust-module-root-file -o src/generated flatbuffers/storage.fbs
