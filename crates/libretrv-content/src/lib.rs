//! Read-only loaders for the TRV client's own content: the `.tfi/.tfa` archive tree, `kiwib`
//! blueprints and binfab prefabs, plus the build fingerprint and the tables the server needs from
//! them (classes, the block palette, language strings). [`kiwi`] reads and writes the map columns
//! of `WORLD_MAP_DATA`, which travel on the wire rather than in the install.
//!
//! Format knowledge comes from prior art P4 (AallynReed/BetterTroveTools, MIT License; see
//! `THIRD_PARTY_NOTICES.md`) as restated and checked in `docs/research/p4-content-formats.md`, and
//! from the measurements in `docs/research/s6-content-census.md`. Modules ported from P4 name their
//! source in a header comment. Where the docs mark a reading INFERRED, the code says so.
//!
//! # Read-only
//!
//! [`Install`] opens only `index.tfi` and `archive<N>.tfa` files, and [`BuildFingerprint`] only
//! `manifest.txt` (for its first line) and `Trove_x64.exe`, all read-only. Nothing is written anywhere
//! but the new folder a content pack goes to ([`pack::write`]), and per-user files (`Trove.cfg`,
//! `GlyphClient.cfg`, `Logs/`) are never opened.
//!
//! # Not supported
//!
//! `.tmod` mod packages (doc §3) are not read: the install has none, and mods are a client-side
//! feature the server does not need.
//!
//! # Example
//!
//! ```no_run
//! use libretrv_content::{Install, tables};
//!
//! # fn main() -> Result<(), libretrv_content::Error> {
//! let install = Install::open("Trove/Games/Trove/Live")?;
//! let english = tables::LanguageTable::load(&install, "en")?;
//! for class in tables::load_classes(&install, &english)? {
//!     println!("{} -> {:?}", class.id, class.display_name);
//! }
//! let bytes = install.read("prefabs/blocks/mapping/mapping.binfab")?;
//! let palette = tables::BlockPalette::parse(&bytes)?;
//! println!("{} palette entries", palette.len());
//! # Ok(())
//! # }
//! ```

pub mod archive;
pub mod binfab;
pub mod blueprint;
mod cache;
pub mod dungeon;
mod error;
pub mod fingerprint;
pub mod granny;
pub mod hash;
pub mod inflate;
pub mod kiwi;
pub mod pack;
mod reader;
pub mod tables;
pub mod varint;

pub use archive::{Archive, Entry, Install, InstallOptions, Stats};
pub use blueprint::{Blueprint, BlueprintError};
pub use cache::CacheStats;
pub use error::Error;
pub use fingerprint::{BuildFingerprint, Sha256Digest};
pub use hash::trv_hash;

/// A data file's format tag as this build names it: a tag under the project's former name
/// (`troveps-map-columns/1`), which every file written before the rename carries, becomes its
/// `trv-` form (`trv-map-columns/1`); any other tag stays as it is. Readers compare this, so the
/// files written before the rename still read.
#[must_use]
pub fn current_format(tag: &str) -> std::borrow::Cow<'_, str> {
    match tag.strip_prefix("troveps-") {
        Some(rest) => format!("trv-{rest}").into(),
        None => tag.into(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_tag_of_the_former_name_reads_as_this_builds() {
        let current = |tag| super::current_format(tag).into_owned();
        assert_eq!(current("troveps-world-entry/2"), "trv-world-entry/2");
        assert_eq!(current("trv-world-entry/2"), "trv-world-entry/2");
        assert_eq!(current("troveps"), "troveps");
        assert_eq!(current("other/1"), "other/1");
    }
}
