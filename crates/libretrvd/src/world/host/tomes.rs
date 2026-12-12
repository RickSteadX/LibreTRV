//! A player's tome bars: the charge its quest chests give the tome on
//! its bar, kept in its profile's `extra` ([`TOMES_KEY`]), written with its Star Bar's, cached on
//! its member from the join and shown in its own 0x66 ([`protocol::Tomes`]). A chest gives
//! data/rewards.yaml's charge for its role under the cap its Star Bar keeps
//! ([`WorldHost::chest_rewards`]), to a tome of the install's 0x284 ([`TomeDef`]) whose fill's
//! claim the install holds and which is not asleep, until it is full, and the same to the
//! auto-use item its class wears, a leaflet, on f4. A full tome pays that claim at its chest, the
//! charge past its cap kept, and a legendary one then sleeps; a full leaflet's claim waits a day,
//! and the leaflet is used up. A chest's charge for a tome asleep is lost, with `TomeXPNag`. The
//! tomes asleep wake at the week's turn, Monday 11:00 UTC, read at the join, at a chest and by an
//! admin, as the client clears its own copy (FACT), so the turn is not told.

use std::time::Instant;

use libretrv_codec::RawMessage;
use libretrv_content::tables::{TomeDef, slot_type};
use libretrv_entity::UpdateBuilder;
use libretrv_store::{AccountId, Actor, ItemRow, Store, StoreError};
use libretrv_world::{EntityId, GrantError, SessionId, WorldError};
use tracing::warn;

use super::claims::Gave;
use super::wallet::GiveError;
use super::{Delivery, WorldHost, wallet};
use crate::protocol::{self, Tomes};
use crate::world::content::{Claiming, PlayerProfile, PurchaseRefusal};

/// The key of `profile_meta`'s `extra` under which trvd keeps a player's tome bars.
pub(super) const TOMES_KEY: &str = "tomes";

const WEEK_MS: i64 = 7 * 24 * 3_600_000;

/// What an admin's `tome.set` sets.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct TomeSet {
    pub(crate) charge: Option<u32>,
    pub(crate) auto: Option<u32>,
    /// Whether every tome asleep wakes.
    pub(crate) clear: bool,
}

/// The tome on a player's bar, or the auto-use item it wears, whose fill pays a claim
/// ([`WorldHost::tome_on_bar`], [`WorldHost::auto_use_worn`]).
pub(super) struct OnBar {
    path: String,
    def: TomeDef,
    /// Whether it sleeps until the week's turn.
    pub(super) asleep: bool,
    /// The auto-use item, which its fill uses up; `None` for the tome on the bar.
    pub(super) used_up: Option<EntityId>,
}

/// A fill ([`OnBar::filled`]): its claim, the tome bars after it, and the auto-use item it uses up.
pub(super) struct TomeFill {
    pub(super) claim: String,
    pub(super) after: Tomes,
    pub(super) used_up: Option<EntityId>,
}

impl OnBar {
    /// Its bar in `tomes`: f4 for the auto-use item, else f0.
    fn bar<'t>(&self, tomes: &'t mut Tomes) -> &'t mut u32 {
        match self.used_up {
            Some(_) => &mut tomes.auto,
            None => &mut tomes.charge,
        }
    }

    /// Whether it takes charge in `tomes`: not asleep or full, until its fill pays.
    pub(super) fn takes_charge(&self, tomes: &Tomes) -> bool {
        let charge = if self.used_up.is_some() {
            tomes.auto
        } else {
            tomes.charge
        };
        !self.asleep && charge < self.def.cap
    }

    /// `charge` added to its bar in `tomes`.
    pub(super) fn add(&self, tomes: &mut Tomes, charge: u32) {
        let bar = self.bar(tomes);
        *bar = bar.saturating_add(charge);
    }

    /// Its fill once its bar in `tomes` reaches its cap: the cap's
    /// charge gone, the rest kept (OBSERVED), a legendary tome asleep, an auto-use item used up.
    pub(super) fn filled(&self, tomes: &Tomes) -> Option<TomeFill> {
        let mut after = tomes.clone();
        let bar = self.bar(&mut after);
        if self.asleep || *bar < self.def.cap {
            return None;
        }
        *bar -= self.def.cap;
        if self.def.legendary {
            after.cooling.push(self.path.clone());
        }
        Some(TomeFill {
            claim: self.def.reward.clone(),
            after,
            used_up: self.used_up,
        })
    }
}

impl WorldHost {
    /// When the tomes' week began, Unix ms by the registry's wall clock.
    pub(super) fn tome_week(&self) -> i64 {
        let now = self.registry.wall_ms(Instant::now());
        libretrv_world::crafting::next_reset(wallet::WEEKLY, now).map_or(0, |next| next - WEEK_MS)
    }

    /// `account`'s tome bars for its player entering a world, in this week; `None`, its chests
    /// then charging nothing, when the stored ones do not read.
    pub(super) fn tomes_at_join(&self, store: &mut Store, account: AccountId) -> Option<Tomes> {
        let tomes: Option<Tomes> = self.read_extra(store, account, TOMES_KEY);
        if tomes.is_none() {
            warn!("a player's tome bars did not read; its chests charge nothing");
        }
        Some(tomes?.on(self.tome_week()))
    }

    /// The tome on `session`'s player's bar (module docs), when its tome bars read and its fill
    /// pays a claim of the install: none for the test tome (ours).
    pub(super) fn tome_on_bar(&self, session: SessionId) -> Option<OnBar> {
        let member = self.members.get(&session)?;
        let tomes = member.tomes.clone()?.on(self.tome_week());
        let profile = PlayerProfile::new("", 0, [0.0; 3])
            .with_selected(member.selected.clone())
            .with_collected(member.collected.clone());
        let profile = (self.entry.players()).owned_view(profile, &member.ride_pin);
        let players = self.entry.players();
        let chosen = players.chosen_on_bar(&profile).into_iter();
        let mut tome = chosen.filter(|(_, slot)| i64::try_from(*slot) == Ok(slot_type::TOME));
        let (path, _) = tome.next()?;
        let def = self.fill_of(path)?;
        let asleep = tomes.cooling.iter().any(|cooling| cooling == path);
        Some(OnBar {
            path: path.to_owned(),
            def,
            asleep,
            used_up: None,
        })
    }

    /// The auto-use item `session`'s player's active class wears in its Edible slot, a leaflet
    /// (FACT `FUN_1407af110`), when its tome bars read and its fill pays a claim of the install.
    pub(super) fn auto_use_worn(&self, session: SessionId) -> Option<OnBar> {
        self.members.get(&session)?.tomes.as_ref()?;
        let worn = self.registry.worn(session, slot_type::EDIBLE)?;
        let path = &worn.item.prefab;
        Some(OnBar {
            path: path.clone(),
            def: self.fill_of(path)?,
            asleep: false,
            used_up: Some(worn.item.id),
        })
    }

    /// The waiting claim `key` of the fill of `session`'s player's auto-use item `item`, which it
    /// uses up: one of the item taken, the claim's row and `marks` in one
    /// commit. Returns the claim given beside the own messages of the slot's change, an equip's.
    pub(super) fn use_up(
        &mut self,
        store: &mut Store,
        session: SessionId,
        key: &str,
        item: EntityId,
        marks: &[(&str, &serde_json::Value)],
    ) -> Result<(Gave, Vec<RawMessage>), GiveError> {
        let refused = GiveError::Refused(PurchaseRefusal::NotAllowed);
        let account = self.members.get(&session).ok_or(refused)?.account;
        let now = self.registry.wall_ms(Instant::now());
        let mut row = self.waiting(key, now).ok_or(refused)?;
        row.shown = self.listed(&row).is_some();
        let starter = self.entry.starter_items();
        let commit = |store: &mut Store, filled: &[ItemRow], emptied: &[(u32, u32)]| {
            let rows = std::slice::from_ref(&row);
            let seqs = store
                .claims()
                .add_marked(account, rows, marks, (filled, emptied));
            seqs.map_err(|error| GrantError::World(WorldError::Store(error)))
        };
        let given = (Some(item), &[][..], &[][..], None);
        let used = (self.registry).grant_items_with(store, account, given, &starter, commit);
        let used = used.inspect_err(|error| warn!(%error, "an auto-use item's fill not given"));
        let (change, seqs) = used.map_err(|_| refused)?;
        row.seq = seqs.first().copied().unwrap_or_default();
        let (mine, others): (Vec<_>, _) =
            change.events.into_iter().partition(|out| out.to == session);
        self.route(others, None);
        let own = self.members.get(&session).map(|member| member.entity);
        let looks = own.map(|own| (own.0, self.look_change(own))).into_iter();
        let looks = looks.collect();
        let told = mine
            .iter()
            .flat_map(|out| self.encode(&out.event, session, &looks, None));
        let told = told.flat_map(|(messages, _)| messages).collect();
        let added = self.list_new(store, account, vec![row]);
        Ok((
            Gave {
                update: None,
                added,
                doubled: None,
            },
            told,
        ))
    }

    /// The 0x284 of the item at `path`, when the install holds the claim its fill pays.
    fn fill_of(&self, path: &str) -> Option<TomeDef> {
        let content = self.registry.content();
        let def = content.items.get(path)?.tome.clone()?;
        content.claims.get(&def.reward)?;
        Some(def)
    }

    /// `charge` of tome charge from a cave claim of `session`'s player (G5, `geode::gather`): to
    /// the tome on its bar unless it sleeps, which costs the charge and tells `TomeXPNag`; a full
    /// tome pays its claim (`ApplyLootEffects (false)` first), the charge past its cap kept.
    /// Returns the frame's messages before the claim's own update and the deltas that update
    /// carries (0x66, then the fill's 0x2E8).
    pub(super) fn cave_tome(
        &mut self,
        store: &mut Store,
        session: SessionId,
        charge: u32,
    ) -> (Vec<RawMessage>, Vec<libretrv_entity::Delta>) {
        let (mut before, mut deltas) = (Vec::new(), Vec::new());
        let Some(member) = self.members.get(&session) else {
            return (before, deltas);
        };
        let (account, own) = (member.account, member.entity.0);
        let Some(mut tomes) = member.tomes.clone().map(|tomes| tomes.on(self.tome_week())) else {
            return (before, deltas);
        };
        let Some(bar) = self.tome_on_bar(session).filter(|_| charge > 0) else {
            return (before, deltas);
        };
        if bar.asleep {
            before.push(protocol::tome_nag(own));
            return (before, deltas);
        }
        bar.add(&mut tomes, charge);
        let mut claims = None;
        match bar.filled(&tomes) {
            Some(fill) => {
                let mark = serde_json::to_value(&fill.after).unwrap_or_default();
                let marks = [(TOMES_KEY, &mark)];
                let keys = [fill.claim];
                match self.give_claim(store, account, &keys, Claiming::Items, &marks) {
                    Ok(gave) => {
                        before.push(protocol::tome_filled(own, false));
                        before.extend(gave.update);
                        claims = gave.added;
                        tomes = fill.after;
                    }
                    Err(error) => warn!(?error, "a cave's tome fill not given; it waits"),
                }
            }
            None => {
                let value = serde_json::to_value(&tomes).unwrap_or_default();
                let stored = store.profile().set_extras(account, &[(TOMES_KEY, &value)]);
                if let Err(error) = stored {
                    warn!(%error, "a player's tome bars not stored");
                    return (before, deltas);
                }
            }
        }
        deltas.extend(self.keep_tomes(session, tomes));
        deltas.extend(claims);
        (before, deltas)
    }

    /// Keeps `tomes` as `session`'s player's and returns the 0x66 delta of what changed.
    pub(super) fn keep_tomes(
        &mut self,
        session: SessionId,
        tomes: Tomes,
    ) -> Option<libretrv_entity::Delta> {
        let member = self.members.get_mut(&session)?;
        let before = member.tomes.replace(tomes.clone()).unwrap_or_default();
        protocol::tomes_delta(&before, &tomes)
            .inspect_err(|error| warn!(%error, "a player's tome bars could not be told"))
            .ok()?
    }

    /// An admin's `tome.set` of `account`'s tome bars: `set` applied to them
    /// in this week, stored and told to its player in a world. Returns them, and whether it is in
    /// one.
    pub(crate) fn set_tome(
        &mut self,
        store: &mut Store,
        actor: Actor,
        account: AccountId,
        set: TomeSet,
    ) -> Result<(Tomes, bool), StoreError> {
        let session = self.session_of_account(account);
        let tomes = match session.and_then(|session| self.members.get(&session)) {
            Some(member) => member.tomes.clone().unwrap_or_default(),
            None => self.stored_extra(store, account, TOMES_KEY),
        };
        let mut tomes = tomes.on(self.tome_week());
        tomes.charge = set.charge.unwrap_or(tomes.charge);
        tomes.auto = set.auto.unwrap_or(tomes.auto);
        if set.clear {
            tomes.cooling.clear();
        }
        if set.charge.is_some() || set.auto.is_some() || set.clear {
            let value = serde_json::to_value(&tomes).unwrap_or_default();
            store
                .profile()
                .set_extras(account, &[(TOMES_KEY, &value)])?;
            super::progress::audit_progress(store, actor, "tome.set", account, "");
            let own = session.and_then(|session| Some((session, self.members.get(&session)?)));
            let own = own.map(|(session, member)| (session, member.entity.0));
            if let Some((session, own)) = own
                && let Some(delta) = self.keep_tomes(session, tomes.clone())
            {
                let mut update = UpdateBuilder::new();
                update.push_delta(&delta);
                let update = protocol::entity_update(own, &[update.bytes()]);
                self.deliver_frame(session, vec![update], Delivery::Reliable);
            }
        }
        Ok((tomes, session.is_some()))
    }
}
