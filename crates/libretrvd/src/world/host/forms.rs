//! Conveyance forms (`libretrv_world::conveyance_forms`, data/conveyance_forms.yaml): a mount whose
//! ride puts its rider in a form on foot rather than the saddle.
//!
//! - **The start** ([`WorldHost::start_form`]): a fresh mount of a row's mount puts the row's
//!   polymorph, no-ride and scale on the rider ([`Registry::form_effects`]). The polymorph's add
//!   carries s1 f16, the look it copies (`encode`), and the no-ride's none of s1 f0, so its client
//!   dismounts by it (FACT `FUN_140771e20`) and mounts nothing again at its end. Its look is told
//!   as any form's ([`WorldHost::follow_form`]), and the row's launcher stands in for the class
//!   item of its slot type ([`WorldHost::swap_ins`]), with its 0x222 s1 and 0x82 slot type
//!   overridden on the bar. After that update, the launcher's cooldown starts by force
//!   ([`Registry::force_cooldown`]): its 0x112 op 1 {f2, f5 the row's seconds, f6 0, f7 1, f8
//!   true} reaches the owner before any shot, and the engine refuses a begin until it ends.
//! - **The end** ([`WorldHost::end_form`]): its effects end, the look and the bar go back, and the
//!   launcher's cooldown completes. A mount of the row's mount while the form holds ends it
//!   ([`WorldHost::mount_refused`]: the client mounts, which the no-ride answers on foot, INFERRED
//!   from `FUN_140771e20`'s check, which runs at its tick and not at the begin), and so do a
//!   death (its effects end), a class switch, and a leave or a world change, which drop the
//!   player whole.

use std::sync::Arc;
use std::time::Instant;

use libretrv_content::tables::{UseKind, prefab_key};
use libretrv_store::Store;
use libretrv_world::SessionId;
use tracing::debug;

use super::WorldHost;
use crate::world::content::Equippable;

impl WorldHost {
    /// After `session`'s player mounted `mount`: when a row names it and no form holds, the form
    /// starts (module docs).
    pub(super) fn start_form(&mut self, store: &mut Store, session: SessionId, mount: &str) {
        let content = Arc::clone(self.registry.content());
        let Some(row) = content.forms.of_mount(mount) else {
            return;
        };
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        if member.shape.is_some() {
            return;
        }
        member.shape = Some(row.key.clone());
        let now = Instant::now();
        let form = &row.form;
        let scale = form.scale.iter().map(|scale| scale.prefab.clone());
        let effects = [form.polymorph.clone(), form.no_ride.clone()];
        let effects = effects.into_iter().chain(scale).collect();
        let events = self.registry.form_effects(session, effects, now);
        self.route_engine(store, events, now);
        self.follow_swaps(store, session);
        let launcher = &row.launcher.prefab;
        let started = (self.registry).force_cooldown(session, launcher, row.cooldown_at_mount);
        self.route(started, None);
        debug!(%session, form = %row.key, "a conveyance form started");
    }

    /// Ends the conveyance form `session`'s player holds, if any (module docs).
    pub(super) fn end_form(&mut self, store: &mut Store, session: SessionId) {
        let Some(key) = (self.members.get_mut(&session)).and_then(|member| member.shape.take())
        else {
            return;
        };
        let now = Instant::now();
        let events = self.registry.form_effects(session, Vec::new(), now);
        self.route_engine(store, events, now);
        self.follow_swaps(store, session);
        let content = Arc::clone(self.registry.content());
        if let Some(row) = content.forms.get(&key) {
            let done = self.registry.finish_cooldown(session, &row.launcher.prefab);
            self.route(done, None);
        }
        debug!(%session, form = %key, "a conveyance form ended");
    }

    /// `session`'s player's client mounted the conveyance of `slot` while a no-ride held, which
    /// left it on foot (`crate::world::actions`): when that conveyance is the mount of the form
    /// it holds, the form ends (module docs).
    pub(crate) fn mount_refused(&mut self, store: &mut Store, session: SessionId, slot: i64) {
        let Some(key) = (self.members.get(&session)).and_then(|member| member.shape.clone()) else {
            return;
        };
        let content = Arc::clone(self.registry.content());
        let chosen = self.chosen_conveyance(store, session, slot);
        let ours =
            (content.forms.get(&key)).is_some_and(|row| chosen.as_deref() == Some(&row.mount));
        if ours {
            self.end_form(store, session);
        }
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

    /// The launcher of the form `session`'s player holds, standing in for its class's first item
    /// of the row's slot type: that item's key and the launcher at that slot type
    /// ([`WorldHost::swap_ins`]).
    pub(super) fn form_swap(&self, session: SessionId) -> Option<(String, Equippable)> {
        let key = self.members.get(&session)?.shape.as_ref()?;
        let content = self.registry.content();
        let row = content.forms.get(key)?;
        let abilities = &content.abilities;
        let class = self.engine_class_key(session)?;
        let slot_type = i64::try_from(row.launcher.slot_type).ok();
        let mut items = abilities.class_abilities(&class);
        let from =
            items.find(|path| abilities.get(path).and_then(|use_| use_.slot_type) == slot_type)?;
        let to = Equippable {
            path: row.launcher.prefab.clone(),
            slot_type: Some(row.launcher.slot_type),
        };
        Some((from.to_owned(), to))
    }

    /// The launcher of the form `session`'s player holds, with the fields the row gave it, for
    /// its bar item's 0x222 override ([`crate::world::content::PlayerProfile::form_launcher`]).
    pub(super) fn form_launcher(
        &self,
        session: SessionId,
    ) -> Option<(String, libretrv_content::tables::Launcher)> {
        let key = self.members.get(&session)?.shape.as_ref()?;
        let content = self.registry.content();
        let path = &content.forms.get(key)?.launcher.prefab;
        match &content.abilities.get(path)?.kind {
            UseKind::Launcher(launcher) => Some((prefab_key(path), launcher.clone())),
            _ => None,
        }
    }

    /// The conveyance `session`'s player chose for `slot`, by key.
    fn chosen_conveyance(
        &self,
        store: &mut Store,
        session: SessionId,
        slot: i64,
    ) -> Option<String> {
        let profile = self.player_profile(store, session)?;
        let players = self.entry.players();
        let mut chosen = players.chosen_on_bar(&profile).into_iter();
        let (key, _) = chosen.find(|(_, slot_type)| i64::try_from(*slot_type) == Ok(slot))?;
        Some(prefab_key(key))
    }
}
