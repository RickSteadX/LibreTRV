//! The class table: one entry per `prefabs/class/*.binfab`.
//!
//! LOCAL (docs/research/s6-content-census.md §4): `prefabs/class` holds 20 header-less binfabs, all
//! of which parse to the last byte with the doc §4.5 grammar. In the 18 full class prefabs the root's
//! field 0 is the display-name key (`$DisplayName_Gunslinger`); the two `_ultimate` files are small
//! variants, one with its own key (`$DisplayName_DracolyteUltimate`) and one with an empty field 0.
//! Four file names differ from their keys: `adventurer` (Boomeranger), `icemage` (IceSage),
//! `piratelord` (Pirate) and `spirittank` (Revenant).

use serde::Serialize;

use crate::binfab;
use crate::tables::LanguageTable;
use crate::{Error, Install};

/// Directory of the class prefabs.
pub const CLASS_DIR: &str = "prefabs/class";

/// One playable class prefab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClassInfo {
    /// The file stem, e.g. `gunslinger` or `dracolyte_ultimate`.
    pub id: String,
    /// Field 0 of the root object when it is a `$` localisation key, e.g. `$DisplayName_Gunslinger`.
    pub display_key: Option<String>,
    /// The key's text in the language table given to [`load_classes`].
    pub display_name: Option<String>,
    /// Whether the file is a variant of a base class (INFERRED from the `_ultimate` suffix: those
    /// two files are much smaller than the full class prefabs).
    pub is_variant: bool,
}

/// Reads every binfab directly in [`CLASS_DIR`], sorted by id, resolving display names in
/// `language` (normally the English table). The archive is inflated once, whatever the cache
/// budget.
pub fn load_classes(install: &Install, language: &LanguageTable) -> Result<Vec<ClassInfo>, Error> {
    let selected = install
        .entries_in_dir(CLASS_DIR)
        .filter(|entry| entry.extension() == Some("binfab"));
    let mut classes = Vec::new();
    for (entry, data) in install.scan(selected) {
        classes.push(class_info(entry.name(), &data?, language));
    }
    classes.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(classes)
}

/// Builds the [`ClassInfo`] of one class binfab named `file_name`.
pub fn class_info(file_name: &str, data: &[u8], language: &LanguageTable) -> ClassInfo {
    let id = file_name
        .strip_suffix(".binfab")
        .unwrap_or(file_name)
        .to_owned();
    let doc = binfab::parse_sections(data);
    if let Some(failure) = doc.failure {
        tracing::warn!(class = %id, %failure, "class prefab did not parse to the end");
    }
    let display_key = doc
        .root()
        .and_then(|root| root.str(0))
        .filter(|key| key.starts_with('$'))
        .map(str::to_owned);
    let display_name = display_key
        .as_deref()
        .and_then(|key| language.get(key))
        .map(str::to_owned);
    ClassInfo {
        is_variant: id.ends_with("_ultimate"),
        id,
        display_key,
        display_name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::InstallOptions;
    use crate::archive::tests::write_install;
    use crate::tables::language::tests::language_file;

    #[test]
    fn loads_the_class_directory() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut knight = vec![0x08, 0x13];
        knight.extend(b"$DisplayName_Knight");
        knight.push(0x1E);
        let files = vec![
            (
                "prefabs/class/knight_ultimate.binfab",
                vec![0x08, 0x00, 0x1E],
            ),
            ("prefabs/class/knight.binfab", knight),
            ("prefabs/class/readme.txt", b"not a class".to_vec()),
            ("prefabs/class/sub/other.binfab", vec![0x1E]),
            (
                "languages/en/ui.binfab",
                language_file(&[("$DisplayName_Knight", "Knight")]),
            ),
        ];
        write_install(dir.path(), &files);
        let install = Install::open_with(
            dir.path(),
            InstallOptions {
                cache_budget_bytes: 0,
                verify_hashes: true,
            },
        )
        .expect("open");
        let english = LanguageTable::load(&install, "en").expect("en");
        let classes = load_classes(&install, &english).expect("classes");
        let summary: Vec<_> = classes
            .iter()
            .map(|c| (c.id.as_str(), c.display_name.as_deref(), c.is_variant))
            .collect();
        assert_eq!(
            summary,
            [
                ("knight", Some("Knight"), false),
                ("knight_ultimate", None, true)
            ]
        );
        // One inflation for the language archive and one for the class archive, unless that one
        // is stored blocks (as these few small files deflate to), which are read in place.
        let knight = install
            .entry("prefabs/class/knight.binfab")
            .expect("knight");
        let in_place = install.in_place(install.archive_of(knight).expect("archive"));
        assert_eq!(install.stats().archives_inflated, 2 - u64::from(in_place));
    }

    #[test]
    fn reads_the_display_key() {
        let mut language = LanguageTable::new("en");
        language.add_file(
            "languages/en/ui.binfab",
            &language_file(&[("$DisplayName_Revenant", "Revenant")]),
        );
        let mut data = vec![0x08, 0x15];
        data.extend(b"$DisplayName_Revenant");
        data.extend([0x18, 0x00, 0x1E]);
        assert_eq!(
            class_info("spirittank.binfab", &data, &language),
            ClassInfo {
                id: "spirittank".into(),
                display_key: Some("$DisplayName_Revenant".into()),
                display_name: Some("Revenant".into()),
                is_variant: false,
            }
        );
        let variant = class_info(
            "dinotamer_ultimate.binfab",
            &[0x08, 0x00, 0x18, 0x00, 0x1E],
            &language,
        );
        assert_eq!((variant.display_key, variant.is_variant), (None, true));
    }
}
