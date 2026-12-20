//! Conveyance forms (`libretrv_world::conveyance_forms`, data/conveyance_forms.yaml): a mount whose
//! ride puts its rider in a form on foot rather than the saddle.

use std::sync::Arc;
use std::time::Instant;

use libretrv_content::tables::{ItemDef, Modifier, UseKind, prefab_key};
use libretrv_store::Store;
use libretrv_world::SessionId;
use libretrv_world::conveyance_forms::BASIC_ABILITY;
use libretrv_world::stats::{Granted, conveyance_modifiers};
use tracing::debug;

use super::{Delivery, WorldHost};
use crate::protocol;
use crate::world::content::Equippable;

/// The conveyance kind of a ride on the ground, whose movement modifiers a form's mount gives.
const GROUND: i64 = 0;

impl WorldHost {
    /// After `session`'s player mounted `mount`: when a row names it and no form holds, the form
    /// starts.
    pub(super) fn start_form(&mut self, store: &mut Store, session: SessionId, mount: &ItemDef) {
        let content = Arc::clone(self.registry.content());
        let Some(row) = content.forms.of_mount(&mount.path) else {
            return;
        };
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        if member.shape.is_some() {
            return;
        }
        member.shape = Some(row.key.clone());
        // A newcomer is shown the form on foot, as the others are told it.
        member.mount = protocol::MountState::ON_FOOT;
        let now = Instant::now();
        let form = &row.form;
        let scale = form.scale.iter().map(|scale| scale.prefab.clone());
        let effects = [form.polymorph.clone(), form.no_ride.clone()];
        let effects = effects.into_iter().chain(scale).collect();
        let events = self.registry.form_effects(session, effects, now);
        self.route_engine(store, events, now);
        self.follow_swaps(store, session);
        self.follow_throw(store, session, None);
        self.form_speed(
            session,
            row.ground_modifiers(conveyance_modifiers(mount, GROUND)),
        );
        let throw = &row.throw.prefab;
        let seconds = row.cooldown_at_mount;
        let started = (self.registry).force_cooldown(session, throw, seconds, now);
        self.route_engine(store, started, now);
        debug!(%session, form = %row.key, "a conveyance form started");
    }

    /// Ends the conveyance form `session`'s player holds, if any.
    pub(super) fn end_form(&mut self, store: &mut Store, session: SessionId) {
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        member.leaving = false;
        let Some(key) = member.shape.take() else {
            return;
        };
        let now = Instant::now();
        let events = self.registry.form_effects(session, Vec::new(), now);
        self.route_engine(store, events, now);
        self.follow_swaps(store, session);
        self.follow_throw(store, session, Some(&key));
        self.form_speed(session, Vec::new());
        let content = Arc::clone(self.registry.content());
        if let Some(row) = content.forms.get(&key) {
            let done = (self.registry).finish_cooldown(session, &row.throw.prefab, now);
            self.route_engine(store, done, now);
        }
        debug!(%session, form = %key, "a conveyance form ended");
    }

    /// Gives `session`'s player `speed` as its form's ([`Granted::Form`]), told as a restat.
    fn form_speed(&mut self, session: SessionId, speed: Vec<Modifier>) {
        match self.registry.set_granted(session, Granted::Form, speed) {
            Ok(events) => {
                self.route(events, None);
            }
            Err(error) => debug!(%session, %error, "no form speed to set"),
        }
    }

    /// `session`'s player's client mounted (`mounted`) or got off while a no-ride held it on foot
    /// (`crate::world::actions`): in a conveyance form, off lifts the bar, or ends the form after
    /// a mount, and a mount bars it again.
    pub(crate) fn ride_while_blocked(
        &mut self,
        store: &mut Store,
        session: SessionId,
        mounted: bool,
    ) {
        let Some(member) = self.members.get_mut(&session).filter(|m| m.shape.is_some()) else {
            return;
        };
        let (player, leaving) = (member.entity.0, member.leaving);
        member.leaving |= mounted;
        let barred = if mounted {
            libretrv_world::minigame::ALL_RIDES
        } else if leaving {
            self.end_form(store, session);
            return;
        } else {
            let world = self.registry.world_of(session);
            world.map_or(0, |at| self.rides_barred_for(session, at))
        };
        let bar = protocol::no_ride_update(player, barred);
        self.deliver_frame(session, vec![bar], Delivery::Reliable);
    }

    /// When `session`'s player holds a form whose effects a death or any end took, the form
    /// ends ([`WorldHost::follow_form`] asks first): whether it did.
    pub(super) fn form_lost(&mut self, store: &mut Store, session: SessionId) -> bool {
        let shaped = (self.members.get(&session)).is_some_and(|member| member.shape.is_some());
        if !shaped || self.registry.holds_form(session) {
            return false;
        }
        self.end_form(store, session);
        true
    }

    /// The throw of the form `session`'s player holds, with the fields the row gave it, for its
    /// bar item's 0x72 override ([`crate::world::content::PlayerProfile::form_throw`]).
    pub(super) fn form_throw(&self, session: SessionId) -> Option<FormThrow> {
        let key = self.members.get(&session)?.shape.as_ref()?;
        self.row_throw(key)
    }

    /// The throw of the row `key`, with the fields the row gave it.
    fn row_throw(&self, key: &str) -> Option<FormThrow> {
        let content = self.registry.content();
        let path = &content.forms.get(key)?.throw.prefab;
        match &content.abilities.get(path)?.kind {
            UseKind::Thrower(throw) => Some((prefab_key(path), throw.clone())),
            _ => None,
        }
    }

    /// The launchers on `session`'s player's bar ([`crate::world::content::PlayerProfile::launchers`]):
    /// its ridden conveyance's, else its form's throw at BasicAbility.
    pub(super) fn bar_launchers(&self, session: SessionId) -> Vec<Equippable> {
        let Some(member) = self.members.get(&session) else {
            return Vec::new();
        };
        if !member.launchers.is_empty() {
            return member.launchers.clone();
        }
        let form = self.form_throw(session).map(|(path, _)| Equippable {
            path,
            slot_type: Some(BASIC_ABILITY),
        });
        form.into_iter().collect()
    }

    /// Whether `path` is the throw of the form `session`'s player holds, which it may begin off
    /// the usable bar.
    pub(super) fn form_throws(&self, session: SessionId, path: &str) -> bool {
        let form = self.form_throw(session);
        form.is_some_and(|(throw, _)| throw == prefab_key(path))
    }

    /// Tells `session`'s player's bar its form's throw came on, or, after the row `ended`'s
    /// end, went off: the profile before differs from now in that alone, so the look told
    /// already is not told again ([`WorldHost::follow_bar`]).
    fn follow_throw(&mut self, store: &mut Store, session: SessionId, ended: Option<&str>) {
        let Some(after) = self.player_profile(store, session) else {
            return;
        };
        let shot = match ended {
            Some(key) => self.row_throw(key),
            None => None,
        };
        let launchers = match &shot {
            Some((path, _)) if after.launchers.is_empty() => vec![Equippable {
                path: path.clone(),
                slot_type: Some(BASIC_ABILITY),
            }],
            Some(_) => after.launchers.clone(),
            None => self
                .members
                .get(&session)
                .map_or_else(Vec::new, |m| m.launchers.clone()),
        };
        let before = after
            .clone()
            .with_launchers(launchers)
            .with_form_throw(shot);
        if before.launchers == after.launchers {
            return;
        }
        let Some(entity) = self.members.get(&session).map(|member| member.entity) else {
            return;
        };
        self.follow_bar(store, session, (&before, &self.own_ids(entity)), &after);
    }
}

/// A form's throw by key, with the fields its row gave it.
type FormThrow = (String, libretrv_content::tables::Thrower);
