//! Corvi's core: everything that is not UI. Plain Rust, tested without an engine.

pub mod code;
pub mod convert;
pub mod index;
pub mod md;
pub mod text;
pub mod vault;
pub mod views;

pub use index::Index;
pub use vault::{Doc, Rev, SaveError, Vault};
