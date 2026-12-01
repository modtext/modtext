//! The stored form of a document: the flatbuffer described by `flatbuffers/storage.fbs`.
//!
//! The code in `generated` is written by `flatc` from that schema and kept in the repository,
//! so that building needs neither `flatc` nor a particular version of it.  After changing the
//! schema, run `./regenerate.sh` with the `flatc` whose version matches the `flatbuffers`
//! crate in the workspace's Cargo.toml.

#[allow(warnings, clippy::all)]
#[rustfmt::skip]
mod generated;

pub mod mod_text {
    pub use super::generated::mod_text::types::*;
}
