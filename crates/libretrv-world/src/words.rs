//! The profanity filter's word list (data/word_list.yaml). trvd sends it at every login as
//! `NM_WORD_LIST {0: list, 1: language}`. The client's Settings > Social > Profanity Filter
//! replaces its words with `******` in chat (`FUN_14020c250` parses it per language,
//! `FUN_14020b9b0` filters).

use std::sync::LazyLock;

use serde::Deserialize;

const WORD_LIST_YAML: &str = include_str!("../../../data/word_list.yaml");

/// The shortest word of the `inside` list a name may not hold anywhere (shorter ones sit
/// inside too many plain words).
pub const INSIDE_MIN: usize = 6;

/// data/word_list.yaml, read: the client's five lists in their order.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WordList {
    /// The language the client files the lists under (`NM_WORD_LIST` f1).
    pub language: String,
    /// Words filtered as whole words.
    pub whole: Vec<String>,
    /// Words filtered wherever they appear.
    pub inside: Vec<String>,
    /// Words filtered at the start of a word.
    pub starts: Vec<String>,
    /// Words filtered at the end of a word.
    pub ends: Vec<String>,
    /// Staff tags.
    pub reserved: Vec<String>,
}

fn put_varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push((value as u8 & 0x7F) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

impl WordList {
    /// The built-in data/word_list.yaml.
    pub fn builtin() -> &'static Self {
        static LIST: LazyLock<WordList> = LazyLock::new(|| {
            serde_norway::from_str(WORD_LIST_YAML).expect("data/word_list.yaml reads")
        });
        &LIST
    }

    /// The five lists in the client's order.
    #[must_use]
    pub fn lists(&self) -> [&[String]; 5] {
        [
            &self.whole,
            &self.inside,
            &self.starts,
            &self.ends,
            &self.reserved,
        ]
    }

    /// `NM_WORD_LIST` field 0: the five lists in the client's layout.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for (index, words) in (0u64..).zip(self.lists()) {
            put_varint(&mut out, 0x3E + 128 * index);
            put_varint(&mut out, (words.len() as u64) << 4 | 8);
            out.push(0);
            for (n, word) in (0u64..).zip(words) {
                put_varint(&mut out, n << 4 | 4);
                put_varint(&mut out, word.len() as u64);
                out.extend_from_slice(word.as_bytes());
            }
            out.push(8);
        }
        out.push(0x1E);
        out
    }

    /// Whether a player may not take `name`. Its parts are split at `_`, digits and a
    /// lower-case letter followed by a capital. One of its parts, or the whole of its letters,
    /// is a word of the `whole`, `inside`, `starts` or `ends` lists. Or it holds an `inside`
    /// word of [`INSIDE_MIN`] letters or more anywhere. Or it holds a staff tag of the
    /// `reserved` list. Case aside.
    #[must_use]
    pub fn refuses_name(&self, name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        let letters: String = lower.chars().filter(char::is_ascii_alphabetic).collect();
        let listed = |part: &str| {
            !part.is_empty()
                && self.lists()[..4]
                    .iter()
                    .any(|list| list.iter().any(|word| word.eq_ignore_ascii_case(part)))
        };
        let inside = self.inside.iter().filter(|word| word.len() >= INSIDE_MIN);
        let reserved = self.reserved.iter().map(|tag| tag.to_ascii_lowercase());
        parts(name).iter().any(|part| listed(part))
            || listed(&letters)
            || inside
                .map(|word| word.to_ascii_lowercase())
                .any(|word| letters.contains(&word))
            || reserved.into_iter().any(|tag| lower.contains(&tag))
    }
}

/// The parts of `name`, lower case: split at `_`, at digits, and where a lower-case letter meets
/// a capital.
fn parts(name: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut part = String::new();
    let mut last_lower = false;
    for c in name.chars() {
        let boundary = !c.is_ascii_alphabetic() || (c.is_ascii_uppercase() && last_lower);
        if boundary && !part.is_empty() {
            parts.push(std::mem::take(&mut part));
        }
        if c.is_ascii_alphabetic() {
            part.push(c.to_ascii_lowercase());
        }
        last_lower = c.is_ascii_lowercase();
    }
    if !part.is_empty() {
        parts.push(part);
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list_of(whole: &[&str]) -> WordList {
        WordList {
            language: "en".to_owned(),
            whole: whole.iter().map(|word| (*word).to_owned()).collect(),
            inside: Vec::new(),
            starts: Vec::new(),
            ends: Vec::new(),
            reserved: Vec::new(),
        }
    }

    /// Each list is a tagged field (0x3E, then 128 more per list) holding a count and its words;
    /// a 0x1E closes the five.
    #[test]
    fn encodes_in_the_client_layout() {
        let bytes = list_of(&["ab"]).encode();
        assert_eq!(
            bytes,
            [
                0x3E, 0x18, 0, 0x04, 0x02, b'a', b'b', 8, //
                0xBE, 0x01, 0x08, 0, 8, //
                0xBE, 0x02, 0x08, 0, 8, //
                0xBE, 0x03, 0x08, 0, 8, //
                0xBE, 0x04, 0x08, 0, 8, //
                0x1E,
            ]
        );
    }

    /// The built-in lists read, each sorted without repeats, in plain ASCII.
    #[test]
    fn builtin_lists_are_sorted() {
        let list = WordList::builtin();
        assert_eq!(list.language, "en");
        for words in &list.lists()[..4] {
            assert!(!words.is_empty());
            assert!(words.windows(2).all(|pair| pair[0] < pair[1]), "{words:?}");
            assert!(
                words
                    .iter()
                    .all(|word| word.bytes().all(|b| b.is_ascii_lowercase()))
            );
        }
    }

    /// Names made of a listed word or holding a staff tag are refused. Plain ones, and words that
    /// only hold a short listed word, are not.
    #[test]
    fn refuses_listed_names() {
        let list = WordList::builtin();
        let refused = |name: &str| list.refuses_name(name);
        let whole = &list.whole[0];
        let tag = &list.reserved[0];
        for name in [
            whole.clone(),
            format!("{}_{whole}", "Big"),
            format!("Big{}", capitalised(whole)),
            format!("{whole}99"),
            format!("Mr{}", capitalised(tag)),
            format!("{}Knight", list.reserved[2].to_ascii_uppercase()),
        ] {
            assert!(refused(&name), "{name}");
        }
        for name in [
            "Gunslinger",
            "Classic_Bassist",
            "Peacock",
            "Grape",
            "Dracolyte7",
            "Therapist",
        ] {
            assert!(!refused(name), "{name}");
        }
    }

    fn capitalised(word: &str) -> String {
        let mut chars = word.chars();
        chars.next().map_or_else(String::new, |first| {
            first.to_ascii_uppercase().to_string() + chars.as_str()
        })
    }
}
