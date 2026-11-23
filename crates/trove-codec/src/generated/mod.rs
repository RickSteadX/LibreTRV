//! Message types generated from the schema sets under `protocol/schemas/`, one module per set.
//!
//! `build.rs` writes each set's items to `OUT_DIR/<module>.rs` and its module text to `<module>.md`;
//! the generated code is formatted by prettyplease.

#[doc = include_str!(concat!(env!("OUT_DIR"), "/exe_103_457.md"))]
pub mod exe_103_457 {
    include!(concat!(env!("OUT_DIR"), "/exe_103_457.rs"));
}

#[doc = include_str!(concat!(env!("OUT_DIR"), "/p1_103_453.md"))]
pub mod p1_103_453 {
    include!(concat!(env!("OUT_DIR"), "/p1_103_453.rs"));
}

#[doc = include_str!(concat!(env!("OUT_DIR"), "/p1_103_455.md"))]
pub mod p1_103_455 {
    include!(concat!(env!("OUT_DIR"), "/p1_103_455.rs"));
}
