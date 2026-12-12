//! The timed loot of the Geode hub (G9b): an egg's hatch timer 0x364, a reliquary's reveal timer
//! (0x386 section 0, the same fields), the Accelerite's 0x37A and the slot unlockers' lists.
//!
//! FACT, the 475 install: `item/egg/*` carry 0x364 `{0 hours, 1 loot table, 2 entry, 3 {0 the
//! influenced entry, 1 the influencer's prefab, 2 its count}}` (bronze 10 h, silver and gold 2 h,
//! the tutorial's and the heckbugs' 0.00325 h), `item/reliquary/*` the same in 0x386 section 0
//! (2 to 6 h); `item/hastener/geode` 0x37A `{0: 2, 1: ["2hr_reducable"]}`; the header-less
//! `incubator_unlockers_egg` and `incubator_unlockers_reliquary` list `item/unlocker/
//! geode_slot_unlocker` and its `_notrade` in section 0 field 0 (companions-eggs §7).

use serde::Serialize;

use super::catalog::{float, int, strings, text};
use crate::binfab::{self, Object, Value};

/// An egg's hatch timer (wire 0x364, index 434; FACT exe.md §9).
pub const EGG_TIMER_COMPONENT: u64 = 0x364;
/// An Accelerite's time reduction (wire 0x37A; FACT).
pub const HASTENER_COMPONENT: u64 = 0x37A;

/// Which station a timer's item goes to: an egg's 0x364 the Egg Incubator, a reliquary's 0x386
/// the Reliquary Revealer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum TimerKind {
    /// An egg (0x364).
    Egg,
    /// A reliquary (0x386 section 0).
    Reliquary,
}

/// An item's loot timer ([`TimerKind`]).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LootTimer {
    /// The component it came from.
    pub kind: TimerKind,
    /// Field 0: the real hours it takes.
    pub hours: f32,
    /// Field 1: the server's loot table (`geode/LootTable_GeodeEgg`, `geode/LootTable_Reliquary`).
    pub table: String,
    /// Field 2: the table's entry it rolls.
    pub entry: String,
    /// Field 3: the influenced entry and its price; `None` when its entry is empty.
    pub influence: Option<Influence>,
}

/// A loot timer's field 3: what a Lodestar's influence makes it roll, and what it takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Influence {
    /// Field 0: the entry rolled once influenced.
    pub entry: String,
    /// Field 1: the influencer's prefab path.
    pub prefab: String,
    /// Field 2: how many of it.
    pub count: u32,
}

/// An Accelerite's 0x37A: the hours its use takes off a timer whose item carries one of `tags`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Hastener {
    /// Field 0: the hours.
    pub hours: f32,
    /// Field 1: the 0xD4 tags it shortens.
    pub tags: Vec<String>,
}

impl LootTimer {
    fn read(timer: &Object<'_>, kind: TimerKind) -> Self {
        let influence = timer.get(3).and_then(Value::as_object);
        let influence = influence.map(|o| Influence {
            entry: text(o, 0),
            prefab: text(o, 1),
            count: int(o, 2).and_then(|n| u32::try_from(n).ok()).unwrap_or(0),
        });
        Self {
            kind,
            hours: float(timer, 0).unwrap_or_default(),
            table: text(timer, 1),
            entry: text(timer, 2),
            influence: influence.filter(|influence| !influence.entry.is_empty()),
        }
    }
}

/// The loot timer of a parsed item entity: its 0x364, else its 0x386's section 0.
pub(super) fn timer(entity: &binfab::Entity<&[u8]>) -> Option<LootTimer> {
    let first = |kind| {
        let doc = binfab::parse_sections(entity.component(kind)?);
        doc.sections.first().cloned()
    };
    let egg = first(EGG_TIMER_COMPONENT).map(|o| LootTimer::read(&o, TimerKind::Egg));
    egg.or_else(|| {
        let reliquary = first(super::RELIQUARY_COMPONENT)?;
        Some(LootTimer::read(&reliquary, TimerKind::Reliquary))
    })
}

/// The hastener of a parsed item entity (its 0x37A).
pub(super) fn hastener(entity: &binfab::Entity<&[u8]>) -> Option<Hastener> {
    let doc = binfab::parse_sections(entity.component(HASTENER_COMPONENT)?);
    let own = doc.sections.first()?;
    Some(Hastener {
        hours: (int(own, 0).and_then(|hours| i16::try_from(hours).ok()))
            .map_or_else(|| float(own, 0).unwrap_or(0.0), f32::from),
        tags: strings(own, 1),
    })
}

/// The item paths a header-less unlocker list prefab names (section 0 field 0); empty when it
/// does not parse.
#[must_use]
pub fn unlockers(prefab: &[u8]) -> Vec<String> {
    let doc = binfab::parse_sections(prefab);
    doc.sections
        .first()
        .map(|o| strings(o, 0))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Install;
    use crate::tables::item_def;

    /// The install's bronze egg, Glowing Reliquary, Accelerite and egg unlocker list (FACT 475).
    #[test]
    fn the_installs_timers_hastener_and_unlockers_read() {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            return;
        };
        let install = Install::open(root).unwrap();
        let def = |path: &str| {
            let bytes = install.read(&format!("prefabs/{path}.binfab")).unwrap();
            item_def(path, &bytes).unwrap()
        };
        let egg = def("item/egg/bronze").timer.unwrap();
        assert_eq!(egg.kind, TimerKind::Egg);
        assert!((egg.hours - 10.0).abs() < 1e-6);
        assert_eq!(egg.entry, "common_companion_egg");
        let influence = egg.influence.unwrap();
        assert_eq!(
            (
                influence.entry.as_str(),
                influence.prefab.as_str(),
                influence.count
            ),
            (
                "common_companion_egg_influenced",
                "item/influencer/geode",
                1
            )
        );
        let glowing = def("item/reliquary/merchant_common").timer.unwrap();
        assert_eq!(glowing.kind, TimerKind::Reliquary);
        assert!((glowing.hours - 6.0).abs() < 1e-6);
        assert_eq!(glowing.entry, "reliquary_merchant_common");
        assert!(
            def("item/reliquary/tutorial")
                .timer
                .unwrap()
                .influence
                .is_none()
        );
        let accelerite = def("item/hastener/geode").hastener.unwrap();
        assert!((accelerite.hours - 2.0).abs() < 1e-6);
        assert_eq!(accelerite.tags, ["2hr_reducable"]);
        let list = install
            .read("prefabs/incubator_unlockers_egg.binfab")
            .unwrap();
        assert_eq!(
            unlockers(&list),
            [
                "item/unlocker/geode_slot_unlocker_notrade",
                "item/unlocker/geode_slot_unlocker"
            ]
        );
    }
}
