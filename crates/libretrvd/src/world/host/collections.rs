//! An account's collections: what it owns, what it chose for its bar, and what that adds to its
//! stats and power rank.
//!
//! An account owns a collectable when the game gives it every player (the install's
//! `collections/unlocks` defaults, with the default mount and magrider), when it is a level skin of
//! a class it owns at that level, when it earned it (a `collections` row of the kind's admin name,
//! which survives restarts), or when an admin turned its all-collections test switch on
//! ([`COLLECTIONS_ALL_KEY`], `account.collections`), which owns every collectable but the recipes
//! and the badges play earns and writes no row ([`crate::world::content::PlayerBuilder::owns`],
//! [`WorldHost::switch_collections`]). `collection.grant` writes rows, with what each collectable
//! brings (the unlocks' child rules), and `collection.remove` deletes them; a default cannot be
//! removed. Play writes them the same way ([`WorldHost::collect`]): an unlocker or a stash used, a
//! craft, a claim, a store product and the Loot Collector's styles. A class's level skin writes no
//! row; a class that first reaches it in play pays its mastery ([`WorldHost::class_mastery`]). What
//! it owns makes its collection bonuses (`libretrv_world::stats::Source::Bonuses`, each collectable's
//! 0x2E2 with no special case, FACT `FUN_14064dfe0`); the collectables on its bar their own
//! modifiers and power rank under their slot types' names (`Source::Chosen`, gear-items.md section
//! 6.1). A change goes the way every other does: 0x1BC and the bar in place
//! ([`crate::world::content::HubEntry::changes`]), the stats and power rank through libretrv-world
//! ([`libretrv_world::Registry::set_granted`]). Removing the collectable that stands on the bar clears
//! its kind's choice, so its bar slot empties in place, and a slot whose collectable changes takes
//! a fresh id; the kind of a conveyance its player rides keeps what it shows until the ride ends
//! (docs/research/client-crashes.md).
//!
//! The badges with a group and rank are owned only as the store's [`libretrv_store::BADGE_COLLECTION`]
//! rows, which a tier's claim and an admin's change add and
//! delete (`super::badges`).
//!
//! The first start after store migration 18 ([`MIGRATION_MARKER`]) replays what the rewards
//! already paid gave each account (its claims, its badge tiers paid, its mastery rewards paid),
//! since those once paid no collectable, and turns the switch on for the accounts of
//! `admin.chat_accounts`, the admin's own test accounts ([`WorldHost::settle_collections`]). Each
//! start gives every account that owns a store costume the styles its products list with it that
//! the account lacks ([`WorldHost::settle_costume_pieces`]).
//!
//! A player's favourites, the collectables it starred (`SetFavorite`) and reordered
//! (`SwapFavoritePositions`), are kept per kind by position ([`FAVORITES_KEY`],
//! [`crate::world::content::Favorites`]) and shown in each kind object's f2; a change answers
//! with the kind's f2 whole, and a swap of a key that is no favourite with `OnSwapFavoriteFail`
//! (FACT, `FUN_140651020`). The client waits for the answer (FACT).
//!
//! The geode companions (kind 16) and the mementos (kind 18) are owned like the fish: by rows,
//! keyed as their collection tables list them (`collection_geodecompanion`, `collection_memento`;
//! FACT). A memento comes from its unlocker or its craft; a companion joins once its item reaches
//! the player's bags (FACT `$Collections_Category_GeodeCompanion_Description`, "Unlocked when you
//! obtain a companion from Geode"; [`WorldHost::collect_companions`]), and pays its Geode mastery.
//!
//! A player's ally looks (`EquipPetAppearance (key)`, `EquipGeodeCompanionAppearance (key)` and
//! their unequips on 0x1B6, which the collections window sends for an owned pet or companion,
//! FACT `FUN_140195120`) are kept per class ([`ALLY_LOOKS_KEY`]) and shown in 0x1B6 f1 and f2 of
//! the active class's element, to the player and the others ([`WorldHost::ally_look`]). The pet
//! look puts its pet's NPC beside the player in place of the ally on its bar's, which keeps its
//! stats and effects (ours: no capture shows the official ally); a look with no ally on the bar
//! shows nothing. Its Recently Acquired (0x1BC f20: each collectable earned, recipes aside) and
//! Recently Equipped (f19: each `Equip` of the bar) lists are kept ([`RECENT_KEY`],
//! [`crate::world::content::RecentLists`]).
//!
//! Recipes are kind 1: every player knows those that need no unlocking, which the builder lists,
//! and those it unlocked are the store's [`RECIPE_COLLECTION`] rows, which an admin's
//! `collection.grant` and `collection.remove` of kind recipe add and delete. A player in a world
//! gets its list whole at once, in 0x1BC field 1, which goes only when its recipes change.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use libretrv_admin::CollectionKindName;
use libretrv_content::tables::{Modifier, collection_type, item_type};
use libretrv_store::{AccountId, Actor, MarkerWork, RECIPE_COLLECTION};
use libretrv_store::{Store, StoreError};
use libretrv_world::new_start;
use libretrv_world::stats::Granted;
use libretrv_world::{Outgoing, SessionId, WorldError};
use tracing::{debug, error, info, warn};

use super::badges::BADGES_KEY;
use super::progress::MASTERY_PAID_KEY;
use super::{COLLECTIONS_KEY, Delivery, EquipRefusal, Member, WorldHost};
use crate::admin::audit;
use crate::protocol;
use crate::world::content::{AllyLook, Collected, Favorites, HubEntry, PlayerProfile};

/// The key of `profile_meta`'s `extra` under which trvd keeps an account's favourites
/// ([`crate::world::content::Favorites`]).
pub(crate) const FAVORITES_KEY: &str = "favorites";

/// The key of `profile_meta`'s `extra` under which trvd keeps an account's all-collections
/// switch (module docs): `true` on, absent or `false` off.
pub(crate) const COLLECTIONS_ALL_KEY: &str = "collections_all";

/// The key of `profile_meta`'s `extra` under which trvd keeps a player's ally looks, by class
/// wire number ([`crate::world::content::AllyLook`]).
pub(crate) const ALLY_LOOKS_KEY: &str = "ally_looks";

/// The key of `profile_meta`'s `extra` under which trvd keeps a player's recent lists
/// ([`crate::world::content::RecentLists`]).
pub(crate) const RECENT_KEY: &str = "recent";

/// Which of its ally's looks a player sets (module docs): 0x1B6 f1 or f2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AllyLookKind {
    /// The pet look (`EquipPetAppearance`), of a pet (kind 3).
    Pet,
    /// The geode companion look (`EquipGeodeCompanionAppearance`), of a companion (kind 16).
    Companion,
}

impl AllyLookKind {
    /// The `KCollectionType` of its looks.
    fn kind(self) -> i64 {
        match self {
            Self::Pet => collection_type::PET,
            Self::Companion => collection_type::GEODE_COMPANION,
        }
    }
}

/// The marker store migration 18 leaves for trvd's next start (module docs).
pub(crate) const MIGRATION_MARKER: &str = "migration18_collections_earned";

/// The audit action of a change of the all-collections switch.
pub(crate) const SWITCH_ACTION: &str = "account.collections";

/// What an admin's change of an account's collections did ([`WorldHost::change_collections`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CollectionsChanged {
    pub(crate) changed: Vec<String>,
    /// Whether the account's player was in a world and saw the change at once.
    pub(crate) online: bool,
    /// Its power rank after the change, for a player in a world.
    pub(crate) power_rank: Option<i64>,
    /// Its Light after the change, for a player in a world.
    pub(crate) light: Option<i64>,
}

/// An account's collections ([`WorldHost::collections_of`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CollectionsHeld {
    /// Whether its all-collections switch is on.
    pub(crate) all: bool,
    /// Per `KCollectionType` of the bar, the badges, the auras, the styles, the costumes and
    /// the secondary skins, in order: what it holds of the kind.
    pub(crate) kinds: Vec<KindHeld>,
    /// Whether the account's player is in a world.
    pub(crate) online: bool,
    /// Its power rank, for a player in a world.
    pub(crate) power_rank: Option<i64>,
    /// Its Light, for a player in a world.
    pub(crate) light: Option<i64>,
}

/// What an account holds of one kind ([`CollectionsHeld`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct KindHeld {
    /// The `KCollectionType`.
    pub(crate) kind: i64,
    /// How many of the kind it owns, the switch's included.
    pub(crate) owned: usize,
    /// How many the kind has.
    pub(crate) total: usize,
    /// Those it owns without the switch, in the builder's order, each with whether the game
    /// gives it (a default or a class's level skin) rather than a row.
    pub(crate) earned: Vec<(String, bool)>,
}

/// What an account knows of the recipes ([`WorldHost::recipes_of`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RecipesHeld {
    /// How many it knows: those every player knows and those it unlocked.
    pub(crate) known: usize,
    /// How many the registry holds.
    pub(crate) total: usize,
    /// Those it unlocked, as the registry spells them.
    pub(crate) unlocked: Vec<String>,
}

/// The audit action of a grant of collectables (an admin's `collection.grant`).
pub(crate) const GRANT_ACTION: &str = "collection.grant";

/// Audits an admin's change of `account`'s collections, `note` saying how many of what.
fn audit_change(store: &mut Store, actor: Actor, account: AccountId, grant: bool, note: &str) {
    let action = if grant {
        GRANT_ACTION
    } else {
        "collection.remove"
    };
    let target = format!("account:{}", account.0);
    if let Err(error) = audit(store, actor, action, &target, note) {
        error!(%error, action, "the audit row of a collection change could not be written");
    }
}

/// The slot type of an ally on the bar (FACT, the install's allies' 0x82 field 0).
const ALLY_SLOT_TYPE: usize = 11;

/// An NPC prefab as the ally's 0x9A names it, below `prefabs/` without the extension, as a
/// spawn's asset path names it.
fn npc_prefab(named: &str) -> String {
    let named = named.strip_prefix("prefabs/").unwrap_or(named);
    named
        .strip_suffix(".prefab")
        .or_else(|| named.strip_suffix(".binfab"))
        .unwrap_or(named)
        .to_owned()
}

/// The modifiers of the collection bonuses of what `profile`'s player owns: those of each
/// collectable it owns that carries one ([`libretrv_world::stats::collection_modifiers`]) and of
/// each badge with a bonus, the Dragon Ascension tops ([`libretrv_world::stats::badge_modifiers`]),
/// in the builder's order.
pub(super) fn collection_bonuses(
    entry: &HubEntry,
    content: &libretrv_world::WorldContent,
    profile: &PlayerProfile,
) -> Vec<Modifier> {
    use libretrv_world::stats::{badge_modifiers, collection_modifiers};
    let ranks = &content.power_ranks;
    let owned = entry.players().owned(profile);
    owned
        .filter_map(|path| content.items.get(path))
        .flat_map(|def| {
            let bonus = def
                .collection_bonus
                .as_ref()
                .filter(|bonus| !bonus.is_empty());
            let bonus = bonus.map(|bonus| collection_modifiers(bonus, ranks));
            let badge = def
                .badge_bonus
                .as_ref()
                .map(|bonus| badge_modifiers(bonus, ranks));
            bonus.into_iter().chain(badge).flatten()
        })
        .collect()
}

/// The modifiers of the collectables `profile` has on its bar ([`Granted::Chosen`]).
pub(super) fn chosen_bonuses(
    entry: &HubEntry,
    content: &libretrv_world::WorldContent,
    profile: &PlayerProfile,
) -> Vec<Modifier> {
    entry
        .players()
        .chosen_on_bar(profile)
        .into_iter()
        .filter_map(|(path, slot_type)| {
            let def = content.items.get(path)?;
            Some(libretrv_world::stats::chosen_modifiers(
                def,
                &content.power_ranks,
                i64::try_from(slot_type).ok()?,
            ))
        })
        .flatten()
        .collect()
}

impl WorldHost {
    /// `session`'s player starred (`on`) or unstarred the collectable `key` of kind `kind` in its
    /// collections window (`SetFavorite (int kind, string key, bool)`, `crate::world::game`), as
    /// [`Favorites::star`] changes them; the store keeps them and its client gets the kind's f2.
    /// A star of a key the window does not list is refused; one that changes nothing answers
    /// nothing.
    pub(crate) fn set_favorite(
        &mut self,
        store: &mut Store,
        session: SessionId,
        (kind, key): (i64, &str),
        on: bool,
    ) -> Result<(), EquipRefusal> {
        let member = self.members.get(&session).ok_or(EquipRefusal::NotInWorld)?;
        if on && !self.entry.players().lists(kind, key) {
            return Err(EquipRefusal::Unknown);
        }
        let mut favorites = member.favorites.clone();
        if !favorites.star(kind, key, on) {
            return Ok(());
        }
        self.keep_favorites(store, session, kind, favorites)
    }

    /// `session`'s player moved its favourite `a` of kind `kind` to `b`'s place in its
    /// collections window, and `b` to `a`'s (`SwapFavoritePositions (int kind, string a, string
    /// b)`, `crate::world::game`): kept and answered as [`WorldHost::set_favorite`]; when either
    /// is no favourite, nothing changes and its client gets `OnSwapFavoriteFail (int kind)`
    /// (FACT, `FUN_140651020`, `FUN_1406511a0`).
    pub(crate) fn swap_favorites(
        &mut self,
        store: &mut Store,
        session: SessionId,
        kind: i64,
        (a, b): (&str, &str),
    ) -> Result<(), EquipRefusal> {
        let member = self.members.get(&session).ok_or(EquipRefusal::NotInWorld)?;
        let mut favorites = member.favorites.clone();
        if !favorites.swap(kind, a, b) {
            let failed = protocol::swap_favorite_failed(member.entity.0, kind);
            self.deliver_frame(session, vec![failed], Delivery::Reliable);
            return Ok(());
        }
        self.keep_favorites(store, session, kind, favorites)
    }

    /// `session`'s player's favourites become `favorites`, changed in kind `kind`: stored, held,
    /// and its kind object's f2 sent whole to its own client, a map the client clears first
    /// (FACT, the map reader's ops; ours the form, which no capture shows).
    fn keep_favorites(
        &mut self,
        store: &mut Store,
        session: SessionId,
        kind: i64,
        favorites: Favorites,
    ) -> Result<(), EquipRefusal> {
        let member = self.members.get(&session).ok_or(EquipRefusal::NotInWorld)?;
        let (account, entity) = (member.account, member.entity);
        self.store_extra(store, account, FAVORITES_KEY, &favorites)?;
        let update = protocol::favorites_update(entity.0, kind, &favorites.of(kind));
        if let Some(member) = self.members.get_mut(&session) {
            member.favorites = favorites;
        }
        match update {
            Ok(update) => self.deliver_frame(session, vec![update], Delivery::Reliable),
            Err(error) => error!(%error, kind, "the favourites' answer could not be built"),
        }
        Ok(())
    }

    /// Whether `account` begins in the tutorial (`world.tutorial`): it is on the new-account
    /// start ([`new_start`]) and new accounts begin there. It goes without what the tutorial
    /// gives, trvd's stand-ins ([`Collected::no_stand_ins`]), until play gives it.
    pub(super) fn begins_in_tutorial(&self, store: &mut Store, account: AccountId) -> bool {
        if !self.entry.new_start().is_some_and(|start| start.tutorial) {
            return false;
        }
        new_start::is_new_start(store, account)
            .inspect_err(|error| warn!(%error, "a player's start did not read"))
            .unwrap_or_default()
    }

    /// What `account` earned of the collectables and its all-collections switch (module docs):
    /// its rows of every kind but recipes and classes, each as the builder spells it, and whether
    /// it goes without the stand-ins ([`WorldHost::begins_in_tutorial`]).
    pub(super) fn stored_collected(&self, store: &mut Store, account: AccountId) -> Collected {
        let players = self.entry.players();
        let rows = store.profile().collection_rows(account);
        let rows = rows.inspect_err(|error| warn!(%error, "a player's collectables not read"));
        let mut collected = Collected {
            all: self.stored_extra(store, account, COLLECTIONS_ALL_KEY),
            no_stand_ins: self.begins_in_tutorial(store, account),
            keys: BTreeMap::new(),
        };
        for (kind, key) in rows.unwrap_or_default() {
            let kind = kind
                .parse::<CollectionKindName>()
                .map(CollectionKindName::kind);
            let kind = kind.ok().filter(|kind| *kind != collection_type::RECIPE);
            if let Some(kind) = kind
                && let Some(key) = players.collectable_key(kind, &key)
            {
                collected.insert(kind, key);
            }
        }
        collected
    }

    /// Turns `account`'s all-collections switch on (`all`) or off, as an admin does
    /// (`account.collections`; module docs): stored, audited, and shown at once to its player in
    /// a world ([`WorldHost::show_collections`]); its rows stay as they are. Returns whether its
    /// player was in a world, and its power rank and Light then.
    ///
    /// # Errors
    ///
    /// [`StoreError`] when the store refuses the write; nothing changed then.
    pub(crate) fn switch_collections(
        &mut self,
        store: &mut Store,
        actor: Actor,
        account: AccountId,
        all: bool,
    ) -> Result<(bool, Option<i64>, Option<i64>), StoreError> {
        let before: bool = self.stored_extra(store, account, COLLECTIONS_ALL_KEY);
        self.store_extra(store, account, COLLECTIONS_ALL_KEY, &all)?;
        let mode = |all: bool| if all { "all" } else { "earned" };
        let note = format!("{} to {}", mode(before), mode(all));
        let target = format!("account:{}", account.0);
        if let Err(error) = audit(store, actor, SWITCH_ACTION, &target, &note) {
            error!(%error, "the audit row of a collections switch could not be written");
        }
        let session = self.session_of_account(account);
        let Some(session) = session.filter(|s| self.registry.world_of(*s).is_some()) else {
            if let Some(member) = session.and_then(|s| self.members.get_mut(&s)) {
                member.collected.all = all;
            }
            return Ok((false, None, None));
        };
        let collected = self.stored_collected(store, account);
        self.show_collections(store, session, collected, &[]);
        Ok((
            true,
            self.registry.power_rank(session),
            self.registry.light(session),
        ))
    }

    /// The collectables an admin's change names among what the builder may give, each with its
    /// `KCollectionType`: one key (`kind` its kind, else the one the builder finds it of), or
    /// with `kind` alone every collectable of that kind, the defaults left out of a
    /// removal. Refused, with why, for a key or kind the builder does not have, and for removing a
    /// default, which the game gives every player back (FACT, `0x140651ef0`).
    pub(crate) fn collectables_named(
        &self,
        key: Option<&str>,
        kind: Option<i64>,
        grant: bool,
    ) -> Result<Vec<(i64, String)>, String> {
        let players = self.entry.players();
        let unknown = || "trvd gives no such collectable, or none of that kind".to_owned();
        let found: Vec<(i64, String)> = match (key, kind) {
            (Some(key), kind) => {
                let kind = kind.or_else(|| players.kind_of(key)).ok_or_else(unknown)?;
                let key = players.collectable_key(kind, key).ok_or_else(unknown)?;
                if !grant && players.is_default(kind, key) {
                    return Err(format!(
                        "every player owns {key}: the game gives it to every player"
                    ));
                }
                vec![(kind, key.to_owned())]
            }
            (None, Some(kind)) => (players.collectables_of(kind).into_iter())
                .filter(|key| grant || !players.is_default(kind, key))
                .map(|key| (kind, key.to_owned()))
                .collect(),
            (None, None) => Vec::new(),
        };
        (!found.is_empty()).then_some(found).ok_or_else(unknown)
    }

    /// Gives `account` the collectables of `given` (each `KCollectionType` and key) it has not
    /// earned, with what each brings, as its rows (module docs): the one grant of play and of an
    /// admin. Returns the new ones as the builder spells them, for the caller to show and, for
    /// play, to pay their mastery ([`WorldHost::show_unlocked`]).
    ///
    /// # Errors
    ///
    /// [`StoreError`] when the store refuses a write; the rows written before it stay.
    pub(super) fn collect<'a>(
        &self,
        store: &mut Store,
        account: AccountId,
        given: impl IntoIterator<Item = (i64, &'a str)>,
    ) -> Result<Vec<(i64, String)>, StoreError> {
        let mut new = Vec::new();
        for (kind, key, name) in self.collectable_rows(store, account, given) {
            if store
                .profile()
                .grant_collection_local(account, name.as_str(), &key)?
            {
                new.push((kind, key));
            }
        }
        Ok(new)
    }

    /// The rows [`WorldHost::collect`] writes for `given`: each collectable `account` has not
    /// earned, with what each brings, its `KCollectionType`, key and kind's name.
    pub(super) fn collectable_rows<'a>(
        &self,
        store: &mut Store,
        account: AccountId,
        given: impl IntoIterator<Item = (i64, &'a str)>,
    ) -> Vec<(i64, String, CollectionKindName)> {
        // What its account owns already, a stand-in among it, is no grant
        // (`PlayerBuilder::is_stand_in`).
        let earned = self.stored_collected(store, account);
        let players = self.entry.players();
        let rows = players.collectables_given(given).into_iter();
        let rows = rows.filter(|(kind, key)| !players.earned_of(&earned, *kind, key));
        rows.filter_map(|(kind, key)| Some((kind, key, CollectionKindName::of(kind)?)))
            .collect()
    }

    /// Gives `account` the collectables `keys` (`grant`), with what they bring, as rows
    /// ([`WorldHost::collect`]), or takes their rows away, as an admin does (`collection.grant`,
    /// `collection.remove`; module docs), shown at once and audited.
    ///
    /// # Errors
    ///
    /// [`StoreError`] when the store refuses a write; the rows written before it stay.
    pub(crate) fn change_collections(
        &mut self,
        store: &mut Store,
        actor: Actor,
        account: AccountId,
        keys: &[(i64, String)],
        grant: bool,
    ) -> Result<CollectionsChanged, StoreError> {
        let changed = if grant {
            let given = keys.iter().map(|(kind, key)| (*kind, key.as_str()));
            self.collect(store, account, given)?
        } else {
            let mut taken = Vec::new();
            for (kind, key) in keys {
                let Some(name) = CollectionKindName::of(*kind) else {
                    continue;
                };
                if store
                    .profile()
                    .remove_collection_local(account, name.as_str(), key)?
                {
                    taken.push((*kind, key.clone()));
                }
            }
            taken
        };
        let session = self.session_of_account(account);
        let keys: Vec<String> = changed.iter().map(|(_, key)| key.clone()).collect();
        if !changed.is_empty() {
            let note = format!("{} collectable(s)", changed.len());
            audit_change(store, actor, account, grant, &note);
            debug!(account = %account, changed = changed.len(), grant, "collections changed");
        }
        if grant && session.is_none() {
            self.fill_stored_flask(store, account, &changed);
        }
        let Some(session) = session.filter(|_| !changed.is_empty()) else {
            return Ok(CollectionsChanged {
                changed: keys,
                online: session.is_some(),
                power_rank: session.and_then(|s| self.registry.power_rank(s)),
                light: session.and_then(|s| self.registry.light(s)),
            });
        };
        if grant {
            // An admin's grant pays no mastery.
            self.show_collected(store, session, &changed, false);
        } else {
            // A collectable taken away from the bar clears its kind's choice: the slot empties.
            // The flask's emblems are shown as owned alone, their pair kept (`flask`).
            let mut cleared = Vec::new();
            if let Some(profile) = self.player_profile(store, session) {
                let players = self.entry.players();
                for (path, _) in players.chosen_on_bar(&profile) {
                    if keys.iter().any(|key| key == path)
                        && let Some(kind) = players.kind_of(path)
                        && kind != crate::world::content::EMBLEM_KIND
                    {
                        cleared.push(kind);
                    }
                }
            }
            if !cleared.is_empty() {
                let mut chosen: BTreeMap<String, String> =
                    self.stored_extra(store, account, COLLECTIONS_KEY);
                for kind in &cleared {
                    chosen.insert(kind.to_string(), String::new());
                }
                self.store_extra(store, account, COLLECTIONS_KEY, &chosen)?;
            }
            let collected = self.stored_collected(store, account);
            self.show_collections(store, session, collected, &cleared);
        }
        Ok(CollectionsChanged {
            changed: keys,
            online: true,
            power_rank: self.registry.power_rank(session),
            light: self.registry.light(session),
        })
    }

    /// Shows `session`'s player the collectables `new` it just earned, in `play` paying their
    /// mastery ([`WorldHost::show_unlocked`]); nothing for none.
    pub(super) fn show_collected(
        &mut self,
        store: &mut Store,
        session: SessionId,
        new: &[(i64, String)],
        play: bool,
    ) {
        let Some(entity) = self.members.get(&session).map(|member| member.entity) else {
            return;
        };
        let Some(before) = self
            .player_profile(store, session)
            .filter(|_| !new.is_empty())
        else {
            return;
        };
        let ids = self.own_ids(entity);
        self.show_unlocked(store, session, (&before, &ids), (&[], new), play);
    }

    /// `session`'s player's account now holds `collected`, and the kinds of `cleared` have
    /// nothing chosen: its collections and bar change in place for it and the others
    /// ([`WorldHost::show_change`]), then its stats ([`WorldHost::regrant`]), what it wears
    /// ([`WorldHost::rewear`]: a vial or an emblem taken away stops working) and its ally.
    pub(super) fn show_collections(
        &mut self,
        store: &mut Store,
        session: SessionId,
        collected: Collected,
        cleared: &[i64],
    ) {
        self.show_change(store, session, |member| {
            member.collected = collected;
            for kind in cleared {
                member.selected.insert(*kind, String::new());
            }
        });
        self.regrant(store, session);
        self.rewear(session);
        self.sync_ally(store, session);
    }

    /// `session`'s player as `change` leaves its member: its own entity and the others' view of
    /// it change in place ([`HubEntry::changes`]), each bar slot whose item changed under a fresh
    /// id, so that the client never takes a new prefab under an old one
    /// (docs/research/client-crashes.md).
    fn show_change(
        &mut self,
        store: &mut Store,
        session: SessionId,
        change: impl FnOnce(&mut Member),
    ) {
        let Some(entity) = self.members.get(&session).map(|member| member.entity) else {
            return;
        };
        let Some(before) = self.player_profile(store, session) else {
            return;
        };
        let ids = self.own_ids(entity);
        if let Some(member) = self.members.get_mut(&session) {
            change(member);
        }
        let Some(after) = self.player_profile(store, session) else {
            return;
        };
        self.renew(session, self.entry.renewed_roles(&before, &after));
        self.send_changes(session, &before, &ids, &after);
    }

    /// The recipes `account` unlocked, as the store keeps them ([`RECIPE_COLLECTION`] rows), each
    /// as the registry spells it; a row of a recipe the registry lacks, or of one every player
    /// knows, is left out.
    pub(super) fn stored_recipes(&self, store: &mut Store, account: AccountId) -> BTreeSet<String> {
        let book = &self.registry.content().recipes;
        match store.profile().collection_keys(account, RECIPE_COLLECTION) {
            Ok(keys) => keys
                .iter()
                .filter_map(|key| book.get(key))
                .filter(|recipe| recipe.needs_unlock)
                .map(|recipe| recipe.id.clone())
                .collect(),
            Err(error) => {
                warn!(account = %account, %error, "the unlocked recipes could not be read");
                BTreeSet::new()
            }
        }
    }

    /// The recipes an admin's change names: the one `prefab` names (`recipes/<id>`, case
    /// ignored), or every one that needs unlocking, as the registry spells them. Refused, with
    /// why, for a recipe the registry lacks and for one every player knows, which the official
    /// authority gives every player back (FACT, `FUN_1407599d0`).
    pub(crate) fn recipes_named(&self, prefab: Option<&str>) -> Result<Vec<String>, String> {
        let book = &self.registry.content().recipes;
        let Some(prefab) = prefab else {
            let ids: Vec<String> = book
                .iter()
                .filter(|recipe| recipe.needs_unlock)
                .map(|recipe| recipe.id.clone())
                .collect();
            return (!ids.is_empty())
                .then_some(ids)
                .ok_or_else(|| "the install has no recipe to unlock".to_owned());
        };
        let recipe = prefab
            .strip_prefix("recipes/")
            .and_then(|id| book.get(id))
            .ok_or_else(|| format!("{prefab} is no recipe of the install"))?;
        if !recipe.needs_unlock {
            return Err(format!(
                "every player knows {}: it needs no unlocking",
                recipe.id
            ));
        }
        Ok(vec![recipe.id.clone()])
    }

    /// Unlocks the recipes `keys` for `account` (`grant`) or locks them again, as an admin does
    /// (module docs), stored, shown at once and audited.
    ///
    /// # Errors
    ///
    /// [`StoreError`] when the store refuses a write; the rows written before it stay.
    pub(crate) fn change_recipes(
        &mut self,
        store: &mut Store,
        actor: Actor,
        account: AccountId,
        keys: &[String],
        grant: bool,
    ) -> Result<CollectionsChanged, StoreError> {
        let mut changed = Vec::new();
        for key in keys {
            let mut profile = store.profile();
            let done = if grant {
                profile.grant_collection_local(account, RECIPE_COLLECTION, key)?
            } else {
                profile.remove_collection_local(account, RECIPE_COLLECTION, key)?
            };
            if done {
                changed.push(key.clone());
            }
        }
        let session = self.session_of_account(account);
        if !changed.is_empty() {
            let note = format!("{} recipe(s)", changed.len());
            audit_change(store, actor, account, grant, &note);
            if let Some(session) = session {
                let recipes = self.stored_recipes(store, account);
                self.show_change(store, session, |member| member.recipes = recipes);
            }
            debug!(account = %account, changed = changed.len(), grant, "recipes changed");
        }
        Ok(CollectionsChanged {
            changed,
            online: session.is_some(),
            power_rank: session.and_then(|s| self.registry.power_rank(s)),
            light: session.and_then(|s| self.registry.light(s)),
        })
    }

    pub(crate) fn recipes_of(&self, store: &mut Store, account: AccountId) -> RecipesHeld {
        let book = &self.registry.content().recipes;
        let unlocked: Vec<String> = self.stored_recipes(store, account).into_iter().collect();
        RecipesHeld {
            known: book.defaults().len() + unlocked.len(),
            total: book.len(),
            unlocked,
        }
    }

    /// Brings `session`'s player's ally in line with the ally on its bar
    /// ([`libretrv_world::Registry::set_ally`]): the NPC prefab its 0x9A names (FACT, the install)
    /// comes beside it.
    pub(super) fn sync_ally(&mut self, store: &mut Store, session: SessionId) {
        let events = self.ally_events(store, session);
        self.route(events, None);
    }

    /// The events of [`WorldHost::sync_ally`], for the caller to route.
    pub(super) fn ally_events(&mut self, store: &mut Store, session: SessionId) -> Vec<Outgoing> {
        let Some(profile) = self.player_profile(store, session) else {
            return Vec::new();
        };
        let content = std::sync::Arc::clone(self.registry.content());
        let players = self.entry.players();
        let mut chosen = players.chosen_on_bar(&profile).into_iter();
        let chosen = chosen.find(|(_, slot_type)| *slot_type == ALLY_SLOT_TYPE);
        // The active class's pet look, which the profile holds while it owns it (module docs).
        let look = (profile.ally_looks.get(&profile.active_class))
            .map(|look| look.pet.as_str())
            .filter(|pet| !pet.is_empty());
        let npc_of = |key: &str| content.items.get(key)?.ally_npc.clone();
        let wanted = chosen
            .and_then(|(key, _)| look.and_then(npc_of).or_else(|| npc_of(key)))
            .map(|npc| npc_prefab(&npc));
        // Its gardening effects tend as it moves (`garden`).
        let tenders = chosen.map(|(key, _)| super::garden::ally_tenders(key, &content));
        if let Some(member) = self.members.get_mut(&session) {
            member.ally_tenders = tenders.unwrap_or_default();
        }
        let now = std::time::Instant::now();
        let held = self.registry.ally_of(session, now).map(|ally| ally.npc);
        if held == wanted {
            return Vec::new();
        }
        match self.registry.set_ally(session, wanted, now) {
            Ok((_, events)) => events,
            Err(error) => {
                debug!(session = %session, %error, "no ally set");
                Vec::new()
            }
        }
    }

    /// `session`'s player put the look `key` of kind `which` on its ally in its active class, or
    /// took it off (`None`), as the authority does (FACT `FUN_1406ce270`, `FUN_1406cdcf0`,
    /// `FUN_1406ce720`; module docs): stored ([`ALLY_LOOKS_KEY`]), 0x1B6's class element changed in
    /// place for the player and the others of its world, and a pet look's NPC beside it
    /// ([`WorldHost::sync_ally`]). A look already on, or not on, changes nothing. Refused: a key of
    /// no collectable of the kind, or one the player does not own.
    pub(crate) fn ally_look(
        &mut self,
        store: &mut Store,
        session: SessionId,
        which: AllyLookKind,
        key: Option<&str>,
    ) -> Result<(), EquipRefusal> {
        let member = self.members.get(&session).ok_or(EquipRefusal::NotInWorld)?;
        let (account, entity) = (member.account, member.entity);
        let mut looks = member.ally_looks.clone();
        let before = self
            .player_profile(store, session)
            .ok_or(EquipRefusal::NotInWorld)?;
        let players = self.entry.players();
        let key = match key {
            Some(key) => {
                let kind = which.kind();
                let key = players.collectable_key(kind, key);
                let key = key.filter(|key| players.owns(&before, kind, key));
                key.ok_or(EquipRefusal::Unknown)?.to_owned()
            }
            None => String::new(),
        };
        let look = looks.entry(before.active_class).or_default();
        let held = match which {
            AllyLookKind::Pet => &mut look.pet,
            AllyLookKind::Companion => &mut look.companion,
        };
        if *held == key {
            return Ok(());
        }
        *held = key;
        looks.retain(|_, look| *look != AllyLook::default());
        self.store_extra(store, account, ALLY_LOOKS_KEY, &looks)?;
        if let Some(member) = self.members.get_mut(&session) {
            member.ally_looks = looks;
        }
        let after = self
            .player_profile(store, session)
            .ok_or(EquipRefusal::NotInWorld)?;
        let ids = self.own_ids(entity);
        if let Some(changes) = self.entry.changes(&before, &ids, &after, &ids) {
            let update = super::encode::class_switch_update;
            if !changes.own.is_empty() {
                let own = vec![update(entity.0, changes.own)];
                self.deliver_frame(session, own, Delivery::Reliable);
            }
            if !changes.others.is_empty() {
                let others = [update(entity.0, changes.others)];
                self.deliver_to_mates(session, &others, Delivery::Reliable);
            }
        }
        if which == AllyLookKind::Pet {
            self.sync_ally(store, session);
        }
        debug!(account = %account, ?which, "an ally look changed");
        Ok(())
    }

    /// Adds the collectables `collected` to `session`'s player's Recently Acquired list, its
    /// recipes aside (module docs), and stores its lists; the caller shows them.
    pub(super) fn recently_acquired(
        &mut self,
        store: &mut Store,
        session: SessionId,
        collected: &[(i64, String)],
    ) {
        let collected = collected
            .iter()
            .filter(|(kind, _)| *kind != collection_type::RECIPE);
        self.note_recent(store, session, |recent| {
            for (kind, key) in collected {
                recent.acquired.push(*kind, key, false);
            }
        });
    }

    /// Adds the collectable `key` of kind `kind` that `session`'s player put on its bar to its
    /// Recently Equipped list, once (module docs), and stores its lists; the caller shows them.
    pub(super) fn recently_equipped(
        &mut self,
        store: &mut Store,
        session: SessionId,
        (kind, key): (i64, &str),
    ) {
        self.note_recent(store, session, |recent| {
            recent.equipped.push(kind, key, true)
        });
    }

    /// `session`'s player's recent lists changed by `change`, stored when they changed.
    fn note_recent(
        &mut self,
        store: &mut Store,
        session: SessionId,
        change: impl FnOnce(&mut crate::world::content::RecentLists),
    ) {
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        let (account, was) = (member.account, member.recent.clone());
        change(&mut member.recent);
        let recent = member.recent.clone();
        if recent != was
            && let Err(error) = self.store_extra(store, account, RECENT_KEY, &recent)
        {
            warn!(%error, "a player's recent collectables not stored");
        }
    }

    /// Notes the geode companions an inventory change `out` put in its own player's bags that
    /// its account has not earned, for [`WorldHost::collect_companions`].
    pub(super) fn note_companions(&mut self, out: &Outgoing) {
        let libretrv_world::WorldEvent::InventoryChanged { player, update } = &out.event else {
            return;
        };
        let content = Arc::clone(self.registry.content());
        let players = self.entry.players();
        let Some(member) = self.members.get_mut(&out.to) else {
            return;
        };
        if member.entity != *player {
            return;
        }
        let slots = update.changes.iter().flat_map(|change| &change.slots);
        let prefabs = slots.filter_map(|(_, slot)| Some(slot.as_ref()?.item.prefab.as_str()));
        let companion = |prefab: &&str| {
            let def = content.items.get(prefab);
            def.is_some_and(|def| def.item_type == item_type::GEODE_COMPANION)
        };
        for prefab in prefabs.filter(companion) {
            let kind = collection_type::GEODE_COMPANION;
            let Some(key) = players.collectable_key(kind, prefab) else {
                continue;
            };
            let earned = players.earned_of(&member.collected, kind, key);
            if !earned && !member.companions.iter().any(|held| held == key) {
                member.companions.push(key.to_owned());
            }
        }
    }

    /// Each player whose bags took a geode companion its account had not earned
    /// ([`WorldHost::note_companions`]) earns it (module docs): kept as its row, shown, its
    /// mastery paid.
    pub(super) fn collect_companions(&mut self, store: &mut Store) {
        let due = self
            .members
            .iter_mut()
            .filter(|(_, m)| !m.companions.is_empty());
        let due: Vec<(SessionId, AccountId, Vec<String>)> = due
            .map(|(session, m)| (*session, m.account, std::mem::take(&mut m.companions)))
            .collect();
        for (session, account, keys) in due {
            let kind = collection_type::GEODE_COMPANION;
            let given = keys.iter().map(|key| (kind, key.as_str()));
            match self.collect(store, account, given) {
                Ok(new) => self.show_collected(store, session, &new, true),
                Err(error) => warn!(%error, "a geode companion's collectable not stored"),
            }
        }
    }

    /// Sets `session`'s player's collection bonuses and chosen collectables in its stats from
    /// what it owns and has on its bar now ([`libretrv_world::Registry::set_granted`]), and tells
    /// its world.
    pub(super) fn regrant(&mut self, store: &mut Store, session: SessionId) {
        let Some(profile) = self.player_profile(store, session) else {
            return;
        };
        let content = std::sync::Arc::clone(self.registry.content());
        let bonuses = collection_bonuses(&self.entry, &content, &profile);
        let chosen = chosen_bonuses(&self.entry, &content, &profile);
        for (granted, modifiers) in [(Granted::Bonuses, bonuses), (Granted::Chosen, chosen)] {
            match self.registry.set_granted(session, granted, modifiers) {
                Ok(events) => {
                    self.route(events, None);
                }
                Err(error) => debug!(session = %session, %error, "no stats to set"),
            }
        }
        self.log_stats(session);
    }

    /// `account`'s collections: its switch and, per kind, how many it owns and those it owns of
    /// its own. Its player's class skins count while it is in a world, whose profile holds its
    /// classes.
    pub(crate) fn collections_of(
        &self,
        store: &mut Store,
        account: AccountId,
        kind: Option<i64>,
    ) -> Result<CollectionsHeld, WorldError> {
        use collection_type::{EQUIPMENT_APPEARANCE, SECONDARY_SKIN, SKIN};
        let session = self.session_of_account(account);
        let profile = session.and_then(|session| self.held_profile(store, session));
        let profile = profile.unwrap_or_else(|| {
            let collected = self.stored_collected(store, account);
            PlayerProfile::new("", 0, [0.0; 3]).with_collected(collected)
        });
        let players = self.entry.players();
        let mut kinds: Vec<i64> = Vec::new();
        for kind in crate::world::content::COLLECTION_KINDS
            .iter()
            .map(|k| k.kind)
            .chain(crate::world::content::OWNED_KINDS.iter().map(|k| k.0))
            .chain([EQUIPMENT_APPEARANCE, SKIN, SECONDARY_SKIN])
        {
            if !kinds.contains(&kind) {
                kinds.push(kind);
            }
        }
        let kinds = kinds
            .into_iter()
            .filter(|k| kind.is_none_or(|wanted| wanted == *k))
            .map(|k| {
                let keys = players.collectables_of(k);
                let earned = keys.iter().filter(|key| players.earned(&profile, k, key));
                let earned = earned.map(|key| (key.to_string(), !profile.collected.holds(k, key)));
                KindHeld {
                    kind: k,
                    owned: keys
                        .iter()
                        .filter(|key| players.owns(&profile, k, key))
                        .count(),
                    total: keys.len(),
                    earned: earned.collect(),
                }
            })
            .filter(|held| held.total > 0)
            .collect();
        Ok(CollectionsHeld {
            all: profile.collected.all,
            kinds,
            online: session.is_some(),
            power_rank: session.and_then(|s| self.registry.power_rank(s)),
            light: session.and_then(|s| self.registry.light(s)),
        })
    }

    /// Store migration 18's work at the first start after it (module docs), once and before any
    /// player joins: for every account the collectables its rewards already paid, as rows, with
    /// no mastery paid and nothing shown, and for each account of `admin.chat_accounts` the store
    /// holds, the all-collections switch on, audited; in one transaction with the marker's
    /// removal. A store that fails is tried again at the next start.
    pub(crate) fn settle_collections(&mut self, store: &mut Store) {
        match store.profile().has_marker(MIGRATION_MARKER) {
            Ok(true) => {}
            Ok(false) => return,
            Err(error) => {
                warn!(%error, "store migration 18's marker not read; tried at the next start");
                return;
            }
        }
        let accounts = match store.accounts().list() {
            Ok(accounts) => accounts,
            Err(error) => {
                warn!(%error, "the accounts not read; store migration 18 waits for the next start");
                return;
            }
        };
        let mut work = MarkerWork::default();
        for account in accounts.iter().map(|account| account.id) {
            for (kind, key) in self.paid_collectables(store, account) {
                if let Some(name) = CollectionKindName::of(kind) {
                    work.rows.push((account, name.as_str().to_owned(), key));
                }
            }
            if self.admins.contains(&account) {
                work.extras
                    .push((account, COLLECTIONS_ALL_KEY, true.into()));
                let note = "migration 18: earned to all".to_owned();
                work.audits.push((account, SWITCH_ACTION, note));
            }
        }
        match store.profile().take_marker(MIGRATION_MARKER, &work) {
            Ok(_) => info!(
                accounts = accounts.len(),
                rows = work.rows.len(),
                switched = work.extras.len(),
                "collections are earned (store migration 18): the collectables rewards paid are \
                 the accounts' own, and admin.chat_accounts' accounts own every one"
            ),
            Err(error) => {
                warn!(%error, "store migration 18's work not stored; tried at the next start")
            }
        }
    }

    /// Gives every account that owns a store costume, as a row of its own (whatever gave it: a
    /// purchase, an unlocker, an admin's grant), the styles the store's products list with it
    /// that it lacks ([`crate::world::content::Catalog::costume_pieces`]), with what they bring,
    /// at each start before anyone joins (the owner, 2026-12-05: earlier buyers get the pieces).
    /// Owning a costume owns its pieces, so a second start grants nothing. One store
    /// transaction per account, audited as the server's [`GRANT_ACTION`]; an account the store
    /// fails is left for the next start. Logs the accounts and the styles granted.
    pub(crate) fn settle_costume_pieces(&self, store: &mut Store) {
        use collection_type::{EQUIPMENT_APPEARANCE, SKIN};
        let players = self.entry.players();
        let pieces = self.catalog.as_deref().map(|c| c.costume_pieces(players));
        let Some(pieces) = pieces.filter(|pieces| !pieces.is_empty()) else {
            return;
        };
        let accounts = match store.accounts().list() {
            Ok(accounts) => accounts,
            Err(error) => {
                warn!(%error, "the accounts not read; costume pieces wait for the next start");
                return;
            }
        };
        let (mut accounts_granted, mut styles_granted) = (0_usize, 0_usize);
        for account in accounts.iter().map(|account| account.id) {
            let earned = self.stored_collected(store, account);
            let owned = pieces.iter().filter(|(skin, _)| earned.holds(SKIN, skin));
            let given = owned.flat_map(|(_, styles)| styles);
            let given = given.map(|style| (EQUIPMENT_APPEARANCE, style.as_str()));
            let rows = players.collectables_given(given).into_iter();
            let rows = rows.filter(|(kind, key)| !players.earned_of(&earned, *kind, key));
            let rows: Vec<(&str, String)> = rows
                .filter_map(|(kind, key)| Some((CollectionKindName::of(kind)?.as_str(), key)))
                .collect();
            if rows.is_empty() {
                continue;
            }
            let held: Vec<(&str, &str)> =
                rows.iter().map(|(kind, key)| (*kind, &key[..])).collect();
            let note = format!("costume pieces: {} collectable(s)", held.len());
            let audit = (GRANT_ACTION, note.as_str());
            let mut profile = store.profile();
            match profile.grant_collections_audited(Actor::server(), account, &held, audit) {
                Ok(new) => {
                    accounts_granted += 1;
                    styles_granted += new;
                }
                Err(error) => {
                    warn!(%error, %account, "a costume's pieces not stored; tried at the next start");
                }
            }
        }
        info!(
            accounts = accounts_granted,
            styles = styles_granted,
            costumes = pieces.len(),
            "store costumes' pieces: each account that owns a costume holds the styles its product lists"
        );
    }

    /// The collectables `account`'s rewards already paid ([`WorldHost::settle_collections`]),
    /// with what they bring: those of each of its claims of a template, whatever its state, of
    /// each badge tier paid, and of each mastery reward paid.
    fn paid_collectables(&self, store: &mut Store, account: AccountId) -> Vec<(i64, String)> {
        let content = Arc::clone(self.registry.content());
        let claims = store.claims().list(account);
        let claims = claims.inspect_err(|error| warn!(%error, "a player's claims not read"));
        let mut keys: Vec<String> = (claims.unwrap_or_default().into_iter())
            .filter_map(|row| row.template)
            .collect();
        let paid: BTreeMap<String, i64> = self.stored_extra(store, account, BADGES_KEY);
        for group in &content.badges.groups {
            let Some(rank) = paid.get(&group.id) else {
                continue;
            };
            let tiers = group.tiers.iter().filter(|tier| tier.rank <= *rank);
            let rewards = tiers.flat_map(|tier| &tier.rewards);
            keys.extend(rewards.filter_map(|id| Some(content.badges.claim_key(id)?.to_owned())));
        }
        let prefix = self.catalog.as_deref().and_then(|c| c.mastery_prefix());
        if let Some(prefix) = prefix {
            let level: u32 = self.stored_extra(store, account, MASTERY_PAID_KEY);
            let ids = content.mastery.rewards_above(0, level);
            keys.extend(ids.iter().map(|id| format!("{prefix}{id}")));
        }
        let claims = keys.iter().filter_map(|key| content.claims.get(key));
        let given = claims.flat_map(|claim| &claim.collectables);
        let given = given.map(|found| (found.kind, found.key.as_str()));
        self.entry.players().collectables_given(given)
    }
}
