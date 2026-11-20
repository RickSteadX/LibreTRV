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
//! `FUN_140704170`), so of mobs only a boss, which never walks home to heal, has parts (ours: the
//! roster's shadow knight keeps its pieces until a part comes back). A player's minion has its
//! prefab's too (FACT `FUN_140704790` runs on any holder with health; piratelord step PC4), told to
//! those told of its birth, as all else of a minion is; one healed past a share keeps that part off
//! (ours; the exe puts it back). Its owner's skin dresses its rig, so troved finds each lost part's
//! piece there ([`Dressed`]).

use trove_content::tables::{PartEntry, Prefab};

use crate::events::{Dressed, EntityId, Outgoing, WorldEvent};
use crate::instance::Sim;

/// A mob's or a minion's parts: its prefab's entries and rig pieces, which are off, and a minion's
/// owner and skeleton.
#[derive(Debug, Clone)]
pub(crate) struct Parts {
    entries: Vec<PartEntry>,
    pieces: usize,
    off: Vec<bool>,
    dressed: Option<(EntityId, String)>,
}

impl Parts {
    /// Those of a boss or a minion of `prefab`, all on; `None` for a prefab with none.
    pub(crate) fn of(prefab: &Prefab) -> Option<Self> {
        (!prefab.parts.is_empty()).then(|| Self {
            off: vec![false; prefab.parts.len()],
            entries: prefab.parts.clone(),
            pieces: prefab.pieces,
            dressed: None,
        })
    }

    /// Those of a minion of `prefab`, whose rig `owner`'s skin may dress.
    pub(crate) fn of_minion(prefab: &Prefab, owner: EntityId) -> Option<Self> {
        let skeleton = prefab.rig.as_ref().map(|(skeleton, _)| skeleton.clone());
        let dressed = skeleton.map(|skeleton| (owner, skeleton));
        Self::of(prefab).map(|parts| Self { dressed, ..parts })
    }

    /// The entries still on whose share is above `fraction`, in list order, now off.
    fn shed(&mut self, fraction: f32) -> Vec<usize> {
        let entries = self.entries.iter().zip(&mut self.off).enumerate();
        let due = entries.filter(|(_, (entry, off))| !**off && entry.share > fraction);
        due.map(|(index, (_, off))| {
            *off = true;
            index
        })
        .collect()
    }

    /// The event of the parts `lost` of `mob`, told as they come off `now` or later.
    fn told(&self, mob: EntityId, lost: &[usize], now: bool) -> WorldEvent {
        let entries = &self.entries;
        let erased = self.off.iter().zip(entries.iter());
        let erased = erased.filter(|(off, entry)| **off && entry.piece.is_some());
        let off = self.off.iter().zip(entries.iter()).filter(|(off, _)| **off);
        let dressed = self.dressed.as_ref().map(|(owner, skeleton)| Dressed {
            owner: *owner,
            skeleton: skeleton.clone(),
            off: off.map(|(_, entry)| entry.attach.clone()).collect(),
        });
        WorldEvent::MobPartsLost {
            mob,
            parts: lost.iter().map(|&i| (i, entries[i].clone())).collect(),
            entries: entries.len(),
            pieces: self.pieces.saturating_sub(erased.count()),
            now,
            dressed,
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
    /// The parts' pass of a tick (module docs): the parts each mob and minion sheds, in id order,
    /// each shape on a lost part's bone out of its body, its viewers told.
    pub(crate) fn shed_parts(&mut self) -> Vec<Outgoing> {
        let mut told = Vec::new();
        for (&holder, parts) in &mut self.ents.parts {
            let Some(vitals) = self.ents.vitals.get(&holder) else {
                continue;
            };
            #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
            let fraction = (vitals.now() as i64) as f32 / vitals.max as f32;
            let lost = parts.shed(fraction);
            if lost.is_empty() {
                continue;
            }
            if let Some(body) = self.ents.body.get_mut(&holder) {
                for &i in &lost {
                    if let Some(without) = body.without(&parts.entries[i].attach) {
                        *body = without;
                    }
                }
            }
            told.push((holder, parts.told(holder, &lost, true)));
        }
        (told.iter())
            .flat_map(|(holder, event)| self.to_viewers(*holder, event))
            .collect()
    }
}
