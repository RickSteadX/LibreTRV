//! What the telemetry knows of the client's calls: data/telemetry.yaml, read once.
//!
//! Every name of the file is checked against the names trvd knows: the schema set's net events
//! (`net_events::SIGNATURES`), trvd's own event names that the set lacks, the file's
//! `observed_names:` and the message types, whose ids the file gives and the set confirms. A row
//! naming anything else is skipped with a warning. The known names are interned once, so that a
//! connection's tally keys a call by a small [`CallId`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::LazyLock;

use libretrv_codec::Message;
use libretrv_codec::generated::exe_103_457 as wire;
use serde::Deserialize;
use tracing::warn;

use super::Thresholds;

/// The file, built into trvd.
const TELEMETRY_YAML: &str = include_str!("../../../../data/telemetry.yaml");

/// Event names trvd uses that the schema set lacks (the others are in `SIGNATURES`).
const TRVD_NAMES: [&str; 7] = [
    crate::world::net_event::PING,
    crate::world::net_event::EQUIP,
    crate::world::net_event::LOOT,
    crate::world::net_event::DELETE_BLOCK_ITEM,
    crate::world::net_event::APPLY_EFFECTS,
    crate::world::net_event::SET_RANDOM_COLLECTABLE_NAME,
    crate::protocol::QUEUED_TEXT,
];

/// The session-data inners the client builds, which the set's top-level names do not list.
const INNER_TYPES: [(&str, u32); 9] = [
    ("CHANNEL_JOIN", wire::ChannelJoin::TYPE_ID),
    ("SD_LOGIN_FOLLOWUP", wire::SdLoginFollowup::TYPE_ID),
    ("SD_SET_PRESENCE", wire::SdSetPresence::TYPE_ID),
    ("SD_SET_LANGUAGE", wire::SdSetLanguage::TYPE_ID),
    ("SD_SEND_CHAT", wire::SdSendChat::TYPE_ID),
    ("SD_JOIN_WORLD", wire::SdJoinWorld::TYPE_ID),
    ("SD_ATLAS_JOIN", wire::SdAtlasJoin::TYPE_ID),
    ("NM_CHANNEL_LEFT", wire::NmChannelLeft::TYPE_ID),
    ("SOCIAL_ENTRY", wire::SocialEntry::TYPE_ID),
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    schema_set: String,
    observed_names: Vec<String>,
    areas: BTreeMap<u32, String>,
    named_areas: BTreeMap<String, String>,
    client_events: Vec<String>,
    client_messages: BTreeMap<String, MessageRow>,
    answer_messages: BTreeMap<String, String>,
    replies: Vec<ReplyRule>,
    silent: Vec<String>,
    officially_answered: Vec<String>,
    refusals: BTreeMap<String, RefusalClass>,
    notes: Vec<NoteRow>,
    thresholds: Thresholds,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MessageRow {
    id: String,
    conn: String,
}

/// A request the client waits on, as `replies:` gives it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReplyRule {
    /// The request.
    pub(crate) ask: String,
    /// What answers it.
    pub(crate) answers: Vec<String>,
    /// What trvd sends when it refuses it.
    #[serde(default)]
    pub(crate) refused: Vec<String>,
    /// Answered later than this is late.
    pub(crate) late_ms: u64,
    /// Open longer than this is never answered.
    #[serde(default = "default_never_ms")]
    pub(crate) never_ms: u64,
    /// Whether an answer can also go to other players: it then closes the request only when it
    /// is about the connection's own entity.
    #[serde(default)]
    pub(crate) shared: bool,
    /// Where the bounds come from.
    pub(crate) src: String,
}

fn default_never_ms() -> u64 {
    30_000
}

/// Why a refusal happened, by its type (`refusals:`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RefusalClass {
    Admission,
    Cost,
    Ownership,
    Cooldown,
    Misuse,
    DataMiss,
}

impl RefusalClass {
    fn issue_class(self) -> &'static str {
        match self {
            Self::Admission => "refused/admission",
            Self::Cost => "refused/cost",
            Self::Ownership => "refused/ownership",
            Self::Cooldown => "refused/cooldown",
            Self::Misuse => "refused/misuse",
            Self::DataMiss => "refused/data_miss",
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoteRow {
    phrase: String,
    class: NoteClass,
}

/// The class of a `note_event` reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum NoteClass {
    Layout,
    Refused,
    ByDesign,
}

/// Whether the client waits for an answer to a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Expects {
    Answer,
    Unknown,
    None,
}

impl Expects {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Answer => "answer",
            Self::Unknown => "unknown",
            Self::None => "none",
        }
    }

    pub(crate) fn from_name(name: &str) -> Self {
        match name {
            "answer" => Self::Answer,
            "none" => Self::None,
            _ => Self::Unknown,
        }
    }
}

/// What closes a request ([`Rule`]): a net event or message type by name, or an item RPC's
/// answer, `ReceiveItemRPC` whose param 1 names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    Name(CallId),
    ItemRpc(CallId),
}

/// A reply rule's answers, interned.
#[derive(Debug)]
pub(crate) struct Rule {
    pub(crate) answers: Vec<Answer>,
    pub(crate) refused: Vec<Answer>,
}

impl Rule {
    /// Whether an answer of this rule is an item RPC's.
    pub(crate) fn wants_item_rpc(&self) -> bool {
        self.answers
            .iter()
            .chain(&self.refused)
            .any(|answer| matches!(answer, Answer::ItemRpc(_)))
    }
}

/// The answer that names an item RPC's: `ReceiveItemRPC`, its param 1 the RPC.
pub(crate) const ITEM_RPC_ANSWER: &str = "ReceiveItemRPC";

/// A known name, interned ([`Catalog::id`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct CallId(pub(crate) u16);

/// data/telemetry.yaml, checked.
#[derive(Debug)]
pub(crate) struct Catalog {
    /// The schema set the names are checked against.
    pub(crate) schema_set: String,
    pub(crate) thresholds: Thresholds,
    names: Vec<&'static str>,
    ids: HashMap<&'static str, CallId>,
    message_ids: HashMap<u32, CallId>,
    areas: BTreeMap<u32, String>,
    named_areas: HashMap<String, String>,
    client_events: Vec<String>,
    /// Each client message with its connection.
    client_messages: Vec<(String, String)>,
    replies: Vec<ReplyRule>,
    /// Each of `replies` interned, by the same index.
    rules: Vec<Rule>,
    /// The rule of each request: its name, and an item RPC's own.
    asks: HashMap<(CallId, Option<CallId>), u16>,
    silent: HashSet<String>,
    officially_answered: HashSet<String>,
    refusals: HashMap<String, RefusalClass>,
    notes: Vec<(String, NoteClass)>,
}

/// The catalogue trvd runs with.
pub(crate) fn catalog() -> &'static Catalog {
    static CATALOG: LazyLock<Catalog> = LazyLock::new(|| {
        let (catalog, skipped) = Catalog::load(TELEMETRY_YAML)
            .unwrap_or_else(|error| panic!("data/telemetry.yaml does not read: {error}"));
        for row in skipped {
            warn!(row = %row, "data/telemetry.yaml names a call trvd does not know; row skipped");
        }
        catalog
    });
    &CATALOG
}

impl Catalog {
    /// Reads `text`; also gives the rows skipped for a name trvd does not know.
    pub(crate) fn load(text: &str) -> Result<(Self, Vec<String>), serde_norway::Error> {
        let file: File = serde_norway::from_str(text)?;
        let mut skipped = Vec::new();
        let mut names: Vec<&'static str> = Vec::new();
        let mut message_names: HashMap<&'static str, u32> = HashMap::new();
        for signature in wire::net_events::SIGNATURES {
            names.push(signature.name);
        }
        names.extend(TRVD_NAMES);
        for name in &file.observed_names {
            names.push(leak(name));
        }
        let rows = file
            .client_messages
            .iter()
            .map(|(name, row)| (name, &row.id))
            .chain(file.answer_messages.iter());
        for (name, id) in rows {
            let id = u32::from_str_radix(id.trim_start_matches("0x"), 16).ok();
            let named = id.filter(|&id| {
                wire::type_name(id) == Some(name.as_str())
                    || INNER_TYPES.contains(&(name.as_str(), id))
            });
            match named {
                Some(id) => {
                    let name = leak(name);
                    names.push(name);
                    message_names.insert(name, id);
                }
                None => skipped.push(format!("message {name}")),
            }
        }
        names.sort_unstable();
        names.dedup();
        let ids: HashMap<&'static str, CallId> = names
            .iter()
            .enumerate()
            .map(|(at, name)| (*name, CallId(u16::try_from(at).unwrap_or(u16::MAX))))
            .collect();
        let message_ids = message_names
            .iter()
            .filter_map(|(name, id)| Some((*id, *ids.get(name)?)))
            .collect();
        let known = |name: &str| ids.contains_key(name);
        // A request or answer: a name, or `<wrapper>/<inner>` of two names.
        let known_call = |name: &str| match name.split_once('/') {
            Some((wrapper, inner)) => known(wrapper) && known(inner),
            None => known(name),
        };
        let mut keep = |what: &str, name: &str, ok: bool| {
            if !ok {
                skipped.push(format!("{what} {name}"));
            }
            ok
        };
        let named_areas = file
            .named_areas
            .into_iter()
            .filter(|(name, _)| keep("named_areas", name, known(name)))
            .collect();
        let client_events = file
            .client_events
            .into_iter()
            .filter(|name| keep("client_events", name, known(name)))
            .collect();
        let client_messages = file
            .client_messages
            .into_iter()
            .filter(|(name, _)| known(name))
            .map(|(name, row)| (name, row.conn))
            .collect();
        let replies: Vec<ReplyRule> = file
            .replies
            .into_iter()
            .filter(|rule| {
                let ok = known_call(&rule.ask)
                    && rule
                        .answers
                        .iter()
                        .chain(&rule.refused)
                        .all(|name| known_call(name));
                keep("replies", &rule.ask, ok)
            })
            .collect();
        let pair = |name: &str| match name.split_once('/') {
            Some((wrapper, inner)) => Some((*ids.get(wrapper)?, Some(*ids.get(inner)?))),
            None => Some((*ids.get(name)?, None)),
        };
        let answer = |name: &String| match pair(name)? {
            (wrapper, Some(inner)) if names_of(&names, wrapper) == ITEM_RPC_ANSWER => {
                Some(Answer::ItemRpc(inner))
            }
            (id, None) => Some(Answer::Name(id)),
            _ => None,
        };
        let rules: Vec<Rule> = replies
            .iter()
            .map(|rule: &ReplyRule| Rule {
                answers: rule.answers.iter().filter_map(answer).collect(),
                refused: rule.refused.iter().filter_map(answer).collect(),
            })
            .collect();
        let asks = replies
            .iter()
            .enumerate()
            .filter_map(|(at, rule)| Some((pair(&rule.ask)?, u16::try_from(at).ok()?)))
            .collect();
        let silent = file
            .silent
            .into_iter()
            .filter(|name| keep("silent", name, known(name)))
            .collect();
        let officially_answered = file
            .officially_answered
            .into_iter()
            .filter(|name| keep("officially_answered", name, known(name)))
            .collect();
        let catalog = Self {
            schema_set: file.schema_set,
            thresholds: file.thresholds,
            names,
            ids,
            message_ids,
            areas: file.areas,
            named_areas,
            client_events,
            client_messages,
            replies,
            rules,
            asks,
            silent,
            officially_answered,
            refusals: file.refusals.into_iter().collect(),
            notes: file
                .notes
                .into_iter()
                .map(|row| (row.phrase, row.class))
                .collect(),
        };
        Ok((catalog, skipped))
    }

    /// The interned id of a known name.
    pub(crate) fn id(&self, name: &str) -> Option<CallId> {
        self.ids.get(name).copied()
    }

    /// The id of a message type the file names.
    pub(crate) fn message(&self, type_id: u32) -> Option<CallId> {
        self.message_ids.get(&type_id).copied()
    }

    /// The name of an id.
    pub(crate) fn name(&self, id: CallId) -> &'static str {
        names_of(&self.names, id)
    }

    /// The reply rule of request `name` (with an item RPC's `rpc`), by its index.
    pub(crate) fn ask(&self, name: CallId, rpc: Option<CallId>) -> Option<u16> {
        self.asks.get(&(name, rpc)).copied()
    }

    /// Reply rule `at`, as the file gives it and interned.
    pub(crate) fn rule(&self, at: u16) -> Option<(&ReplyRule, &Rule)> {
        let at = usize::from(at);
        Some((self.replies.get(at)?, self.rules.get(at)?))
    }

    /// The feature area of a call: by its field 4 (`areas:`), else by its name (`named_areas:`,
    /// for an RPC `<wrapper>/<rpc>` the RPC's name, then the wrapper's), else `c<n>` with the
    /// event's component in the schema set, else `other`.
    pub(crate) fn area(&self, name: &str, f4: Option<u32>) -> String {
        if let Some(area) = f4.and_then(|f4| self.areas.get(&f4)) {
            return area.clone();
        }
        let (wrapper, inner) = name.split_once('/').unwrap_or((name, name));
        for name in [inner, wrapper] {
            if let Some(area) = self.named_areas.get(name) {
                return area.clone();
            }
        }
        match wire::net_events::component(inner) {
            Some(component) => match self.areas.get(&component) {
                Some(area) => area.clone(),
                None => format!("c{component}"),
            },
            None => "other".to_owned(),
        }
    }

    /// Whether the client waits for an answer to `name`.
    pub(crate) fn expects(&self, name: &str) -> Expects {
        if self.reply(name).is_some() {
            Expects::Answer
        } else if self.silent.contains(name) {
            Expects::None
        } else {
            Expects::Unknown
        }
    }

    /// The reply rule of request `name`.
    pub(crate) fn reply(&self, name: &str) -> Option<&ReplyRule> {
        self.replies.iter().find(|rule| rule.ask == name)
    }

    /// Whether the official server answered `name` where trvd does not.
    pub(crate) fn officially_answered(&self, name: &str) -> bool {
        self.officially_answered.contains(name)
    }

    /// The issue class of refusal `key` (`module::Type::Variant`): its variant's row, else its
    /// type's, else `refused/unclassified`.
    pub(crate) fn refusal_class(&self, key: &str) -> &'static str {
        let row = self.refusals.get(key).or_else(|| {
            let (ty, _) = key.rsplit_once("::")?;
            self.refusals.get(ty)
        });
        row.map_or("refused/unclassified", |class| class.issue_class())
    }

    /// The class of a `note_event` reason: the first row whose phrase it holds.
    pub(crate) fn note_class(&self, reason: &str) -> Option<NoteClass> {
        self.notes
            .iter()
            .find(|(phrase, _)| reason.contains(phrase.as_str()))
            .map(|(_, class)| *class)
    }

    /// Every call the client can send: `(role, kind, name)`, its net events then its messages.
    pub(crate) fn client_calls(&self) -> impl Iterator<Item = (&str, &'static str, &str)> {
        let events = self
            .client_events
            .iter()
            .map(|name| ("world", "event", name.as_str()));
        let messages = self.client_messages.iter().map(|(name, conn)| {
            let inner = INNER_TYPES.iter().any(|(inner, _)| inner == name);
            (
                conn.as_str(),
                if inner { "inner" } else { "message" },
                name.as_str(),
            )
        });
        events.chain(messages)
    }
}

fn names_of(names: &[&'static str], id: CallId) -> &'static str {
    names
        .get(usize::from(id.0))
        .copied()
        .unwrap_or("<unlisted>")
}

/// A name of the file, kept for the life of the process (the catalogue is read once).
fn leak(name: &str) -> &'static str {
    Box::leak(name.to_owned().into_boxed_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_data_file_loads_and_names_only_known_calls() {
        let (catalog, skipped) = Catalog::load(TELEMETRY_YAML).unwrap();
        assert_eq!(skipped, Vec::<String>::new(), "rows naming unknown calls");
        assert_eq!(catalog.schema_set, "exe-103-457");
        assert_eq!(catalog.client_events.len(), 263);
        assert_eq!(catalog.client_messages.len(), 56);
        assert_eq!(catalog.expects("LogFps"), Expects::None);
        assert_eq!(catalog.expects("GetListingsInternal"), Expects::Answer);
        assert_eq!(catalog.expects("AcceptOffer"), Expects::None);
        for ask in ["Ping", "Loot", "ReceiveItemRPCFromClient/Upgrade"] {
            assert!(catalog.reply(ask).is_some(), "{ask}");
        }
        assert_eq!(catalog.reply("Loot").unwrap().answers, ["OnQueuedText"]);
        assert_eq!(catalog.reply("SetClass").unwrap().never_ms, 30_000);
        assert_eq!(catalog.area("LogFps", Some(84)), "diagnostics");
        assert_eq!(
            catalog.area("ReceiveItemRPCFromClient/Grant", None),
            "items"
        );
        assert_eq!(catalog.area("AcceptOffer", None), "trade");
        assert_eq!(
            catalog.refusal_class("store::PurchaseRefusal::ProductNotFound"),
            "refused/data_miss"
        );
        assert_eq!(
            catalog.refusal_class("store::PurchaseRefusal::InsufficientFunds"),
            "refused/cost"
        );
        assert_eq!(
            catalog.refusal_class("x::Unlisted::Y"),
            "refused/unclassified"
        );
        assert_eq!(
            catalog.note_class("a forge event in another layout; ignored"),
            Some(NoteClass::Layout)
        );
        assert_eq!(
            catalog.note_class("a store purchase refused"),
            Some(NoteClass::Refused)
        );
        let id = catalog.id("WORLD_READY").unwrap();
        assert_eq!(catalog.name(id), "WORLD_READY");
        assert_eq!(catalog.message(wire::WorldReady::TYPE_ID), Some(id));
        assert_eq!(catalog.thresholds.merge_every_s, 10);
        // A name trvd does not know is skipped, never kept.
        let odd = TELEMETRY_YAML.replace("silent: [", "silent: [NoSuchCall, ");
        let (catalog, skipped) = Catalog::load(&odd).unwrap();
        assert_eq!(skipped, ["silent NoSuchCall"]);
        assert_eq!(catalog.expects("NoSuchCall"), Expects::Unknown);
    }

    /// The slowest delay in ms a row's `src` names ("OBSERVED 96-134 ms" gives 134).
    fn slowest_ms(src: &str) -> Option<u64> {
        let words: Vec<&str> = src.split([' ', ',', ';', '(', ')']).collect();
        let at = words.iter().rposition(|word| *word == "ms")?;
        let range = words[..at].iter().rev().find(|word| !word.is_empty())?;
        range.rsplit('-').next()?.parse().ok()
    }

    /// The rows the aw and na captures timed are OBSERVED, and every OBSERVED row calls an answer
    /// late only past twice the slowest official one, so an answer as quick as the official
    /// server's never counts late. The key exchange starts every connection.
    #[test]
    fn observed_rows_count_late_only_past_twice_the_official_delay() {
        let (catalog, _) = Catalog::load(TELEMETRY_YAML).unwrap();
        let timed = [
            ("ClientClaimed", 134),
            ("ClaimExpiredListingInternal", 124),
            ("GetLeaderboardRadiusInternal", 319),
            ("SetClass", 196),
            ("SetSubclass", 99),
            ("ReceiveItemRPCFromClient/Grant", 162),
        ];
        for (ask, slowest) in timed {
            let rule = catalog.reply(ask).unwrap();
            assert!(rule.src.starts_with("OBSERVED"), "{ask}");
            assert_eq!(slowest_ms(&rule.src), Some(slowest), "{ask}");
        }
        let mut checked = 0;
        for rule in &catalog.replies {
            if let Some(slowest) = slowest_ms(&rule.src)
                && rule.src.starts_with("OBSERVED")
            {
                assert!(rule.late_ms >= 2 * slowest, "{}: {}", rule.ask, rule.src);
                checked += 1;
            }
        }
        assert!(checked >= 12, "{checked}");
        for name in ["KEY_EXCHANGE", "KEY_EXCHANGE_DATA"] {
            let conn = catalog.client_messages.iter().find(|(n, _)| n == name);
            assert_eq!(conn.map(|(_, conn)| conn.as_str()), Some("every"), "{name}");
        }
    }

    /// The module `book::refusal_key` names a type of `path` by: the module the
    /// file is, its folder's for a `mod.rs`.
    fn module_of(path: &std::path::Path) -> String {
        let stem = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("");
        let folder = || {
            let folder = path.parent().and_then(|folder| folder.file_name());
            folder
                .and_then(|folder| folder.to_str())
                .unwrap_or("")
                .to_owned()
        };
        if stem == "mod" {
            folder()
        } else {
            stem.to_owned()
        }
    }

    fn sources(folder: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                sources(&path, found);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                found.push(path);
            }
        }
    }

    /// Every refusal enum of trvd and libretrv-world has a `refusals:` row, so that its refusals
    /// are classed: a new one fails here by name.
    #[test]
    fn every_refusal_enum_has_a_class() {
        let (catalog, _) = Catalog::load(TELEMETRY_YAML).unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut files = Vec::new();
        for folder in ["libretrvd/src", "libretrv-world/src"] {
            sources(&root.join(folder), &mut files);
        }
        let (mut found, mut missing) = (Vec::new(), Vec::new());
        for path in &files {
            let text = std::fs::read_to_string(path).unwrap();
            // Top-level enums only: a test module's are indented.
            for line in text.lines() {
                let prefixes = ["pub enum ", "pub(crate) enum ", "pub(super) enum ", "enum "];
                let Some(rest) = prefixes.iter().find_map(|p| line.strip_prefix(p)) else {
                    continue;
                };
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if name.ends_with("Refusal") || ["RejectReason", "GiveError"].contains(&&*name) {
                    let key = format!("{}::{name}", module_of(path));
                    if !catalog.refusals.contains_key(&key) {
                        missing.push(key.clone());
                    }
                    found.push(key);
                }
            }
        }
        // A floor, so that a scan that finds no enum fails.
        assert!(found.len() >= 32, "{found:?}");
        assert_eq!(
            missing,
            Vec::<String>::new(),
            "refusal enums with no `refusals:` row in data/telemetry.yaml"
        );
    }
}
