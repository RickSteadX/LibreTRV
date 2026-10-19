//! Language tables (`languages/<locale>/*.binfab`): localisation key to text.
//!
//! Structural reading (LOCAL, review of doc §6; all 2,033 language binfabs of 103-455 parse to the
//! last byte): a header-less file whose root field 0 is a vector of objects `{f0 key, f1 value,
//! f3 vector}`; keys keep their `$` (`$DisplayName_Gunslinger`). P4 scans for `$` keys followed by
//! `0x18` instead (`P4/models/trove/prefab_ally.py:453-491`).

use std::borrow::Cow;
use std::collections::HashMap;
use std::collections::hash_map::Entry as MapEntry;

use crate::binfab::{self, Failure, Value};
use crate::{Error, Install};

/// Top-level directory of the language tables.
pub const LANGUAGES_DIR: &str = "languages";

/// The entries of one language binfab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageFile<'a> {
    /// Key and text pairs, in file order.
    pub entries: Vec<(Cow<'a, str>, Cow<'a, str>)>,
    /// Elements of the root vector that lack a key or a text.
    pub skipped: usize,
    /// Where the grammar stopped, if it did not reach the end (the entries before it are kept).
    pub failure: Option<Failure>,
}

/// Reads one language binfab.
pub fn parse_language_file(data: &[u8]) -> LanguageFile<'_> {
    let doc = binfab::parse_sections(data);
    let mut entries = Vec::new();
    let mut skipped = 0;
    let items = doc
        .root()
        .and_then(|root| root.items(0))
        .unwrap_or_default();
    for item in items {
        let pair = item.as_object().and_then(|object| {
            let key = object.get(0).and_then(Value::as_bytes)?;
            let text = object.get(1).and_then(Value::as_bytes)?;
            Some((String::from_utf8_lossy(key), String::from_utf8_lossy(text)))
        });
        match pair {
            Some(pair) => entries.push(pair),
            None => skipped += 1,
        }
    }
    LanguageFile {
        entries,
        skipped,
        failure: doc.failure,
    }
}

/// All strings of one locale.
#[derive(Debug, Clone, Default)]
pub struct LanguageTable {
    locale: String,
    entries: HashMap<String, String>,
    /// ASCII-lowercased key to key, for lookups that differ only in case.
    folded: HashMap<String, String>,
    files: usize,
    duplicates: usize,
    incomplete: Vec<(String, Failure)>,
}

impl LanguageTable {
    /// An empty table for `locale`, to be filled with [`LanguageTable::add_file`].
    pub fn new(locale: &str) -> Self {
        Self {
            locale: locale.to_owned(),
            ..Self::default()
        }
    }

    /// Loads every binfab under `languages/<locale>/` (for example `en`, `de`, `pt-br`), adding
    /// the files in path order. Each archive is inflated once, whatever the cache budget, and the
    /// cache is left alone. Fails if the locale has no binfabs.
    pub fn load(install: &Install, locale: &str) -> Result<Self, Error> {
        let prefix = format!("{LANGUAGES_DIR}/{}/", locale.to_ascii_lowercase());
        let selected = install.iter().filter(|entry| {
            entry.extension() == Some("binfab")
                && entry.path().to_ascii_lowercase().starts_with(&prefix)
        });
        let mut files = Vec::new();
        for (entry, data) in install.scan(selected) {
            files.push((entry, data?));
        }
        if files.is_empty() {
            return Err(Error::NotFound(prefix));
        }
        // `scan` reads in archive order; path order decides which text a repeated key keeps.
        files.sort_unstable_by(|a, b| a.0.path().cmp(b.0.path()));
        let mut table = Self::new(locale);
        for (entry, data) in &files {
            table.add_file(entry.path(), data);
        }
        tracing::debug!(
            locale,
            files = table.files,
            strings = table.entries.len(),
            duplicates = table.duplicates,
            "loaded language table"
        );
        Ok(table)
    }

    /// Adds the strings of one language binfab. A key already present keeps its first text.
    /// A file that does not parse to the end contributes the entries before the failure and is
    /// listed in [`LanguageTable::incomplete`].
    pub fn add_file(&mut self, path: &str, data: &[u8]) {
        self.files += 1;
        let file = parse_language_file(data);
        if let Some(failure) = file.failure {
            tracing::warn!(path, %failure, "language table did not parse to the end");
            self.incomplete.push((path.to_owned(), failure));
        }
        for (key, text) in file.entries {
            match self.entries.entry(key.into_owned()) {
                MapEntry::Occupied(_) => self.duplicates += 1,
                MapEntry::Vacant(slot) => {
                    self.folded
                        .entry(slot.key().to_ascii_lowercase())
                        .or_insert_with(|| slot.key().clone());
                    slot.insert(text.into_owned());
                }
            }
        }
    }

    /// The text for a key such as `$DisplayName_Gunslinger`; falls back to a key that differs only
    /// in ASCII case.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries
            .get(key)
            .or_else(|| {
                let original = self.folded.get(&key.to_ascii_lowercase())?;
                self.entries.get(original)
            })
            .map(String::as_str)
    }

    /// The locale this table was loaded for.
    pub fn locale(&self) -> &str {
        &self.locale
    }

    /// Number of distinct keys.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the table holds no strings.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Files read.
    pub fn files(&self) -> usize {
        self.files
    }

    /// Keys seen again after their first file (the first text is kept).
    pub fn duplicates(&self) -> usize {
        self.duplicates
    }

    /// Files that did not parse to the end, with where they stopped.
    pub fn incomplete(&self) -> &[(String, Failure)] {
        &self.incomplete
    }

    /// All key and text pairs, in no particular order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::InstallOptions;
    use crate::archive::tests::write_install;
    use crate::varint::write_uleb;

    /// A language binfab in the 103-455 layout.
    pub(crate) fn language_file(pairs: &[(&str, &str)]) -> Vec<u8> {
        let mut out = vec![0x3E];
        // Element tag: count << 7 | kind 2 << 4 | 0xE, then X = 0.
        write_uleb(((pairs.len() as u64) << 7) | 0x2E, &mut out);
        out.push(0x00);
        for (i, (key, text)) in pairs.iter().enumerate() {
            write_uleb(((i as u64) << 4) | 4, &mut out);
            for (token, s) in [(0x08, key), (0x18, text)] {
                out.push(token);
                write_uleb(s.len() as u64, &mut out);
                out.extend_from_slice(s.as_bytes());
            }
            out.extend([0xBE, 0x03, 0x08, 0x00, 0x08, 0x1E]);
        }
        out.extend([0x08, 0x1E]);
        out
    }

    #[test]
    fn parses_the_structural_layout() {
        let data = language_file(&[
            ("$DisplayName_Gunslinger", "Gunslinger"),
            ("$Hub", "Hub ünïcode"),
        ]);
        let file = parse_language_file(&data);
        assert_eq!(file.failure, None);
        assert_eq!(file.skipped, 0);
        assert_eq!(file.entries.len(), 2);
        assert_eq!(file.entries[1].1, "Hub ünïcode");

        let mut table = LanguageTable::new("en");
        table.add_file("languages/en/ui.binfab", &data);
        table.add_file(
            "languages/en/more.binfab",
            &language_file(&[("$Hub", "Other"), ("$Extra", "x")]),
        );
        assert_eq!(table.get("$DisplayName_Gunslinger"), Some("Gunslinger"));
        assert_eq!(table.get("$displayname_GUNSLINGER"), Some("Gunslinger"));
        assert_eq!(table.get("$Hub"), Some("Hub ünïcode"));
        assert_eq!(table.get("$Missing"), None);
        assert_eq!((table.len(), table.files(), table.duplicates()), (3, 2, 1));
        assert!(table.incomplete().is_empty());
    }

    #[test]
    fn loads_a_locale_with_one_inflation_per_archive() {
        let dir = tempfile::tempdir().expect("tempdir");
        let files = vec![
            (
                "languages/en/b.binfab",
                language_file(&[("$B", "second"), ("$Shared", "from b")]),
            ),
            (
                "languages/en/a.binfab",
                language_file(&[("$A", "first"), ("$Shared", "from a")]),
            ),
            (
                "languages/en/sub/c.binfab",
                language_file(&[("$C", "third")]),
            ),
            ("languages/de/a.binfab", language_file(&[("$A", "erste")])),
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
        let english = LanguageTable::load(&install, "EN").expect("en");
        assert_eq!(
            (english.files(), english.len(), english.duplicates()),
            (3, 4, 1)
        );
        // The first file in path order keeps a repeated key, whatever the archive order.
        assert_eq!(english.get("$Shared"), Some("from a"));
        assert_eq!(english.get("$C"), Some("third"));
        // `languages/en` and `languages/en/sub`, each inflated once although nothing is cached.
        assert_eq!(install.stats().archives_inflated, 2);
        assert!(matches!(
            LanguageTable::load(&install, "fr"),
            Err(Error::NotFound(_))
        ));
    }

    #[test]
    fn keeps_entries_before_a_failure() {
        let mut data = language_file(&[("$A", "a"), ("$B", "b")]);
        let cut = data.len() - 5; // after the second element's text, inside its trailing vector
        data.truncate(cut);
        let file = parse_language_file(&data);
        assert!(file.failure.is_some());
        assert_eq!(file.entries.len(), 2);
        let mut table = LanguageTable::new("en");
        table.add_file("languages/en/cut.binfab", &data);
        assert_eq!(table.incomplete().len(), 1);
        assert_eq!(table.get("$B"), Some("b"));
    }
}
