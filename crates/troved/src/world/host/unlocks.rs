//! A player's unlocks (crafting design sections 4 and 5): a recipe item it learns, and what a
//! craft's results grant beyond items.
//!
//! A recipe item's `Consume` names the item (`crate::world::game` takes both forms;
//! [`WorldHost::consume_item`]). When the item teaches recipes the player lacks (its 0x1BE field
//! 8, `trove_content::tables::ItemDef::teaches`), the store keeps them ([`RECIPE_COLLECTION`]
//! rows), one of the item is taken, and the player gets `OnConsumed`
//! ([`protocol::recipe_learnt`]), the update of its slot, then its recipes whole in 0x1BC field 1
//! (`super::collections`). When it teaches none the player lacks, the item stays and the player
//! gets `RECIPE_UNLOCK_FAIL`, which shows `$RecipeUnlockFail` (FACT). The forms are the dragon
//! souls' (OBSERVED) and the exe's (FACT); the official answer to a recipe item is U2. An item's
//! own requirement (component 0x1DE: the gardening tomes' profession) is tested first, and one
//! not met answers nothing, as the client tests it before it sends (FACT). A recipe stash (0x1BE
//! fields 5 to 7, `trove_content::tables::RandomUnlock`: the Super Recipe Stash, the Spring Recipe
//! and the biome recipe unlockers) teaches one recipe of its groups the player lacks, drawn
//! evenly, named first in `SetRandomCollectableName` ([`protocol::random_collectable`]; lootbox
//! design section 8). A recipe item of the badge's tag that leaves its player knowing every recipe
//! of the tag's items teaches the badge's too (tuning.yaml's `gardening`: the Evolving seed's, the
//! "Gardening Recipes" badge's claim, which never pays, the badge owned; gardening step GD7), and
//! is used up for it alone when the player knew the rest already.
//!
//! A craft's result that is no item may be granted here ([`granted`]): a recipe to unlock
//! (collectable kind Recipe), a claim whose grants are all classes, by their store product (the
//! 18 `crafting_class_*` claims), or recipes (the three `recipe_prismatic_*_knowledge` claims and
//! a turkeytopia one; the install's `prefabs/claim`), and a collectable troved's players own
//! (`crate::world::content::PlayerBuilder::collectable_key`), which they have unless an admin took
//! it away. trove-world asks whether the player lacks it when it checks the craft ([`lacks`]), and
//! names it at each tick that made items ([`WorldEvent::Crafted`]); the player then sees its
//! recipes, classes or collections change in place (`crate::world::content::HubEntry::changes`),
//! just before the craft's own frame, and a collectable given back adds its stats and ally as an
//! admin's grant does.
//!
//! A dragon soul (0x25A `{0: dragon, 1: souls}`) is used up for its souls, `OnConsumed` and the own
//! 0x258 in one frame (OBSERVED, the dragon badges' goldens), its badges then checked. An item a
//! badge tier of no counter asks consumed (data/metrics.yaml's `badges`) is used up only when that
//! tier is due next and paid (`super::badges`); else it stays and nothing answers, as before.
//!
//! Each recipe learnt in play gives the Trove mastery the install's track gives the source
//! Recipe, told without a source as an admin's is (2 points; source 2 INFERRED from the PS4
//! stub's recipe grant, whose amount agrees; U2).

use std::collections::BTreeSet;
use std::sync::Arc;

use tracing::{debug, warn};
use trove_codec::RawMessage;
use trove_content::tables::{ItemDef, RecipeBook, RecipeItem, collection_type, recipe_item_type};
use trove_store::{BADGE_COLLECTION, RECIPE_COLLECTION, Store};
use trove_world::lootbox::draw_evenly;
use trove_world::{ContainerKind, EntityId, Outgoing, SessionId, WorldContent, WorldEvent};

use super::collections::UNOWNED_KEY;
use super::tally::DRAGONS;
use super::{Delivery, Member, WorldHost};
use crate::protocol;
use crate::world::content::{OwnIds, PlayerBuilder, PlayerProfile, class_of_grant};

/// The source of a recipe's Trove mastery in the track's field 0 (INFERRED, module docs).
const MASTERY_SOURCE_RECIPE: i64 = 2;

/// What a craft's result grants (module docs): recipes as the registry spells them, classes by
/// file stem, collectables by key.
#[derive(Debug, Default)]
struct Granted {
    recipes: Vec<String>,
    classes: Vec<String>,
    collectables: Vec<String>,
}

impl Granted {
    /// Whether the player of `member`, who owns the classes `owned`, lacks any of it: a recipe it
    /// did not unlock, a class it does not own, a collectable an admin took away.
    fn lacked(&self, book: &RecipeBook, member: &Member, owned: &[String]) -> bool {
        !lacking(book, &member.recipes, &self.recipes).is_empty()
            || self.classes.iter().any(|class| !owned.contains(class))
            || self
                .collectables
                .iter()
                .any(|key| member.unowned.contains(key))
    }

    /// It with `more` added.
    fn add(&mut self, more: Self) {
        self.recipes.extend(more.recipes);
        self.classes.extend(more.classes);
        self.collectables.extend(more.collectables);
    }

    /// Whether it grants nothing.
    fn is_empty(&self) -> bool {
        self.recipes.is_empty() && self.classes.is_empty() && self.collectables.is_empty()
    }
}

/// Whether the player of `member`, who owns the classes `owned`, lacks what `result` grants; `None`
/// for a result troved does not grant ([`granted`]). The host's answer to
/// `trove_world::CraftRequest::lacks`.
pub(super) fn lacks(
    content: &WorldContent,
    players: &PlayerBuilder,
    member: &Member,
    owned: &[String],
    result: &RecipeItem,
) -> Option<bool> {
    Some(granted(content, players, result)?.lacked(&content.recipes, member, owned))
}

/// What `result` grants (module docs); `None` for a result troved does not grant: an unknown
/// recipe or claim, a claim that grants anything else, or a collectable troved's players do not
/// own (a fish, a geode companion, a memento).
fn granted(
    content: &WorldContent,
    players: &PlayerBuilder,
    result: &RecipeItem,
) -> Option<Granted> {
    let recipe = |key: &str| content.recipes.get(key).map(|recipe| recipe.id.clone());
    let collectable = &result.collectable;
    match result.kind {
        recipe_item_type::COLLECTABLE if collectable.kind == collection_type::RECIPE => {
            Some(Granted {
                recipes: vec![recipe(&collectable.key)?],
                ..Granted::default()
            })
        }
        recipe_item_type::COLLECTABLE => {
            let key = players.collectable_key(collectable.kind, &collectable.key)?;
            Some(Granted {
                collectables: vec![key.to_owned()],
                ..Granted::default()
            })
        }
        recipe_item_type::CLAIM => {
            let claim = content.claims.get(&result.claim)?;
            let class = |grant: &String| {
                let stem = class_of_grant(grant)?;
                content.classes.by_key(stem).map(|_| stem.to_owned())
            };
            let classes = claim.grants.iter().map(class).collect::<Option<Vec<_>>>()?;
            let recipes = claim
                .collectables
                .iter()
                .map(|c| (c.kind == collection_type::RECIPE).then(|| recipe(&c.key))?)
                .collect::<Option<Vec<_>>>()?;
            let granted = Granted {
                recipes,
                classes,
                ..Granted::default()
            };
            (!granted.is_empty()).then_some(granted)
        }
        _ => None,
    }
}

/// The recipes a stash draws from, as the registry spells them, each once: those of its groups
/// when it draws recipes, the one kind of collectable troved's players lack (module docs).
fn drawn_from(book: &RecipeBook, def: &ItemDef) -> Vec<String> {
    let draws = def.random_unlock.as_ref();
    let Some(draw) = draws.filter(|draw| draw.kinds.contains(&collection_type::RECIPE)) else {
        return Vec::new();
    };
    let recipes = draw.groups.iter().flat_map(|name| book.group(name));
    let ids: BTreeSet<&str> = recipes.map(|recipe| recipe.id.as_str()).collect();
    ids.into_iter().map(str::to_owned).collect()
}

/// The badge's recipe (module docs) that the recipe item `def` teaches beside `new` to a player
/// knowing `known`, as the registry spells it; none for an item without the badge's tag.
fn badge_recipe(
    content: &WorldContent,
    def: Option<&ItemDef>,
    known: &BTreeSet<String>,
    new: &[String],
) -> Vec<String> {
    let badge = &content.data.tuning().gardening;
    let tagged = |def: &ItemDef| def.tags.contains(&badge.badge_tag);
    if !def.is_some_and(tagged) {
        return Vec::new();
    }
    let book = &content.recipes;
    let knows = |key: &String| {
        let id = book.get(key).map(|recipe| &recipe.id);
        id.is_some_and(|id| known.contains(id) || new.contains(id))
    };
    let items = content.items.items.iter().filter(|def| tagged(def));
    if !items.flat_map(|def| &def.teaches).all(knows) {
        return Vec::new();
    }
    lacking(book, known, std::slice::from_ref(&badge.badge_recipe))
}

/// The recipes of `keys` that need unlocking and are not in `unlocked`, as the registry spells
/// them.
fn lacking(book: &RecipeBook, unlocked: &BTreeSet<String>, keys: &[String]) -> Vec<String> {
    keys.iter()
        .filter_map(|key| book.get(key))
        .filter(|recipe| recipe.needs_unlock && !unlocked.contains(&recipe.id))
        .map(|recipe| recipe.id.clone())
        .collect()
}

impl WorldHost {
    /// `session`'s player learns `item`, a recipe item or a stash it holds (module docs); nothing
    /// for an item it does not hold or one that teaches no recipe.
    pub(crate) fn consume_item(&mut self, store: &mut Store, session: SessionId, item: i64) {
        let content = Arc::clone(self.registry.content());
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let (account, entity) = (member.account, member.entity);
        let held = u64::try_from(item)
            .ok()
            .and_then(|id| self.registry.inventory(session)?.find(EntityId(id)))
            .map(|(kind, at, slot)| (kind, at, slot.item.prefab.clone()));
        let Some((kind, at, prefab)) = held else {
            debug!(session = %session, "a consume of an item the player does not hold");
            return;
        };
        let def = content.items.get(&prefab);
        let teaches = def.map_or(&[][..], |def| def.teaches.as_slice());
        let drawn = def.map_or_else(Vec::new, |def| drawn_from(&content.recipes, def));
        if teaches.is_empty() && drawn.is_empty() {
            if let Some(soul) = def.and_then(|def| def.dragon_soul) {
                self.consume_soul(store, session, (kind, at, item), soul);
            } else if let Some((group, rank)) = self.consumed_for(store, session, &prefab) {
                let paid = self.check_badges(store, session, Some(&prefab));
                if paid.is_some_and(|paid| paid.get(&group) >= Some(&rank)) {
                    self.consume_one(store, session, (kind, at, item), Default::default());
                }
            } else {
                debug!(session = %session, prefab = %prefab, "a consume of an item that teaches no recipe");
            }
            return;
        }
        let requirements = def.map_or(&[][..], |def| def.requirements.as_slice());
        let owned = store.profile().owned_classes(account).unwrap_or_default();
        let players = self.entry.players();
        let lacked = |result: &RecipeItem| lacks(&content, players, member, &owned, result);
        if !self
            .registry
            .meets(session, requirements, &lacked, member.mastery.level)
        {
            debug!(session = %session, prefab = %prefab, "a recipe item's requirement not met");
            return;
        }
        let (new, picked) = if teaches.is_empty() {
            let lacked = lacking(&content.recipes, &member.recipes, &drawn);
            let picked = draw_evenly(&lacked, crate::admin::roll_seed()).cloned();
            (picked.iter().cloned().collect(), picked)
        } else {
            (lacking(&content.recipes, &member.recipes, teaches), None)
        };
        // A player who knew all its recipes before still gets the badge's, the item used.
        let badge = badge_recipe(&content, def, &member.recipes, &new);
        if new.is_empty() && badge.is_empty() {
            let first = teaches.first().map_or("", String::as_str);
            let known = protocol::recipe_unlock_fail(first);
            self.deliver_frame(session, vec![known], Delivery::Reliable);
            return;
        }
        let picked = picked.map(|key| {
            let recipe = collection_type::RECIPE;
            protocol::random_collectable(entity.0, kind.index(), item, &key, recipe)
        });
        let around = (picked.into_iter().collect(), Vec::new());
        if self.consume_one(store, session, (kind, at, item), around) {
            let new = Granted {
                recipes: new.into_iter().chain(badge).collect(),
                ..Granted::default()
            };
            self.unlock(store, session, &new);
        }
    }

    /// `session`'s player uses up its dragon soul `item`, held in `kind` at `at`, for its `souls`
    /// of a dragon (module docs).
    fn consume_soul(
        &mut self,
        store: &mut Store,
        session: SessionId,
        held: (ContainerKind, usize, i64),
        (dragon, souls): (i64, i64),
    ) {
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let tally = member.tally.as_ref();
        let Some(tally) = tally.filter(|_| (0..DRAGONS as i64).contains(&dragon)) else {
            debug!(session = %session, dragon, "a dragon soul not counted");
            return;
        };
        let value = tally.souls_of(dragon).saturating_add(souls);
        let count = tally.souls().len() + usize::from(tally.souls_of(dragon) <= 0);
        let delta = protocol::souls_delta(count, &[(dragon.unsigned_abs(), value)]);
        let Ok(delta) = delta.inspect_err(|error| warn!(%error, "a dragon soul not told")) else {
            return;
        };
        let update = protocol::delta_update(member.entity.0, &delta);
        if self.consume_one(store, session, held, (Vec::new(), vec![update])) {
            let tally = self
                .members
                .get_mut(&session)
                .and_then(|m| m.tally.as_mut());
            tally
                .into_iter()
                .for_each(|t| _ = t.put_souls(dragon, value, true));
        }
    }

    /// Takes one `item`, held in `kind` at `at`, from `session`'s player: `OnConsumed` between
    /// the messages `around`, then its slot's update; whether it was taken.
    fn consume_one(
        &mut self,
        store: &mut Store,
        session: SessionId,
        (kind, at, item): (ContainerKind, usize, i64),
        (before, after): (Vec<RawMessage>, Vec<RawMessage>),
    ) -> bool {
        let Some(member) = self.members.get(&session) else {
            return false;
        };
        let (account, own) = (member.account, member.entity.0);
        let starter = self.entry.starter_items();
        match self
            .registry
            .take_items(store, account, kind, at, 1, &starter)
        {
            Ok(change) => {
                let learnt = protocol::recipe_learnt(own, kind.index(), item);
                let frame = before.into_iter().chain([learnt]).chain(after).collect();
                self.deliver_frame(session, frame, Delivery::Reliable);
                self.route(change.events, None);
                true
            }
            Err(error) => {
                debug!(session = %session, %error, "a consumed item not taken");
                false
            }
        }
    }

    /// Grants each player whose craft among `events` made items what its results grant (module
    /// docs).
    pub(super) fn grant_crafted(&mut self, store: &mut Store, events: &[Outgoing]) {
        let content = Arc::clone(self.registry.content());
        for outgoing in events {
            let WorldEvent::Crafted { grants, .. } = &outgoing.event else {
                continue;
            };
            let mut all = Granted::default();
            for result in grants {
                if let Some(granted) = granted(&content, self.entry.players(), result) {
                    all.add(granted);
                }
            }
            if !all.is_empty() {
                self.unlock(store, outgoing.to, &all);
            }
        }
    }

    /// Gives `session`'s player what of `granted` it lacks (module docs): the store keeps it, its
    /// own entity shows it in place, each recipe new to it gives its mastery, and a collectable
    /// given back adds its stats and ally.
    fn unlock(&mut self, store: &mut Store, session: SessionId, granted: &Granted) {
        let content = Arc::clone(self.registry.content());
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let (account, entity) = (member.account, member.entity);
        let recipes = lacking(&content.recipes, &member.recipes, &granted.recipes);
        let mut unowned = member.unowned.clone();
        let given: Vec<&String> = (granted.collectables.iter())
            .filter(|key| unowned.remove(*key))
            .collect();
        let given_back = given.len();
        let Some(before) = self.player_profile(store, session) else {
            return;
        };
        let ids = self.own_ids(entity);
        let mut learnt = 0;
        for key in &recipes {
            match store
                .profile()
                .grant_collection_local(account, RECIPE_COLLECTION, key)
            {
                Ok(new) => learnt += u32::from(new),
                Err(error) => warn!(account = %account, %error, "a recipe learnt was not stored"),
            }
        }
        for class in granted
            .classes
            .iter()
            .filter_map(|stem| content.classes.by_key(stem))
        {
            if let Err(error) = self.registry.grant_class(store, session, class.id) {
                warn!(account = %account, %error, "a class granted was not stored");
            }
        }
        // An earned badge is its row (`super::collections`), any other no longer taken away.
        let mut removed = self.stored_removed(store, account);
        for key in given {
            if self
                .badges
                .as_ref()
                .is_some_and(|earnable| earnable.contains(key))
            {
                let row = store
                    .profile()
                    .grant_collection_local(account, BADGE_COLLECTION, key);
                if let Err(error) = row {
                    warn!(%error, "a badge given was not stored");
                    unowned.insert(key.clone());
                }
            } else {
                removed.remove(key);
            }
        }
        let given_back = given_back > 0
            && match self.store_extra(store, account, UNOWNED_KEY, &removed) {
                Ok(()) => true,
                Err(error) => {
                    warn!(account = %account, %error, "a collectable given back was not stored");
                    false
                }
            };
        let unowned = given_back.then_some(unowned);
        self.show_unlocked(store, session, (&before, &ids), learnt, unowned);
    }

    /// Shows `session`'s player what the store keeps of it now, its own entity having been the
    /// player of `before` with its ids: its recipes and classes, the collectables it owns but
    /// `unowned` when some were given back, with their stats and ally, and the mastery of the
    /// `learnt` recipes new to it (module docs).
    pub(super) fn show_unlocked(
        &mut self,
        store: &mut Store,
        session: SessionId,
        (before, ids): (&PlayerProfile, &OwnIds),
        learnt: u32,
        unowned: Option<BTreeSet<String>>,
    ) {
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return;
        };
        let given_back = unowned.is_some();
        let known = self.stored_recipes(store, account);
        if let Some(member) = self.members.get_mut(&session) {
            // A recipe learnt may meet a badge's.
            let tally = member.tally.as_mut();
            tally.into_iter().for_each(|tally| tally.due |= learnt > 0);
            member.recipes = known;
            if let Some(unowned) = unowned {
                member.unowned = unowned;
            }
        }
        if let Some(after) = self.player_profile(store, session) {
            self.send_changes(session, before, ids, &after);
        }
        if given_back {
            self.regrant(store, session);
            self.sync_ally(store, session);
        }
        let points = self
            .registry
            .content()
            .mastery
            .points
            .get(&MASTERY_SOURCE_RECIPE);
        if let Some(points) = points.copied().filter(|points| learnt > 0 && *points > 0) {
            self.earn_mastery(store, session, learnt.saturating_mul(points));
        }
    }
}
