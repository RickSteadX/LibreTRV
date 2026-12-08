//! Tether groups: players near each other join one by invite (each player's 0x33A, FACT; the
//! exe keeps the groups on the world's 0x338, trvd per world here). The rules are the exe's
//! authority code (FACT, `FUN_1407a60e0` to `FUN_1407a8710`); the numbers are data/tuning.yaml's
//! `tether`.
//!
//! - `Invite (i64 target)`: the inviter has no invite of its own pending; the target is a player
//!   of its world within `reach`, in no group and with no invite pending, else nothing happens.
//!   A target that refused this inviter `declines` times within `declines_s` holds it back with
//!   `OnError (5)`. Else the inviter's group hears `$Tether_PlayerInvitedFormat` and the target
//!   gets `OnInvited (group, inviter)`, -1 for a group its accept makes.
//! - `OnAcceptInvitation ()`: a group made for an inviter in none (the inviter first, its leader),
//!   then the join: past `size` members `OnError (1)`, a group gone `2`. A member's 0x33A f0 is
//!   its group and f1 true, the HUD's tether icon (FACT: the creator's set, a joiner's the
//!   negation of the 0x338 flag, false by default), shown to the world and, after the others'
//!   spawns, to a player who comes in later (ours); each join is told the group as
//!   `$Tether_PlayerJoinedFormat`. A player in a group holds no invite: its join drops any sent
//!   to it (ours). An inviter leaving the world takes its invites with it, and their accept does
//!   nothing, as the exe's does (FACT `FUN_1407a64d0`).
//! - `OnDeclineInvitation ()`: `OnError (4)` to the inviter, a refusal counted.
//! - `Leave (i64 player)`, or `Leave ()`: the player itself, or a member its leader kicks, as
//!   `Kick (i64 player)` does (FACT the name, its handler a stub; ours the leader's alone). The
//!   leader's leave, or any leave of a group of two, disbands it: `$Tether_Disbanded`, every f0
//!   -1 and f1 false. Else `$Tether_PlayerLeftFormat`, the player's f0 -1. A player leaving its
//!   world leaves too, its refusals there forgotten; a world's state goes with its last player.
//!
//! The group's lines go to its members as system lines (`WORLD_LOC_NOTIFICATION`, ours: the exe
//! says them on the group's chat channel). The 0x33A f2 timepoint, the out-of-range warning's,
//! is not sent.

use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

use libretrv_codec::RawMessage;
use libretrv_entity::{BuildError, Delta, UpdateBuilder, Val};
use libretrv_store::WorldId;
use libretrv_world::mobs::distance_3d;
use libretrv_world::{EntityId, SessionId};
use tracing::debug;

use super::{Delivery, WorldHost, id64};
use crate::protocol;
use crate::world::net_event::{self, Param};

/// The tether's component, 0x33A (FACT).
const TETHER_COMPONENT: u64 = 0x33A;

/// `OnError`'s codes (FACT `FUN_1401630e0`); 3, InvalidTarget, is the exe's joiner not found
/// (`FUN_1407a85e0`), never trvd's: its accepter is in the world.
const MAX_CAPACITY: i64 = 1;
const INVALID_GROUP: i64 = 2;
const DECLINED: i64 = 4;
const COOLDOWN: i64 = 5;

/// One world's tether groups.
#[derive(Debug, Default)]
pub(super) struct Tethers {
    /// The groups by id, each its members, the leader first.
    groups: BTreeMap<i32, Vec<SessionId>>,
    /// The next group's id.
    next: i32,
    /// The invites waiting for an answer: by invitee, the inviter and the inviter's group then.
    pending: HashMap<SessionId, (SessionId, Option<i32>)>,
    /// The refusals by (invitee, inviter): how many, and when the last came.
    declines: HashMap<(SessionId, SessionId), (u32, Instant)>,
}

impl Tethers {
    fn group_of(&self, session: SessionId) -> Option<i32> {
        (self.groups.iter())
            .find(|(_, members)| members.contains(&session))
            .map(|(&id, _)| id)
    }

    /// Whether it holds nothing: no group, invite or refusal.
    fn is_empty(&self) -> bool {
        self.groups.is_empty() && self.pending.is_empty() && self.declines.is_empty()
    }
}

impl WorldHost {
    /// A tether request of `session`'s player (module docs): `name` with `params` at `now`.
    pub(crate) fn tether_event(
        &mut self,
        session: SessionId,
        name: &str,
        params: &[Param],
        now: Instant,
    ) {
        let other = || {
            let id = params.first().and_then(Param::as_i64)?;
            Some(EntityId(u64::try_from(id).ok()?))
        };
        match name {
            net_event::TETHER_INVITE => match other() {
                Some(target) => self.tether_invite(session, target, now),
                None => debug!(%session, "a tether invite in another layout; ignored"),
            },
            // A leave with no player is the sender's own.
            net_event::TETHER_LEAVE | net_event::TETHER_KICK => {
                let own = self.entity_of(session);
                if let Some(player) = other().or(own.filter(|_| params.is_empty())) {
                    self.tether_leave(session, player);
                }
            }
            net_event::ON_ACCEPT_INVITATION => self.tether_accept(session),
            net_event::ON_DECLINE_INVITATION => self.tether_decline(session, now),
            _ => {}
        }
    }

    /// `Invite (target)` of `inviter` at `now`.
    fn tether_invite(&mut self, inviter: SessionId, target: EntityId, now: Instant) {
        let rules = self.registry.content().data.tuning().tether;
        let Some(world) = self.registry.world_of(inviter) else {
            return;
        };
        let Some(&invitee) = self.by_entity.get(&target) else {
            return;
        };
        let near = (self.position_of(inviter).zip(self.position_of(invitee)))
            .is_some_and(|(a, b)| distance_3d(a, b) <= rules.reach);
        if invitee == inviter || !near || self.registry.world_of(invitee) != Some(world) {
            return;
        }
        let tethers = self.tethers.entry(world).or_default();
        let busy = |s: SessionId| tethers.pending.contains_key(&s) || tethers.group_of(s).is_some();
        if tethers.pending.contains_key(&inviter) || busy(invitee) {
            return;
        }
        let span = Duration::from_secs_f64(rules.declines_s.max(0.0));
        tethers
            .declines
            .retain(|_, (_, at)| now.saturating_duration_since(*at) < span);
        let refused = tethers.declines.get(&(invitee, inviter));
        if refused.is_some_and(|(count, _)| *count >= rules.declines) {
            self.tether_error(inviter, COOLDOWN);
            return;
        }
        let group = tethers.group_of(inviter);
        tethers.pending.insert(invitee, (inviter, group));
        if let Some(group) = group {
            let name = self.player_name(invitee);
            self.tell_group(world, group, "$Tether_PlayerInvitedFormat", &[name]);
        }
        let (Some(from), Some(to)) = (self.entity_of(inviter), self.entity_of(invitee)) else {
            return;
        };
        let invited = [
            Param::Int(group.map_or(-1, i64::from)),
            Param::Int64(id64(from)),
        ];
        let event = tether_event(to, net_event::ON_INVITED, &invited);
        self.deliver_frame(invitee, vec![event], Delivery::Reliable);
    }

    /// `OnAcceptInvitation ()` of `invitee`.
    fn tether_accept(&mut self, invitee: SessionId) {
        let Some(world) = self.registry.world_of(invitee) else {
            return;
        };
        let Some(tethers) = self.tethers.get_mut(&world) else {
            return;
        };
        let Some((inviter, group)) = tethers.pending.remove(&invitee) else {
            return;
        };
        // A join drops the invites to its player (`tether_join`): a member holds none.
        if tethers.group_of(invitee).is_some() {
            debug!(%invitee, "a tether accept of a player in a group; ignored");
            return;
        }
        let held = |group: i32| {
            tethers
                .groups
                .get(&group)
                .is_some_and(|m| m.contains(&inviter))
        };
        let joined = match group {
            // The invite named a group: the inviter must still be in it.
            Some(group) if held(group) => Ok(group),
            Some(_) => Err(INVALID_GROUP),
            // An inviter in a group since joins that one.
            None => match tethers.group_of(inviter) {
                Some(group) => Ok(group),
                // Made for the inviter, its leader.
                None => {
                    let group = tethers.next;
                    tethers.next += 1;
                    tethers.groups.insert(group, Vec::new());
                    self.tether_join(world, group, inviter)
                }
            },
        };
        if let Err(code) = joined.and_then(|group| self.tether_join(world, group, invitee)) {
            self.tether_error(invitee, code);
        }
    }

    /// `player` into `group` of `world`: its 0x33A, the group's line.
    fn tether_join(&mut self, world: WorldId, group: i32, player: SessionId) -> Result<i32, i64> {
        let size = self.registry.content().data.tuning().tether.size;
        let Some(tethers) = self.tethers.get_mut(&world) else {
            return Err(INVALID_GROUP);
        };
        let Some(members) = tethers.groups.get_mut(&group) else {
            return Err(INVALID_GROUP);
        };
        if members.len() >= size {
            return Err(MAX_CAPACITY);
        }
        members.push(player);
        // In a group, it holds no invite: one sent to it before is void.
        tethers.pending.remove(&player);
        self.tether_shown(world, player, Some(group));
        let name = self.player_name(player);
        self.tell_group(world, group, "$Tether_PlayerJoinedFormat", &[name]);
        Ok(group)
    }

    /// `OnDeclineInvitation ()` of `invitee` at `now`.
    fn tether_decline(&mut self, invitee: SessionId, now: Instant) {
        let Some(world) = self.registry.world_of(invitee) else {
            return;
        };
        let most = self.registry.content().data.tuning().tether.declines;
        let Some(tethers) = self.tethers.get_mut(&world) else {
            return;
        };
        let Some((inviter, _)) = tethers.pending.remove(&invitee) else {
            return;
        };
        let refusals = tethers
            .declines
            .entry((invitee, inviter))
            .or_insert((0, now));
        if refusals.0 < most {
            *refusals = (refusals.0 + 1, now);
        }
        self.tether_error(inviter, DECLINED);
    }

    /// `Leave (player)` of `session`: its own leave, or its leader's kick of `player`.
    fn tether_leave(&mut self, session: SessionId, player: EntityId) {
        let Some(&leaver) = self.by_entity.get(&player) else {
            return;
        };
        let Some(world) = self.registry.world_of(session) else {
            return;
        };
        let Some(tethers) = self.tethers.get(&world) else {
            return;
        };
        let Some(group) = tethers.group_of(leaver) else {
            return;
        };
        let leader = tethers.groups.get(&group).and_then(|m| m.first().copied());
        if leaver != session && leader != Some(session) {
            return;
        }
        self.tether_left(world, group, leaver);
    }

    /// `leaver` out of `group` of `world`: the group disbanded when it led it or two were in it.
    fn tether_left(&mut self, world: WorldId, group: i32, leaver: SessionId) {
        let Some(tethers) = self.tethers.get_mut(&world) else {
            return;
        };
        let Some(members) = tethers.groups.get_mut(&group) else {
            return;
        };
        if members.first() == Some(&leaver) || members.len() < 3 {
            let members = tethers.groups.remove(&group).unwrap_or_default();
            for &member in &members {
                self.tether_shown(world, member, None);
            }
            self.tell(&members, "$Tether_Disbanded", &[]);
            return;
        }
        let told = members.clone();
        members.retain(|member| *member != leaver);
        self.tether_shown(world, leaver, None);
        let name = self.player_name(leaver);
        self.tell(&told, "$Tether_PlayerLeftFormat", &[name]);
    }

    /// `session`'s player leaves its world: out of its group, its invites and refusals dropped,
    /// the world's state too once it holds nothing.
    pub(super) fn tether_gone(&mut self, session: SessionId) {
        let Some(world) = self.registry.world_of(session) else {
            return;
        };
        let Some(tethers) = self.tethers.get_mut(&world) else {
            return;
        };
        let apart = |a: SessionId, b: SessionId| a != session && b != session;
        (tethers.pending).retain(|&invitee, (inviter, _)| apart(invitee, *inviter));
        (tethers.declines).retain(|&(invitee, inviter), _| apart(invitee, inviter));
        if let Some(group) = tethers.group_of(session) {
            self.tether_left(world, group, session);
        }
        if self.tethers.get(&world).is_some_and(Tethers::is_empty) {
            self.tethers.remove(&world);
        }
    }

    /// `session`'s 0x33A f0 `group` and f1 whether it is in one, to every player of `world`.
    fn tether_shown(&mut self, world: WorldId, session: SessionId, group: Option<i32>) {
        let Some(entity) = self.entity_of(session) else {
            return;
        };
        let update = match tether_update(entity, group) {
            Ok(update) => update,
            Err(error) => {
                debug!(%error, "a tether update could not be built");
                return;
            }
        };
        for to in self.sessions_in(world) {
            self.deliver_frame(to, vec![update.clone()], Delivery::Reliable);
        }
    }

    /// `OnError (code)` to `session`'s player.
    fn tether_error(&mut self, session: SessionId, code: i64) {
        if let Some(entity) = self.entity_of(session) {
            let event = tether_event(entity, net_event::ON_TETHER_ERROR, &[Param::Int(code)]);
            self.deliver_frame(session, vec![event], Delivery::Reliable);
        }
    }

    /// The line `key` with `args` to every member of `group` of `world`.
    fn tell_group(&mut self, world: WorldId, group: i32, key: &str, args: &[String]) {
        let members = (self.tethers.get(&world))
            .and_then(|tethers| tethers.groups.get(&group).cloned())
            .unwrap_or_default();
        self.tell(&members, key, args);
    }

    /// The line `key` with `args` to each of `sessions`.
    fn tell(&mut self, sessions: &[SessionId], key: &str, args: &[String]) {
        let line = protocol::clubs::club_notice(key, args);
        for &to in sessions {
            self.deliver_frame(to, vec![line.clone()], Delivery::Reliable);
        }
    }

    /// The other members of `session`'s player's tether group within the tether's reach of it
    /// (party credit, `tally`).
    pub(super) fn tether_mates_near(&self, session: SessionId) -> Vec<SessionId> {
        let reach = self.registry.content().data.tuning().tether.reach;
        let Some(world) = self.registry.world_of(session) else {
            return Vec::new();
        };
        let Some(tethers) = self.tethers.get(&world) else {
            return Vec::new();
        };
        let Some(group) = tethers.group_of(session) else {
            return Vec::new();
        };
        let at = self.position_of(session);
        let near = |mate: SessionId| {
            (at.zip(self.position_of(mate))).is_some_and(|(a, b)| distance_3d(a, b) <= reach)
        };
        (tethers.groups.get(&group).into_iter().flatten().copied())
            .filter(|&mate| mate != session && near(mate))
            .collect()
    }

    /// The 0x33A of each group member of `session`'s world, for its player at its join, after the
    /// others' spawns, which carry the client's defaults (as `trade`'s `posts_at_join`).
    pub(super) fn tethers_at_join(&self, session: SessionId) -> Vec<RawMessage> {
        let world = self.registry.world_of(session);
        let Some(tethers) = world.and_then(|world| self.tethers.get(&world)) else {
            return Vec::new();
        };
        let members = (tethers.groups.iter())
            .flat_map(|(&group, members)| members.iter().map(move |&member| (group, member)));
        members
            .filter_map(|(group, member)| tether_update(self.entity_of(member)?, Some(group)).ok())
            .collect()
    }

    /// Whether `world` holds tether state.
    #[cfg(test)]
    pub(crate) fn holds_tethers(&self, world: WorldId) -> bool {
        self.tethers.contains_key(&world)
    }

    /// The tether group of `session`'s player and its members, itself among them.
    #[cfg(test)]
    pub(crate) fn tether_group(&self, session: SessionId) -> Option<(i32, Vec<SessionId>)> {
        let tethers = self.tethers.get(&self.registry.world_of(session)?)?;
        let group = tethers.group_of(session)?;
        Some((group, tethers.groups.get(&group)?.clone()))
    }

    fn entity_of(&self, session: SessionId) -> Option<EntityId> {
        self.members.get(&session).map(|member| member.entity)
    }

    fn player_name(&self, session: SessionId) -> String {
        let account = self.members.get(&session).map(|member| member.account);
        (account.and_then(|account| self.shown_owner(account)))
            .map(|(_, name)| name)
            .unwrap_or_default()
    }
}

/// `event` with `params` on `entity`'s 0x33A.
fn tether_event(entity: EntityId, event: &str, params: &[Param]) -> RawMessage {
    protocol::net_event_message(entity.0, event, params, net_event::TETHER_COMPONENT_ID)
}

/// `entity`'s 0x33A: f0 its group, -1 for none, and f1 whether it is in one, the tether icon
/// (FACT the fields and their values while the 0x338 flag is false, as trvd keeps it).
fn tether_update(entity: EntityId, group: Option<i32>) -> Result<RawMessage, BuildError> {
    let mut delta = Delta::new(TETHER_COMPONENT)?;
    delta.set_in(0, 0, Val::Int(group.map_or(-1, i64::from)))?;
    delta.set_in(0, 1, Val::Bool(group.is_some()))?;
    let mut run = UpdateBuilder::new();
    run.push_delta(&delta);
    Ok(protocol::entity_update(entity.0, &[run.bytes()]))
}
