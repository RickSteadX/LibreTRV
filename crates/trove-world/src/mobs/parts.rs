//! A mob's parts that come off as its health falls (0x1B2, Shadow Titans step PG2). Once a tick
//! its whole health over its most, as the exe's f32s (FACT `FUN_140704660`), is set against each
//! entry in list order: one still on whose share is above it comes off, and at the share nothing
//! changes (FACT `FUN_140704790`). troved runs this at the tick's start, just after the triggers'
//! fires (INFERRED: the trigger first, then the parts), and tells what came off after the births
//! of the waves those fires bear: at the mob's next update after the hit, the wave's births, then
//! each `DetachPart`, then the part's update, in one frame (OBSERVED 103-463 capture 2026-11-14:
//! the Pinata God's 12 of 12 waves with a part, 12 of 18 in the hit's frame and 6 in the next; the
//! shadow knight's parts, 3 of 11 in the hit's frame and 8 in the next, fit too).
//! It is a state, not an edge: a mob born below a share sheds those parts at its first tick, a dead
//! one every part still on after its death (FACT rule; OBSERVED). A part takes its compound body's
//! shape on that bone with it (FACT `FUN_1408c7330`), and every player present is told
//! ([`WorldEvent::MobPartsLost`]); a player who comes later is told all it lost, as it is. No part
//! comes back, where the exe puts one back once the health rises past its share (FACT
//! `FUN_140704170`), so only a boss, which never walks home to heal, has parts (ours: the roster's
//! shadow knight keeps its pieces until a part comes back).

use std::sync::Arc;

use trove_content::tables::Prefab;

use crate::events::{EntityId, Outgoing, WorldEvent};
use crate::instance::Sim;

/// A mob's parts: its prefab's entries, and which are off.
#[derive(Debug, Clone)]
pub(crate) struct Parts {
    prefab: Arc<Prefab>,
    off: Vec<bool>,
}

impl Parts {
    /// Those of a boss of `prefab`, all on; `None` for a prefab with none.
    pub(crate) fn of(prefab: &Arc<Prefab>) -> Option<Self> {
        (!prefab.parts.is_empty()).then(|| Self {
            off: vec![false; prefab.parts.len()],
            prefab: Arc::clone(prefab),
        })
    }

    /// The entries still on whose share is above `fraction`, in list order, now off.
    fn shed(&mut self, fraction: f32) -> Vec<usize> {
        let entries = self.prefab.parts.iter().zip(&mut self.off).enumerate();
        let due = entries.filter(|(_, (entry, off))| !**off && entry.share > fraction);
        due.map(|(index, (_, off))| {
            *off = true;
            index
        })
        .collect()
    }

    /// The event of the parts `lost` of `mob`, told as they come off `now` or later.
    fn told(&self, mob: EntityId, lost: &[usize], now: bool) -> WorldEvent {
        let entries = &self.prefab.parts;
        let erased = self.off.iter().zip(entries.iter());
        let erased = erased.filter(|(off, entry)| **off && entry.piece.is_some());
        WorldEvent::MobPartsLost {
            mob,
            parts: lost.iter().map(|&i| (i, entries[i].clone())).collect(),
            entries: entries.len(),
            pieces: self.prefab.pieces.saturating_sub(erased.count()),
            now,
        }
    }

    /// What a player who comes later is told of `mob`'s parts: all it lost; `None` while every
    /// part is on.
    pub(crate) fn shown(&self, mob: EntityId) -> Option<WorldEvent> {
        let lost: Vec<usize> = (0..self.off.len()).filter(|&i| self.off[i]).collect();
        (!lost.is_empty()).then(|| self.told(mob, &lost, false))
    }
}

impl Sim {
    /// The parts' pass of a tick (module docs): the parts each mob sheds, in spawn order, each
    /// shape on a lost part's bone out of its body, every player present told.
    pub(crate) fn shed_parts(&mut self) -> Vec<Outgoing> {
        let mut told = Vec::new();
        for (&mob, mind) in &mut self.ents.brain {
            let (Some(parts), Some(vitals)) = (&mut mind.parts, self.ents.vitals.get(&mob)) else {
                continue;
            };
            #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
            let fraction = (vitals.now() as i64) as f32 / vitals.max as f32;
            let lost = parts.shed(fraction);
            if lost.is_empty() {
                continue;
            }
            if let Some(body) = self.ents.body.get_mut(&mob) {
                for &i in &lost {
                    if let Some(without) = body.without(&parts.prefab.parts[i].attach) {
                        *body = without;
                    }
                }
            }
            told.push(parts.told(mob, &lost, true));
        }
        told.iter().flat_map(|event| self.to_all(event)).collect()
    }
}
