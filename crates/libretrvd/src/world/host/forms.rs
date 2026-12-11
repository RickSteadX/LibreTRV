//! Conveyance forms (`libretrv_world::conveyance_forms`, data/conveyance_forms.yaml): a mount whose
//! ride puts its rider in a form on foot rather than the saddle.
//!
//! - **The start** ([`WorldHost::start_form`]): a fresh mount of a row's mount puts the row's
//!   polymorph, no-ride and scale on the rider ([`Registry::form_effects`]). The polymorph's add
//!   carries s1 f16, the look it copies (`encode`), and the no-ride's none of s1 f0, so its client
//!   dismounts by it (FACT `FUN_140771e20`) and mounts nothing again at its end. Its look is told
//!   as any form's ([`WorldHost::follow_form`]). After that update, the throw's cooldown starts by
//!   force ([`Registry::force_cooldown`]): its 0x112 op 1 {f2, f5 the row's seconds, f6 0, f7 1, f8
//!   true} reaches the owner before any throw, and the engine refuses a begin until it ends. The
//!   left button shows no sweep, so the row's `cooldown_shown` effect shows the time left in the
//!   effect bar, from the mount and from each throw, its 0x102 add carrying its s0 f4 duration,
//!   f16 icon and f23 name (the mount's) over the install prefab's (`encode`).
//! - **The throw** ([`WorldHost::bar_launchers`]): the row's throw, a 0x72, goes on the bar as a
//!   ridden conveyance's launcher does, at a collectable's place no class item holds, its 0x72 s1
//!   overridden (f12 false: its client predicts nothing), its 0x82 f0 BasicAbility (17) and 0x84
//!   f0[17] bound to it first, so the left mouse button begins it, its client drawing the aim arc
//!   from the rider's feet (FACT `FUN_14029e0a0`), and the class's own items keep their places,
//!   keys and locks (`libretrv_world::conveyance_forms::BASIC_ABILITY`). The engine throws at the
//!   client's `SetAimDirectionAndFire` along the arc it drew, draws nothing, cancels the client's
//!   use to its owner (its client waits for a key no form's look plays, FACT `FUN_1407aa970`),
//!   and the next begins once the cooldown is over; the owner is told of the bullet as anyone's,
//!   turned along its flight, and the row's marker stands where it will land until its end
//!   (`libretrv_world::ability_entities`).
//! - **Its speed** ([`Granted::Form`]): a ride's speed is the mount's 0xA0 f6 modifiers, which
//!   the rider's own client adds to its stats while its kind pass finds it mounted, untold (FACT
//!   `FUN_1406f9af0`, `FUN_1407717f0`). The form's client is on foot, so the host writes the
//!   mount's ground modifiers, with the row's `ground_speed` as their Set of MovementSpeed (the Mk
//!   IV's 65 over its mount's 90, FACT inst), into the rider's 0x0E f1 as a grant, where the
//!   client reads an effect's (OBSERVED), until the end.
//! - **Off and out** ([`WorldHost::ride_while_blocked`]): the no-ride's add bars all four
//!   conveyance kinds in 0xA2 f6, so the client's tick dismounts it from the mount it rode
//!   (FACT `FUN_140771e20`) and says `SetClientMounted (0)` (FACT `FUN_140771220`). While the bar
//!   holds the client begins no mount at all (FACT: the mount's `CanBegin`, `FUN_140772da0`, asks
//!   `FUN_1407710c0`), so at that word the bar lifts to the world's own; the no-ride still holds
//!   in trvd. A mount key then mounts and says so: the bar goes back on, its tick takes the client
//!   off, and at its word the form ends. Each bar goes in the outbox after what came before it,
//!   so the client meets every bar before its lift.
//! - **What the others see**: the form on foot, never its ride. A conveyance's relayed begin
//!   toggles a copy's mounted 0xA2 f0, which a copy's update leaves alone (FACT `FUN_140773730`,
//!   `FUN_1404ec3a0`), and a mounted copy draws its mount with the form at its saddle, so a form
//!   mount's begin and `SetClientMounted (1)`, and any conveyance's begin while the no-ride holds
//!   (the way out), are told to the rider alone (`crate::world::actions`); a newcomer's copy is
//!   spawned on foot. Its banner, which the client hangs at `AP_flag`, is hidden while the form
//!   holds when its look has none
//!   (`libretrv_world::conveyance_forms::ConveyanceForms::hide_banners`). A throw other than the
//!   form's, whose use its client would never finish, is refused at its begin
//!   (`libretrv_world::abilities`).
//! - **The end** ([`WorldHost::end_form`]): its effects end, the look, the bar and the speed go
//!   back, and the throw's cooldown completes, its effect gone; its no-ride's end lifts the bar.
//!   A mount ends it as above, and so do a death (its effects end), a class switch (before the
//!   switch, `WorldHost::switch_to`), and a leave or a world change, which drop the player whole.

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
    /// starts (module docs).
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
        // A newcomer is shown the form on foot, as the others are told it (module docs).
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

    /// Ends the conveyance form `session`'s player holds, if any (module docs).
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
    /// a mount, and a mount bars it again (module docs).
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
    /// its ridden conveyance's, else its form's throw at BasicAbility (module docs).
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
    /// the usable bar (module docs).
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
