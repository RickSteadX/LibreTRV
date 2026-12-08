//! Chat anti-spam (data/chat_spam.yaml; docs/flows.md "Chat anti-spam"), the plan's decision 9:
//! the repeat filter of channel lines ([`Recent`], `crate::chat::spread`), the invite gap `crate::friends` paces `/joinme` by, and the
//! channel cap the AS answers a join past with `$ChatError_TooManyChannels`. The pace and length
//! of every line are `crate::chat::refusal`'s, the phones' cooldown data/broadcasts.yaml's.
//! Mastery gates are off: trvd serves no custom channel.

use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use serde::Deserialize;

const CHAT_SPAM_YAML: &str = include_str!("../../../data/chat_spam.yaml");

/// data/chat_spam.yaml.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ChatSpamData {
    pub(crate) repeat: RepeatData,
    pub(crate) invites: InvitesData,
    pub(crate) channels: ChannelsData,
}

/// The repeat filter (data/chat_spam.yaml `repeat`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RepeatData {
    /// How many of the speaker's last lines a line may not repeat; 0 turns the filter off.
    pub(crate) lines: usize,
    /// Within how many seconds.
    pub(crate) window_s: u64,
    /// The language key of the system line that answers a repeat.
    pub(crate) answer: String,
}

/// The invites' pace (data/chat_spam.yaml `invites`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InvitesData {
    pub(crate) gap_s: u64,
}

/// The channels a session keeps (data/chat_spam.yaml `channels`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ChannelsData {
    pub(crate) most: usize,
}

/// The built-in data/chat_spam.yaml.
pub(crate) fn data() -> &'static ChatSpamData {
    static DATA: LazyLock<ChatSpamData> =
        LazyLock::new(|| serde_norway::from_str(CHAT_SPAM_YAML).expect("data/chat_spam.yaml"));
    &DATA
}

/// The time between two invites of one session.
pub(crate) fn invite_gap() -> Duration {
    Duration::from_secs(data().invites.gap_s)
}

/// Why a chat line or join was refused, for telemetry (data/telemetry.yaml `refusals`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpamRefusal {
    /// The line repeats one of the speaker's last.
    Repeated,
    /// A join past the channels a session keeps.
    TooManyChannels,
}

/// A session's last relayed lines, as a hash of each text, case and spacing aside, and when it
/// went; no text is kept.
#[derive(Debug, Default)]
pub(crate) struct Recent(VecDeque<(u64, Instant)>);

/// The hash [`Recent`] keeps of `text`; `None` for an empty line or with the filter off.
fn line_hash(text: &str) -> Option<u64> {
    let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
    if data().repeat.lines == 0 || words.is_empty() {
        return None;
    }
    let mut hasher = DefaultHasher::new();
    words.hash(&mut hasher);
    Some(hasher.finish())
}

impl Recent {
    /// Whether `text`, said at `now`, repeats one of the last `repeat.lines` lines kept within
    /// `repeat.window_s`. An empty line never does.
    pub(crate) fn repeats(&mut self, text: &str, now: Instant) -> bool {
        let Some(line) = line_hash(text) else {
            return false;
        };
        let window = Duration::from_secs(data().repeat.window_s);
        self.0
            .retain(|(_, at)| now.saturating_duration_since(*at) < window);
        self.0.iter().any(|(kept, _)| *kept == line)
    }

    /// Keeps `text`, relayed at `now`, for [`Recent::repeats`]; the oldest goes past
    /// `repeat.lines`.
    pub(crate) fn keep(&mut self, text: &str, now: Instant) {
        let Some(line) = line_hash(text) else {
            return;
        };
        if self.0.len() >= data().repeat.lines {
            self.0.pop_front();
        }
        self.0.push_back((line, now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line again within the window is refused, case and spacing aside, and goes again once
    /// the window or three other lines have passed; a line never kept (not relayed) is no
    /// repeat.
    #[test]
    fn a_line_repeated_soon_is_refused() {
        let data = data();
        assert_eq!((data.repeat.lines, data.repeat.window_s), (3, 30));
        assert_eq!((data.invites.gap_s, data.channels.most), (3, 4));
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut recent = Recent::default();
        // Said and relayed, as `crate::chat::spread` keeps a line.
        let mut said = |text: &str, s| {
            let repeats = recent.repeats(text, at(s));
            if !repeats {
                recent.keep(text, at(s));
            }
            repeats
        };
        assert!(!said("Selling  Dragon egg", 0));
        assert!(said("selling dragon EGG ", 5));
        assert!(!said("selling dragon egg", 31));
        for (s, other) in [(32, "a"), (33, "b"), (34, "c")] {
            assert!(!said(other, s));
        }
        assert!(!said("selling dragon egg", 35));
        assert!(!said("  ", 36));
        assert!(!said("  ", 37));
        assert!(!recent.repeats("buying a sword", at(38)));
        assert!(!recent.repeats("buying a sword", at(39)), "never relayed");
    }
}
