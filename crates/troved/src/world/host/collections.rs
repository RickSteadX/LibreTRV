//! An account's collections (docs/gear-plan.md step 14): what it owns, what it chose for its bar,
//! and what that adds to its stats and power rank.
//!
//! Every account owns every collectable of the builder's kinds (`COLLECTION_KINDS`, `OWNED_KINDS`;
//! the owner's decision 3) except those an admin took away (`collection.remove`), which the store
//! keeps in `profile_meta`'s `extra` ([`UNOWNED_KEY`]) and `collection.grant` gives back. What it
//! owns makes its collection bonuses (`trove_world::stats::Source::Bonuses`, each collectable's
//! 0x2E2 with no special case, FACT `FUN_14064dfe0`); the collectables on its bar their own
//! modifiers and power rank under their slot types' names (`Source::Chosen`, gear-items.md
//! section 6.1). A change goes the way every other does: 0x1BC and the bar in place
//! ([`crate::world::content::HubEntry::changes`]), the stats and power rank through trove-world
//! ([`trove_world::Registry::set_granted`]). Removing the collectable that stands on the bar
//! clears its kind's choice, so its bar slot empties in place: no id is renewed
//! (docs/research/client-crashes.md).
//!
//! Where badges are earned (`world.badges`), those with a group and rank are owned as the store's
//! [`BADGE_COLLECTION`] rows instead, which a tier's claim and an admin's change add and delete.
//!
//! Recipes are kind 1: every player knows those that need no unlocking, which the builder lists,
//! and those it unlocked are the store's [`RECIPE_COLLECTION`] rows, which an admin's
//! `collection.grant` and `collection.remove` of kind recipe add and delete. A player in a world
//! gets its list whole at once, in 0x1BC field 1, which goes only when its recipes change.

use std::collections::BTreeSet;

use tracing::{debug, error, warn};
use trove_content::tables::Modifier;
use trove_store::{AccountId, Actor, AuditRecord, BADGE_COLLECTION, RECIPE_COLLECTION};
use trove_store::{Store, StoreError};
use trove_world::stats::Granted;
use trove_world::{Outgoing, SessionId, WorldError};

use super::{COLLECTIONS_KEY, Member, WorldHost};
use crate::world::content::{HubEntry, PlayerProfile};

/// The key of `profile_meta`'s `extra` under which troved keeps the collectables an admin took
/// away from an account: a list of their keys.
pub(crate) const UNOWNED_KEY: &str = "collections_removed";

/// What an admin's change of an account's collections did ([`WorldHost::change_collections`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CollectionsChanged {
    /// The collectables whose ownership changed, by key.
    pub(crate) changed: Vec<String>,
    /// Whether the account's player was in a world and saw the change at once.
    pub(crate) online: bool,
    /// Its power rank after the change, for a player in a world.
    pub(crate) power_rank: Option<i64>,
}

/// An account's collections ([`WorldHost::collections_of`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CollectionsHeld {
    /// Per `KCollectionType` troved fills, in order: every collectable of the kind and whether
    /// the account owns it.
    pub(crate) kinds: Vec<(i64, Vec<(String, bool)>)>,
    /// Whether the account's player is in a world.
    pub(crate) online: bool,
    /// Its power rank, for a player in a world.
    pub(crate) power_rank: Option<i64>,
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

/// Audits an admin's change of `account`'s collections, `note` saying how many of what.
fn audit_change(store: &mut Store, actor: Actor, account: AccountId, grant: bool, note: &str) {
    let action = if grant {
        "collection.grant"
    } else {
        "collection.remove"
    };
    let target = format!("account:{}", account.0);
    if let Err(error) = store.audit().record(
        actor,
        &AuditRecord {
            action,
            target: Some(&target),
            before_hash: None,
            after_hash: None,
            note: Some(note),
        },
    ) {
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

/// The modifiers of the collection bonuses of what a player owns: those of each collectable the
/// builder may give that is not in `unowned` and carries one
/// ([`trove_world::stats::collection_modifiers`]), in the builder's order.
pub(super) fn collection_bonuses(
    entry: &HubEntry,
    content: &trove_world::WorldContent,
    unowned: &BTreeSet<String>,
) -> Vec<Modifier> {
    entry
        .players()
        .owned()
        .filter(|path| !unowned.contains(*path))
        .filter_map(|path| content.items.get(path)?.collection_bonus.as_ref())
        .filter(|bonus| !bonus.is_empty())
        .flat_map(|bonus| trove_world::stats::collection_modifiers(bonus, &content.power_ranks))
        .collect()
}

/// The modifiers of the collectables `profile` has on its bar ([`Granted::Chosen`]).
pub(super) fn chosen_bonuses(
    entry: &HubEntry,
    content: &trove_world::WorldContent,
    profile: &PlayerProfile,
) -> Vec<Modifier> {
    entry
        .players()
        .chosen_on_bar(profile)
        .into_iter()
        .filter_map(|(path, slot_type)| {
            let def = content.items.get(path)?;
            Some(trove_world::stats::chosen_modifiers(
                def,
                &content.power_ranks,
                i64::try_from(slot_type).ok()?,
            ))
        })
        .flatten()
        .collect()
}

impl WorldHost {
    /// The collectables an admin took away from `account`, as the store keeps them.
    pub(super) fn stored_removed(&self, store: &mut Store, account: AccountId) -> BTreeSet<String> {
        self.stored_extra(store, account, UNOWNED_KEY)
    }

    /// The collectables `account` does not own: those an admin took away, and where badges are
    /// earned, the badges play earns that are not its [`BADGE_COLLECTION`] rows instead.
    pub(super) fn stored_unowned(&self, store: &mut Store, account: AccountId) -> BTreeSet<String> {
        let mut unowned = self.stored_removed(store, account);
        if let Some(earnable) = &self.badges {
            let earned = store.profile().collection_keys(account, BADGE_COLLECTION);
            let earned = earned.inspect_err(|error| warn!(%error, "a player's badges not read"));
            let earned = earned.unwrap_or_default();
            unowned.retain(|key| !earnable.contains(key));
            unowned.extend(earnable.iter().filter(|key| !earned.contains(key)).cloned());
        }
        unowned
    }

    /// The keys `wanted` names among what the builder may give: one key, or with `kind` every
    /// collectable of that `KCollectionType`; `None` for a key it does not have or a kind it does
    /// not fill.
    pub(crate) fn collectables_named(
        &self,
        key: Option<&str>,
        kind: Option<i64>,
    ) -> Option<Vec<String>> {
        let players = self.entry.players();
        match (key, kind) {
            (Some(key), kind) => {
                let found = players.kind_of(key)?;
                (kind.is_none_or(|kind| kind == found)).then(|| vec![key.to_owned()])
            }
            (None, Some(kind)) => {
                let keys: Vec<String> = players
                    .collectables_of(kind)
                    .into_iter()
                    .map(str::to_owned)
                    .collect();
                (!keys.is_empty()).then_some(keys)
            }
            (None, None) => None,
        }
    }

    /// Gives `account` the collectables `keys` back (`grant`) or takes them away, as an admin
    /// does (`collection.grant`, `collection.remove`; module docs): the store keeps it, a player
    /// in a world sees its collections, its bar and its stats change at once, and it is audited
    /// under `action`, naming the account.
    ///
    /// # Errors
    ///
    /// [`StoreError`] when the store refuses the write; nothing changed then.
    pub(crate) fn change_collections(
        &mut self,
        store: &mut Store,
        actor: Actor,
        account: AccountId,
        keys: &[String],
        grant: bool,
    ) -> Result<CollectionsChanged, StoreError> {
        let mut removed = self.stored_removed(store, account);
        let mut changed = Vec::new();
        for key in keys {
            let mut profile = store.profile();
            let done = match &self.badges {
                Some(earnable) if earnable.contains(key) && grant => {
                    profile.grant_collection_local(account, BADGE_COLLECTION, key)?
                }
                Some(earnable) if earnable.contains(key) => {
                    profile.remove_collection_local(account, BADGE_COLLECTION, key)?
                }
                _ if grant => removed.remove(key),
                _ => removed.insert(key.clone()),
            };
            changed.extend(done.then(|| key.clone()));
        }
        let session = self.session_of_account(account);
        if changed.is_empty() {
            return Ok(CollectionsChanged {
                changed,
                online: session.is_some(),
                power_rank: session.and_then(|s| self.registry.power_rank(s)),
            });
        }
        // A collectable taken away from the bar clears its kind's choice: the slot empties.
        let mut cleared = Vec::new();
        if !grant
            && let Some(session) = session
            && let Some(profile) = self.player_profile(store, session)
        {
            let players = self.entry.players();
            for (path, _) in players.chosen_on_bar(&profile) {
                if changed.iter().any(|key| key == path)
                    && let Some(kind) = players.kind_of(path)
                {
                    cleared.push(kind);
                }
            }
        }
        self.store_extra(store, account, UNOWNED_KEY, &removed)?;
        let unowned = self.stored_unowned(store, account);
        if !cleared.is_empty() {
            let mut chosen: std::collections::BTreeMap<String, String> =
                self.stored_extra(store, account, COLLECTIONS_KEY);
            for kind in &cleared {
                chosen.insert(kind.to_string(), String::new());
            }
            self.store_extra(store, account, COLLECTIONS_KEY, &chosen)?;
        }
        let note = format!("{} collectable(s)", changed.len());
        audit_change(store, actor, account, grant, &note);
        let Some(session) = session else {
            return Ok(CollectionsChanged {
                changed,
                online: false,
                power_rank: None,
            });
        };
        self.show_collections(store, session, unowned, &cleared);
        debug!(account = %account, changed = changed.len(), grant, "collections changed");
        Ok(CollectionsChanged {
            changed,
            online: true,
            power_rank: self.registry.power_rank(session),
        })
    }

    /// `session`'s player now owns all but `unowned`, and the kinds of `cleared` have nothing
    /// chosen: its collections and bar change in place for it and the others
    /// ([`WorldHost::show_change`]), then its stats ([`WorldHost::regrant`]).
    fn show_collections(
        &mut self,
        store: &mut Store,
        session: SessionId,
        unowned: BTreeSet<String>,
        cleared: &[i64],
    ) {
        self.show_change(store, session, |member| {
            member.unowned = unowned;
            for kind in cleared {
                member.selected.insert(*kind, String::new());
            }
        });
        self.regrant(store, session);
        self.sync_ally(store, session);
    }

    /// `session`'s player as `change` leaves its member: its own entity and the others' view of
    /// it change in place ([`HubEntry::changes`]).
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
    /// (module docs), `keys` as [`WorldHost::recipes_named`] gives them: the store adds or
    /// deletes their rows, a player in a world gets its recipes at once, and it is audited.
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
        })
    }

    /// What `account` knows of the recipes.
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
    /// ([`trove_world::Registry::set_ally`], docs/gear-plan.md step 15): the NPC prefab its 0x9A
    /// names (FACT, the install) comes beside it, the one it had goes; none on the bar, none
    /// follows. Every player of its world is told.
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
        let wanted = self
            .entry
            .players()
            .chosen_on_bar(&profile)
            .into_iter()
            .find(|(_, slot_type)| *slot_type == ALLY_SLOT_TYPE)
            .and_then(|(key, _)| content.items.get(key)?.ally_npc.clone())
            .map(|npc| npc_prefab(&npc));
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

    /// Sets `session`'s player's collection bonuses and chosen collectables in its stats from
    /// what it owns and has on its bar now ([`trove_world::Registry::set_granted`]), and tells
    /// its world.
    pub(super) fn regrant(&mut self, store: &mut Store, session: SessionId) {
        let Some(profile) = self.player_profile(store, session) else {
            return;
        };
        let content = std::sync::Arc::clone(self.registry.content());
        let bonuses = collection_bonuses(&self.entry, &content, &profile.unowned);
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

    /// `account`'s collections: per kind, every collectable and whether it owns it.
    pub(crate) fn collections_of(
        &self,
        store: &mut Store,
        account: AccountId,
        kind: Option<i64>,
    ) -> Result<CollectionsHeld, WorldError> {
        let unowned = self.stored_unowned(store, account);
        let players = self.entry.players();
        let mut kinds: Vec<i64> = Vec::new();
        for kind in crate::world::content::COLLECTION_KINDS
            .iter()
            .map(|k| k.kind)
            .chain(crate::world::content::OWNED_KINDS.iter().map(|k| k.0))
        {
            if !kinds.contains(&kind) {
                kinds.push(kind);
            }
        }
        let kinds = kinds
            .into_iter()
            .filter(|k| kind.is_none_or(|wanted| wanted == *k))
            .map(|k| {
                let keys = players
                    .collectables_of(k)
                    .into_iter()
                    .map(|key| (key.to_owned(), !unowned.contains(key)))
                    .collect();
                (k, keys)
            })
            .filter(|(_, keys): &(i64, Vec<(String, bool)>)| !keys.is_empty())
            .collect();
        let session = self.session_of_account(account);
        Ok(CollectionsHeld {
            kinds,
            online: session.is_some(),
            power_rank: session.and_then(|s| self.registry.power_rank(s)),
        })
    }
}
