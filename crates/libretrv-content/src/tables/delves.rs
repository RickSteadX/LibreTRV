//! The Delves' device components as their prefabs set them (plan D0b): each prefab's values over
//! the 457 schema's defaults, read when the prefab is ([`super::Prefab::delve`]).
//!
//! | component | read | users |
//! |---|---|---|
//! | 0x3DA, a gateway item's | f0 min depth, f1 forced entries, f2 mode, f3 cap | D7, D8 |
//! | 0x3B4 s1, the matchmaker's | every field | D7, D8 |
//! | 0x3BE s1, the ready station's | every field | D4 |
//! | 0x3BC s1, the checkpoint's | f0, f1 | D3a |
//! | 0x3C0 s1, the monolith's sign | f0, f1-f3 | D3a |
//! | 0x166 s1, a quest link's | f0, f1 | D3b |
//!
//! Field types and defaults are the schema's (FACT, protocol/components/p1-103-457.yaml); what a
//! field means is the delve notes' (exe.md, gap-1-2 §5), marked where it is not FACT.

use super::catalog::{float, objects, text};
use super::effects::{boolean, whole};
use crate::binfab::{self, Document, Object};

/// The gateway item's component (FACT, index 493).
pub const GATEWAY_COMPONENT: u64 = 0x3DA;
/// The matchmaker's component (FACT, index 474).
pub const MATCHMAKER_COMPONENT: u64 = 0x3B4;
/// The ready station's component (FACT, index 479).
pub const READY_STATION_COMPONENT: u64 = 0x3BE;
/// The checkpoint's component (FACT, index 478).
pub const CHECKPOINT_COMPONENT: u64 = 0x3BC;
/// The monolith sign's component (FACT, index 480).
pub const MONOLITH_COMPONENT: u64 = 0x3C0;
/// The quest link's component (FACT, index 179).
pub const QUEST_LINK_COMPONENT: u64 = 0x166;

/// A prefab's delve components, each where it has it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DelveDefaults {
    /// 0x3DA.
    pub gateway: Option<Gateway>,
    /// 0x3B4 s1.
    pub matchmaker: Option<Matchmaker>,
    /// 0x3BE s1.
    pub station: Option<ReadyStation>,
    /// 0x3BC s1.
    pub checkpoint: Option<Checkpoint>,
    /// 0x3C0 s1.
    pub monolith: Option<MonolithSign>,
    /// 0x166 s1.
    pub quest_link: Option<QuestLink>,
}

impl DelveDefaults {
    /// What `entity`'s components hold of the delve ones; `None` when it has none of them.
    pub(super) fn read(entity: &binfab::Entity<&[u8]>) -> Option<Self> {
        let doc = |wire: u64| entity.component(wire).map(binfab::parse_sections);
        let defaults = Self {
            gateway: doc(GATEWAY_COMPONENT).map(|doc| Gateway::read(&section(&doc, 0))),
            matchmaker: doc(MATCHMAKER_COMPONENT).map(|doc| Matchmaker::read(&section(&doc, 1))),
            station: doc(READY_STATION_COMPONENT).map(|doc| ReadyStation::read(&section(&doc, 1))),
            checkpoint: doc(CHECKPOINT_COMPONENT).map(|doc| Checkpoint::read(&section(&doc, 1))),
            monolith: doc(MONOLITH_COMPONENT).map(|doc| MonolithSign::read(&section(&doc, 1))),
            quest_link: doc(QUEST_LINK_COMPONENT).map(|doc| QuestLink::read(&section(&doc, 1))),
        };
        (defaults != Self::default()).then_some(defaults)
    }
}

/// Section `index` of a component's document, empty when it has none.
fn section<'a>(doc: &Document<'a>, index: usize) -> Object<'a> {
    doc.sections.get(index).cloned().unwrap_or_default()
}

/// A forced entry of a gateway (class_1409338d0): a prefab and two enums.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForcedEntry {
    /// f0: the entry's key (`delve_matchmaker_t2`, OBSERVED).
    pub key: String,
    /// f1 (13 on the t2 matchmaker, OBSERVED; meaning UNKNOWN).
    pub f1: i64,
    /// f2 (2 on the t2 matchmaker, OBSERVED; meaning UNKNOWN).
    pub f2: i64,
}

/// 0x3DA: a delve gateway item's rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gateway {
    /// f0: the least depth it opens (default -1).
    pub min_depth: i64,
    /// f1: its forced entries.
    pub forced: Vec<ForcedEntry>,
    /// f2: its creation mode (0 Public, 1 Private, 2 Challenge, 3 Dev; exe.md f12).
    pub mode: i64,
    /// f3: the depth cap (default 77).
    pub cap: i64,
}

impl Gateway {
    fn read(object: &Object<'_>) -> Self {
        Self {
            min_depth: whole(object, 0).unwrap_or(-1),
            forced: objects(object, 1)
                .map(|entry| ForcedEntry {
                    key: text(entry, 0),
                    f1: whole(entry, 1).unwrap_or(0),
                    f2: whole(entry, 2).unwrap_or(0),
                })
                .collect(),
            mode: whole(object, 2).unwrap_or(0),
            cap: whole(object, 3).unwrap_or(77),
        }
    }
}

/// 0x3B4 s1: the matchmaker's state as its prefab sets it (the fields' meanings are D7's and
/// D8's; the plan names s1.13, s1.15, s1.16 and the cap s1.18).
#[derive(Debug, Clone, PartialEq)]
pub struct Matchmaker {
    /// f0 (enum, default -1).
    pub f0: i64,
    /// f2 (default -1.0).
    pub f2: f32,
    /// f6 (default -1).
    pub f6: i64,
    /// f7 (default -1).
    pub f7: i64,
    /// f12 (enum, default 0).
    pub f12: i64,
    /// f13 (default false).
    pub f13: bool,
    /// f14 (default false).
    pub f14: bool,
    /// f15 (default 5500.0).
    pub f15: f32,
    /// f16 (default 50.0).
    pub f16: f32,
    /// f17 (enum, default -1).
    pub f17: i64,
    /// f18: the depth cap (default 77).
    pub cap: i64,
}

impl Matchmaker {
    fn read(object: &Object<'_>) -> Self {
        Self {
            f0: whole(object, 0).unwrap_or(-1),
            f2: float(object, 2).unwrap_or(-1.0),
            f6: whole(object, 6).unwrap_or(-1),
            f7: whole(object, 7).unwrap_or(-1),
            f12: whole(object, 12).unwrap_or(0),
            f13: boolean(object, 13, false),
            f14: boolean(object, 14, false),
            f15: float(object, 15).unwrap_or(5500.0),
            f16: float(object, 16).unwrap_or(50.0),
            f17: whole(object, 17).unwrap_or(-1),
            cap: whole(object, 18).unwrap_or(77),
        }
    }
}

/// 0x3BE s1: the ready station's settings as its prefab sets them (meanings D4's).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadyStation {
    /// f2 (default 3).
    pub f2: i64,
    /// f3 (default 180).
    pub f3: i64,
    /// f4 (default true).
    pub f4: bool,
    /// f6.
    pub f6: String,
    /// f7: the next depth the station offers (default -1; OBSERVED the next depth in its spawn).
    pub f7: i64,
    /// f8 (default false).
    pub f8: bool,
    /// f9 (enum, default 0).
    pub f9: i64,
    /// f10 (default true).
    pub f10: bool,
    /// f11.
    pub f11: String,
    /// f12.
    pub f12: String,
    /// f13.
    pub f13: String,
}

impl ReadyStation {
    fn read(object: &Object<'_>) -> Self {
        Self {
            f2: whole(object, 2).unwrap_or(3),
            f3: whole(object, 3).unwrap_or(180),
            f4: boolean(object, 4, true),
            f6: text(object, 6),
            f7: whole(object, 7).unwrap_or(-1),
            f8: boolean(object, 8, false),
            f9: whole(object, 9).unwrap_or(0),
            f10: boolean(object, 10, true),
            f11: text(object, 11),
            f12: text(object, 12),
            f13: text(object, 13),
        }
    }
}

/// 0x3BC s1: the checkpoint's two flags (meanings D3a's).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Checkpoint {
    /// f0 (default false).
    pub f0: bool,
    /// f1 (default false).
    pub f1: bool,
}

impl Checkpoint {
    fn read(object: &Object<'_>) -> Self {
        Self {
            f0: boolean(object, 0, false),
            f1: boolean(object, 1, false),
        }
    }
}

/// 0x3C0 s1: a monolith's sign (exe.md "Modifiers display").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonolithSign {
    /// f0: after its summon (default false).
    pub summoned: bool,
    /// f1: the summon's name key.
    pub summon: String,
    /// f2: a modifier's name key.
    pub mod_a: String,
    /// f3: another modifier's name key.
    pub mod_b: String,
}

impl MonolithSign {
    fn read(object: &Object<'_>) -> Self {
        Self {
            summoned: boolean(object, 0, false),
            summon: text(object, 1),
            mod_a: text(object, 2),
            mod_b: text(object, 3),
        }
    }
}

/// 0x166 s1: a quest link: its quest controller and the prefabs it lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestLink {
    /// f0: the controller's entity id (default 0).
    pub controller: i64,
    /// f1: `PrefabWithQuantity` elements, each its f0 prefab and f1 count.
    pub prefabs: Vec<(String, i64)>,
}

impl QuestLink {
    fn read(object: &Object<'_>) -> Self {
        Self {
            controller: whole(object, 0).unwrap_or(0),
            prefabs: objects(object, 1)
                .map(|entry| (text(entry, 0), whole(entry, 1).unwrap_or(0)))
                .collect(),
        }
    }
}
