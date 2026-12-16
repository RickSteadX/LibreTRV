//! Who sees a gated NPC or object: its per-player flag 0x316, the entry of each player whose
//! interaction requirement it fails false (`libretrv_content::tables::VisibilityGates`,
//! [`protocol::visibility_update`]).
//!
//! - **What the official server did** (OBSERVED cl, na, aw): every player was sent every gated
//!   NPC, an entry false for each who failed its gate and none for each who passed, and an entry
//!   flipped in place when its player's answer changed. The client hides the entity and refuses
//!   its interaction where its own player's flag is false (FACT).
//! - **trvd**: each client is told its own player's entry alone (ours; the captures held one per
//!   player of the world, which no client reads but its own), as a placed object is shown to it,
//!   in the spawn's frame, and for the hub entry's spawns once it is in play (the capture's own
//!   entries are left out of them, `HubEntry::without_stale_flags`): false where it fails the
//!   gate, and true where it passes (ours: so that a thread's NPC, Gemsly after the Delve step,
//!   shows by trvd's word and not only the client's). Every [`GATE_LOOK`] each player's gates are
//!   tested again and a changed answer goes out in place (ours: the official timing is UNKNOWN).
//!   The tests are libretrv-world's ([`libretrv_world::Registry::decides`]): a player's tags hold
//!   its upgrades', its effects' and those of the effects its equipment lists (a Catastrophe
//!   banner's `catastrophe_vision_banner` carries `visibility_catastrophe`, which Fiona Catastra
//!   asks), `IsOwner` holds for a placed object's owner (FACT 475 `0x1408722a0`: the tested
//!   entity's owner, read through `0x14090dc10`, is the player), and a `personalobjective` with a
//!   mode or field 3 is the client's test of the player's objectives
//!   (`golden_thread::objective_node`). A gate whose answer rests on a test trvd does not run
//!   writes nothing, leaving it to the client: `TinyQuestAvailable` (the Tiny Quest boards; trvd
//!   serves no Tiny Quests).

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use libretrv_codec::RawMessage;
use libretrv_content::tables::{RecipeItem, Requirement};
use libretrv_store::WorldKind;
use libretrv_world::{ObjectView, SessionId};

use super::{Delivery, WorldHost};
use crate::protocol;
use crate::world::content::{HubEntry, spawn_prefab};

/// How often each player's gates are tested again (ours).
const GATE_LOOK: Duration = Duration::from_secs(1);

/// A gated entity a player's client holds, and what its own entry says there.
#[derive(Clone, Debug)]
pub(super) struct Gated {
    /// Its prefab.
    path: String,
    /// Whether the player owns it, for `IsOwner`; `None` for one with no owner.
    owns: Option<bool>,
    /// Whether the client shows it: its entry's flag, else the default, true.
    shown: bool,
    /// Whether the client holds an entry for its player.
    told: bool,
}

/// The hub entry's gated spawns, by entity id and prefab, worked out once an entry.
#[derive(Debug, Default)]
pub(super) struct EntryGates {
    /// Per entry, by its address while the host holds it.
    of: BTreeMap<usize, Arc<Vec<(u64, String)>>>,
    /// When the gates are next tested again.
    next_look: Option<Instant>,
}

/// `gate` with each `IsOwner` node the answer `owns` gives it, an empty `setall` (holds) or
/// `setany` (fails); as it is when there is no owner.
fn owned(gate: &[Requirement], owns: Option<bool>) -> Cow<'_, [Requirement]> {
    fn asks(node: &Requirement) -> bool {
        node.kind == "isowner" || node.children.iter().any(asks)
    }
    fn answer(node: &Requirement, owns: bool) -> Requirement {
        if node.kind == "isowner" {
            let kind = if owns { "setall" } else { "setany" };
            return Requirement {
                kind: kind.to_owned(),
                ..Requirement::default()
            };
        }
        let children = node.children.iter().map(|child| answer(child, owns));
        Requirement {
            children: children.collect(),
            ..node.clone()
        }
    }
    match owns {
        Some(owns) if gate.iter().any(asks) => {
            Cow::Owned(gate.iter().map(|node| answer(node, owns)).collect())
        }
        _ => Cow::Borrowed(gate),
    }
}

impl WorldHost {
    /// What `session`'s player sees of each gated prefab of `asked`, by its path and whether the
    /// player owns it: `None` where trvd cannot tell (module docs) or the prefab is not gated.
    pub(super) fn decide_gates(
        &self,
        session: SessionId,
        asked: &[(&str, Option<bool>)],
    ) -> Vec<Option<bool>> {
        let Some(member) = self.members.get(&session) else {
            return vec![None; asked.len()];
        };
        let content = Arc::clone(self.registry.content());
        let gates: Vec<Option<Cow<'_, [Requirement]>>> = (asked.iter())
            .map(|(path, owns)| Some(owned(content.visibility.gate(path)?, *owns)))
            .collect();
        let held: Vec<&[Requirement]> = (gates.iter())
            .map(|gate| gate.as_deref().unwrap_or_default())
            .collect();
        // What the player holds of the collectables is the store's: unsure here.
        let lacks = |_: &RecipeItem| None;
        let wall = self.registry.wall_ms(Instant::now());
        let (completed, tagged, host) = super::golden_thread::player_tests(member, &content, wall);
        let tests: libretrv_world::crafting::RequirementTests<'_> = (&lacks, &completed, &tagged);
        let level = member.mastery.level;
        let decided = (self.registry).decides(session, &held, tests, (level, &host));
        // A stand-in is shown to a player holding its step, whatever its own gate says
        // (data/golden_thread.yaml `stand_ins`).
        let thread = libretrv_world::golden_thread::ThreadData::builtin();
        let holds = |step: &str| super::golden_thread::holds(member, step);
        (decided.into_iter().zip(&gates).zip(asked))
            .map(
                |((sees, gate), (path, _))| match thread.stand_in(path, holds) {
                    Some(_) => Some(true),
                    None => sees.filter(|_| gate.is_some()),
                },
            )
            .collect()
    }

    /// `to`'s client was sent `object`'s spawn: its own entry, whether its player passes the
    /// object's gate, to go in the spawn's frame; `None` when trvd cannot tell or the object is
    /// not gated. The client's entry is noted for [`WorldHost::follow_gates`].
    pub(super) fn gate_placed(&mut self, to: SessionId, object: &ObjectView) -> Option<RawMessage> {
        let entity = object.entity?.0;
        self.registry.content().visibility.gate(&object.path)?;
        if self.is_puppet(to) {
            return None;
        }
        let member = self.members.get(&to)?;
        let (account, viewer) = (member.account, member.entity.0);
        let owns = object.owner.map(|owner| owner == account);
        let sees = self
            .decide_gates(to, &[(&object.path, owns)])
            .pop()
            .flatten();
        let gated = Gated {
            path: object.path.clone(),
            owns,
            shown: sees.unwrap_or(true),
            told: sees.is_some(),
        };
        self.members.get_mut(&to)?.gated.insert(entity, gated);
        sees.map(|sees| protocol::visibility_update(entity, viewer, sees, true))
    }

    /// `to`'s client let go of the object shown as `entity`.
    pub(super) fn gate_gone(&mut self, to: SessionId, entity: u64) {
        if let Some(member) = self.members.get_mut(&to) {
            member.gated.remove(&entity);
        }
    }

    /// `session`'s player is in play in a hub: its own entries of the hub entry's gated spawns,
    /// whether it passes each gate trvd decides, in one frame.
    pub(super) fn gate_entry(&mut self, session: SessionId) {
        let instance = self.registry.world_of(session);
        let kind = instance
            .and_then(|world| self.registry.instance(world))
            .map(|i| i.kind());
        let entry = match (kind, &self.geode) {
            (Some(WorldKind::GeodeHub), Some(geode)) => Arc::clone(&geode.entry),
            (Some(WorldKind::Hub), _) => Arc::clone(&self.entry),
            _ => return,
        };
        if self.is_puppet(session) {
            return;
        }
        let spawns = self.entry_gates(&entry);
        let asked: Vec<(&str, Option<bool>)> = spawns
            .iter()
            .map(|(_, path)| (path.as_str(), None))
            .collect();
        let decided = self.decide_gates(session, &asked);
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        let viewer = member.entity.0;
        let mut frame = Vec::new();
        for ((entity, path), sees) in spawns.iter().zip(decided) {
            let gated = Gated {
                path: path.clone(),
                owns: None,
                shown: sees.unwrap_or(true),
                told: sees.is_some(),
            };
            member.gated.insert(*entity, gated);
            if let Some(sees) = sees {
                frame.push(protocol::visibility_update(*entity, viewer, sees, true));
            }
        }
        if !frame.is_empty() {
            self.deliver_frame(session, frame, Delivery::Reliable);
        }
    }

    /// The gated spawns `entry` sends, by entity id and prefab, worked out at its first ask.
    fn entry_gates(&mut self, entry: &Arc<HubEntry>) -> Arc<Vec<(u64, String)>> {
        let at = Arc::as_ptr(entry) as usize;
        if let Some(spawns) = self.entry_gates.of.get(&at) {
            return Arc::clone(spawns);
        }
        let gates = &self.registry.content().visibility;
        let spawns: Vec<(u64, String)> = (entry.spawns_sent())
            .filter_map(|spawn| {
                let path = spawn_prefab(spawn)?;
                gates.gate(&path)?;
                Some((spawn.entity_id?, path))
            })
            .collect();
        let spawns = Arc::new(spawns);
        self.entry_gates.of.insert(at, Arc::clone(&spawns));
        spawns
    }

    /// Every [`GATE_LOOK`] at most: each player's gated entities tested again, and each whose
    /// answer changed, or first decided, told in place, all of a player's in one frame (module
    /// docs).
    pub(super) fn follow_gates(&mut self, now: Instant) {
        if self.entry_gates.next_look.is_some_and(|next| now < next) {
            return;
        }
        self.entry_gates.next_look = Some(now + GATE_LOOK);
        let sessions: Vec<SessionId> = (self.members.iter())
            .filter(|(_, member)| !member.gated.is_empty())
            .map(|(session, _)| *session)
            .collect();
        for session in sessions {
            let Some(member) = self.members.get(&session) else {
                continue;
            };
            let held: Vec<(u64, String, Option<bool>)> = (member.gated.iter())
                .map(|(entity, gated)| (*entity, gated.path.clone(), gated.owns))
                .collect();
            let asked: Vec<(&str, Option<bool>)> = held
                .iter()
                .map(|(_, path, owns)| (path.as_str(), *owns))
                .collect();
            let decided = self.decide_gates(session, &asked);
            let Some(member) = self.members.get_mut(&session) else {
                continue;
            };
            let viewer = member.entity.0;
            let mut frame = Vec::new();
            for ((entity, ..), sees) in held.iter().zip(decided) {
                let (Some(sees), Some(gated)) = (sees, member.gated.get_mut(entity)) else {
                    continue;
                };
                if gated.shown != sees || !gated.told {
                    frame.push(protocol::visibility_update(
                        *entity,
                        viewer,
                        sees,
                        !gated.told,
                    ));
                    (gated.shown, gated.told) = (sees, true);
                }
            }
            if !frame.is_empty() {
                self.deliver_frame(session, frame, Delivery::Reliable);
            }
        }
    }
}
