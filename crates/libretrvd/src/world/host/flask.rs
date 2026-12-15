//! The flask (`libretrv_world::flask`): its charges are kept between sessions in
//! `profile_meta`'s `extra` under [`FLASK_KEY`], seeded at the join and stored at the leave, which
//! covers a change of world, and the count its bar slot shows goes with each change of its pool
//! (`WorldHost::route`). Each entry's own entity shows the pool in its 0x1CC and the count in its
//! vial's 0x174 f0, as the others' spawn of it does (`WorldHost::player_profile`): the client's
//! 0x174 counts from its holder's pool, so an own entity without it showed 0 after every world
//! change (FACT `FUN_140732ac0`, `FUN_140732a00`). OBSERVED: the count carried across worlds,
//! logins and days (every own entry of the goldens, na's 10 and aw's 16 equal to the last count
//! before it, in both places); a respawn, a class switch and time refill nothing, the Rejuvenation
//! Station does (`WorldHost::world_interaction`).
//!
//! The flask's two emblem slots, slot types 30 and 31, are kept there too ([`Kept::emblems`]),
//! one pair for every class as trvd's players choose every collectable for all classes at once
//! (docs/research/client-crashes.md section 6). The collections window puts an emblem in with
//! 0x22E's `Equip (key, index)` and takes it out with `Unequip (index)`
//! ([`WorldHost::place_emblem`]; FACT `FUN_140197430`, `FUN_1406da3b0`), and an emblem the
//! account newly earns goes into the first empty slot ([`fill_emblems`]; FACT `FUN_140651920`).
//! What the player owns of the pair shows on the bar, counts for power rank and fills 0x22E
//! alike (`crate::world::content::PlayerBuilder::emblems`), and the emblems' worn lists go on
//! as the vial's do.

use libretrv_store::{AccountId, Store};
use libretrv_world::EntityId;
use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

use super::{EquipRefusal, SessionId, WorldHost};
use crate::world::content::EMBLEM_KIND;

/// The key of `profile_meta`'s `extra` under which trvd keeps a player's flask ([`Kept`]).
pub(crate) const FLASK_KEY: &str = "flask";

/// What trvd keeps of a player's flask ([`FLASK_KEY`]), one value for every class as the pool
/// is (FACT, fuel type 3 is kept at a class switch). Each write keeps the field it does not
/// change.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Kept {
    /// Its charges, the pool's whole number at the last leave; `None` before any, and a player
    /// trvd kept none of starts with a full flask (ours).
    #[serde(default)]
    pub(crate) charges: Option<i64>,
    /// The emblems in its two slots, 30 and 31, "" for none.
    #[serde(default)]
    pub(crate) emblems: [String; 2],
}

/// The emblems of `new` (each kind and key) put into the empty slots of `emblems` in order, a
/// slot being empty when it holds none `owned` says the account owns (FACT `FUN_140651920` →
/// `FUN_140650e80`: a newly granted emblem goes into an empty slot); one already in a slot stays
/// there. Whether any went in.
fn fill_emblems(
    emblems: &mut [String; 2],
    new: &[(i64, String)],
    owned: impl Fn(&str) -> bool,
) -> bool {
    let mut filled = false;
    for (_, key) in new.iter().filter(|(kind, _)| *kind == EMBLEM_KIND) {
        if emblems.contains(key) {
            continue;
        }
        let Some(slot) = (emblems.iter_mut()).find(|held| held.is_empty() || !owned(held)) else {
            break;
        };
        slot.clone_from(key);
        filled = true;
    }
    filled
}

impl WorldHost {
    /// The emblems `account` put in its flask, as the store keeps them ([`Kept::emblems`]); none
    /// when the store cannot be read.
    pub(super) fn stored_emblems(&self, store: &mut Store, account: AccountId) -> [String; 2] {
        self.stored_extra::<Kept>(store, account, FLASK_KEY).emblems
    }

    /// `session`'s player put the emblem `key` into the flask's slot `index`, or with `None` took
    /// out what that slot holds (0x22E's `Equip (key, index)` and `Unequip (index)`). Checked as
    /// the authority checks, in order (FACT `FUN_1406d9840`): the index is 0 or 1, the key is an
    /// emblem, the account owns it, and it is in no other slot; a refusal answers nothing. The
    /// pair is stored, then shown as [`WorldHost::choose`] shows a choice; the wear's 0x322
    /// greys the vial for 5 s (FACT `FUN_1406d9c70`; OBSERVED).
    pub(crate) fn place_emblem(
        &mut self,
        store: &mut Store,
        session: SessionId,
        index: i64,
        key: Option<&str>,
    ) -> Result<(), EquipRefusal> {
        let member = self.members.get(&session).ok_or(EquipRefusal::NotInWorld)?;
        let Some(slot) = usize::try_from(index).ok().filter(|slot| *slot < 2) else {
            return Err(EquipRefusal::Unknown);
        };
        let players = self.entry.players();
        if let Some(key) = key
            && (!self.entry.is_collectable(EMBLEM_KIND, key)
                || !players.owns_of(&member.collected, EMBLEM_KIND, key)
                || member.emblems[1 - slot] == key)
        {
            return Err(EquipRefusal::Unknown);
        }
        let key = key.unwrap_or_default();
        if member.emblems[slot] == key {
            return Ok(());
        }
        let (account, mut emblems) = (member.account, member.emblems.clone());
        emblems[slot] = key.to_owned();
        self.keep_emblems(store, account, &emblems)?;
        self.put_emblems(store, session, emblems);
        // An emblem put in binds the flask's slot type (`golden_thread`).
        if !key.is_empty() {
            let slot_type = crate::world::content::EMBLEM_SLOT_TYPES[slot];
            let slot_type = i64::try_from(slot_type).unwrap_or(-1);
            self.slots_bound(session, &[(slot_type, 0)]);
        }
        debug!(account = %account, slot, on = !key.is_empty(), "an emblem placed");
        Ok(())
    }

    /// A puppet's choice of the emblem `key` (`on`) or its removal: into the flask's first empty
    /// slot, else the first, as the collections window picks (FACT `FUN_140197030`), or out of
    /// the slot holding it ([`WorldHost::place_emblem`]).
    pub(crate) fn choose_emblem(
        &mut self,
        store: &mut Store,
        session: SessionId,
        key: &str,
        on: bool,
    ) -> Result<(), EquipRefusal> {
        let member = self.members.get(&session).ok_or(EquipRefusal::NotInWorld)?;
        let players = self.entry.players();
        let owned = |held: &str| players.owns_of(&member.collected, EMBLEM_KIND, held);
        let (index, key) = if on {
            let empty = member.emblems.iter().position(|held| !owned(held));
            (empty.unwrap_or(0), Some(key))
        } else {
            match member.emblems.iter().position(|held| held == key) {
                Some(index) => (index, None),
                None => return Ok(()),
            }
        };
        self.place_emblem(store, session, index as i64, key)
    }

    /// The emblems of `new` that `session`'s player's account just earned go into its flask's
    /// empty slots ([`fill_emblems`]), kept, before its change is shown; whether any went in, for
    /// the caller to wear them ([`WorldHost::show_unlocked`]).
    pub(super) fn fill_flask(
        &mut self,
        store: &mut Store,
        session: SessionId,
        new: &[(i64, String)],
    ) -> bool {
        let Some(member) = self.members.get(&session) else {
            return false;
        };
        let players = self.entry.players();
        let mut emblems = member.emblems.clone();
        let owned = |held: &str| players.owns_of(&member.collected, EMBLEM_KIND, held);
        let account = member.account;
        if !fill_emblems(&mut emblems, new, owned)
            || self.keep_emblems(store, account, &emblems).is_err()
        {
            return false;
        }
        if let Some(member) = self.members.get_mut(&session) {
            member.emblems = emblems;
        }
        true
    }

    /// [`WorldHost::fill_flask`] for `account`, whose player is in no world: the store's pair
    /// alone, nothing sent.
    pub(super) fn fill_stored_flask(
        &self,
        store: &mut Store,
        account: AccountId,
        new: &[(i64, String)],
    ) {
        let collected = self.stored_collected(store, account);
        let players = self.entry.players();
        let mut emblems = self.stored_emblems(store, account);
        let owned = |held: &str| players.owns_of(&collected, EMBLEM_KIND, held);
        if fill_emblems(&mut emblems, new, owned)
            && self.keep_emblems(store, account, &emblems).is_ok()
        {
            info!(account = %account, "an emblem earned went into the flask");
        }
    }

    /// Stores `emblems` as `account`'s flask pair, its charges as they were; refused, writing
    /// nothing, when the store's flask does not read.
    fn keep_emblems(
        &self,
        store: &mut Store,
        account: AccountId,
        emblems: &[String; 2],
    ) -> Result<(), EquipRefusal> {
        let Some(mut kept) = self.read_extra::<Kept>(store, account, FLASK_KEY) else {
            warn!("a player's flask did not read; its emblems are not changed");
            return Err(EquipRefusal::FlaskUnread);
        };
        kept.emblems.clone_from(emblems);
        self.store_extra(store, account, FLASK_KEY, &kept)?;
        Ok(())
    }

    /// `session`'s player's flask holds `emblems` now: its own entity and the others' view of it
    /// change in place ([`WorldHost::send_changes`]), each slot whose emblem changed under a fresh
    /// id, then its stats ([`WorldHost::regrant`]) and what it wears ([`WorldHost::rewear`]).
    fn put_emblems(&mut self, store: &mut Store, session: SessionId, emblems: [String; 2]) {
        let Some(entity) = self.members.get(&session).map(|member| member.entity) else {
            return;
        };
        let Some(before) = self.player_profile(store, session) else {
            return;
        };
        let before_ids = self.own_ids(entity);
        if let Some(member) = self.members.get_mut(&session) {
            member.emblems = emblems;
        }
        let Some(after) = self.player_profile(store, session) else {
            return;
        };
        self.renew(session, self.entry.renewed_roles(&before, &after));
        self.send_changes(session, &before, &before_ids, &after);
        self.regrant(store, session);
        self.rewear(session);
    }

    /// At the join of `session`'s player, before the others are shown it: the pools its bar's
    /// flask draws on, from what was kept ([`libretrv_world::Registry::seed_charges`]).
    pub(super) fn seed_flask(&mut self, store: &mut Store, session: SessionId) {
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return;
        };
        let kept: Kept = self.stored_extra(store, account, FLASK_KEY);
        let bar = self.bar(session);
        self.registry.seed_charges(session, &bar, kept.charges);
    }

    /// At the leave of `session`'s player: its flask's charges kept, when it holds a flask's pool
    /// ([`libretrv_world::Registry::kept_charges`]), the emblems as they were; nothing is written when
    /// the store did not read.
    pub(super) fn keep_flask(&self, store: &mut Store, session: SessionId) {
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return;
        };
        let Some(charges) = self.registry.kept_charges(session) else {
            return;
        };
        let Some(mut kept) = self.read_extra::<Kept>(store, account, FLASK_KEY) else {
            warn!("a player's flask did not read; its charges are not kept");
            return;
        };
        kept.charges = Some(charges);
        if let Err(error) = self.store_extra(store, account, FLASK_KEY, &kept) {
            warn!(%error, "a player's flask charges were not stored");
        }
    }

    /// 0x194's in-place change of the count each flask of `holder`'s bar shows that a pool of
    /// `kinds` feeds ([`crate::world::content::PlayerBuilder::charges_patch`]), as the others and
    /// the owner see the player; `None` for none.
    pub(super) fn charges_patch(&self, holder: u64, kinds: &[u32]) -> Option<Vec<u8>> {
        if !self.entry.players().feeds_charges(kinds) {
            return None;
        }
        let view = self.view_of(EntityId(holder))?;
        let class = self.classes.wire(view.class)?;
        let profile = self.shown_profile(&view, class);
        let patch = self.entry.players().charges_patch(&profile, kinds);
        patch
            .inspect_err(|error| debug!(%error, "a flask's count was not built"))
            .ok()
            .flatten()
    }
}
