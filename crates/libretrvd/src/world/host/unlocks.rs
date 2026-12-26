//! A player's unlocks: a recipe item it learns, an unlocker or a stash it uses, and what a craft's
//! results grant beyond items.

use std::collections::BTreeSet;
use std::sync::{Arc, LazyLock};

use libretrv_codec::RawMessage;
use libretrv_content::tables::{
    ItemDef, RecipeBook, RecipeItem, collection_type, recipe_item_type,
};
use libretrv_store::{ItemRow, RECIPE_COLLECTION, Store};
use libretrv_world::lootbox::draw_evenly;
use libretrv_world::{
    ContainerKind, EntityId, GrantError, Outgoing, SessionId, WorldContent, WorldEvent,
};
use tracing::{debug, warn};

use super::tally::DRAGONS;
use super::{Delivery, Member, WorldHost};
use crate::protocol;
use crate::world::content::{Collected, OwnIds, PlayerBuilder, PlayerProfile, class_of_grant};

/// The answer to an item used up: its own entity, container and id to `OnConsumed`.
type Answer = fn(u64, u32, i64) -> RawMessage;

/// What a craft's result grants: recipes as the registry spells them, classes by
/// file stem, collectables by `KCollectionType` and key.
#[derive(Debug, Default)]
struct Granted {
    recipes: Vec<String>,
    classes: Vec<String>,
    collectables: Vec<(i64, String)>,
    /// Titles, by the TitleService's id (a title recipe's results, `super::titles`).
    titles: Vec<String>,
}

impl Granted {
    /// Whether the player of `member`, who owns the classes `owned`, lacks any of it: a recipe it
    /// did not unlock, a class it does not own, a collectable it did not earn (the switch aside,
    /// `super::collections`).
    fn lacked(
        &self,
        (book, players): (&RecipeBook, &PlayerBuilder),
        member: &Member,
        owned: &[String],
    ) -> bool {
        let earned = |(kind, key): &(i64, String)| players.earned_of(&member.collected, *kind, key);
        let titled = |title: &String| member.titles.owns(title);
        !lacking(book, &member.recipes, &self.recipes).is_empty()
            || self.classes.iter().any(|class| !owned.contains(class))
            || !self.collectables.iter().all(earned)
            || !self.titles.iter().all(titled)
    }

    fn add(&mut self, more: Self) {
        self.recipes.extend(more.recipes);
        self.classes.extend(more.classes);
        self.collectables.extend(more.collectables);
        self.titles.extend(more.titles);
    }

    fn is_empty(&self) -> bool {
        self.recipes.is_empty()
            && self.classes.is_empty()
            && self.collectables.is_empty()
            && self.titles.is_empty()
    }
}

/// Whether the player of `member`, who owns the classes `owned`, lacks what `result` grants; `None`
/// for a result trvd does not grant ([`granted`]). The host's answer to
/// `libretrv_world::CraftRequest::lacks`.
pub(super) fn lacks(
    content: &WorldContent,
    players: &PlayerBuilder,
    member: &Member,
    owned: &[String],
    result: &RecipeItem,
) -> Option<bool> {
    let granted = granted(content, players, result)?;
    Some(granted.lacked((&content.recipes, players), member, owned))
}

/// What `result` grants; `None` for a result trvd does not grant: an unknown
/// recipe or claim, a claim that grants anything else, or a collectable trvd's players cannot
/// own ([`PlayerBuilder::collectable_key`]).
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
                collectables: vec![(collectable.kind, key.to_owned())],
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
            let mut granted = Granted {
                classes,
                ..Granted::default()
            };
            for found in &claim.collectables {
                if found.kind == collection_type::RECIPE {
                    granted.recipes.push(recipe(&found.key)?);
                } else {
                    let key = players.collectable_key(found.kind, &found.key)?;
                    granted.collectables.push((found.kind, key.to_owned()));
                }
            }
            (!granted.is_empty()).then_some(granted)
        }
        // A title result's field 5 (its field 0 only the title's item, for the window).
        recipe_item_type::TITLE if !result.title.is_empty() => Some(Granted {
            titles: vec![result.title.clone()],
            ..Granted::default()
        }),
        _ => None,
    }
}

/// data/stash_groups.yaml.
const STASH_GROUPS_YAML: &str = include_str!("../../../../../data/stash_groups.yaml");

/// A group stashes name whose members the install's collections hold under another
/// (data/stash_groups.yaml).
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct MovedGroup {
    group: String,
    /// Its kind's collection (`collection_<kind>`).
    kind: String,
    now: String,
    paths: String,
}

/// The rows of data/stash_groups.yaml.
fn moved_groups() -> &'static [MovedGroup] {
    static ROWS: LazyLock<Vec<MovedGroup>> = LazyLock::new(|| {
        serde_norway::from_str(STASH_GROUPS_YAML).expect("data/stash_groups.yaml reads")
    });
    &ROWS
}

/// What a stash draws from, each `KCollectionType` and key once, as the registry and the builder
/// spell them. It draws the recipes of its groups when it draws recipes, the styles of the loot
/// pools' groups of those names when it draws styles (the collection tables list none), and the
/// collectables of its other kinds in the collection tables' groups (`WorldContent::collections`),
/// a moved group's where they are now.
fn drawn_from(
    content: &WorldContent,
    players: &PlayerBuilder,
    def: &ItemDef,
) -> Vec<(i64, String)> {
    let Some(draw) = def.random_unlock.as_ref() else {
        return Vec::new();
    };
    let named = |group: &&(String, Vec<String>)| draw.groups.contains(&group.0);
    let tables = content.collections.values().flatten().filter(named);
    let moved = moved_groups()
        .iter()
        .filter(|row| draw.groups.contains(&row.group));
    let moved = moved.flat_map(|row| {
        let groups = content.collections.get(&row.kind).into_iter().flatten();
        let keys = groups.filter(|group| group.0 == row.now);
        keys.flat_map(|(_, keys)| keys)
            .filter(|key| libretrv_world::data::glob(&row.paths, key))
    });
    let keys = tables.flat_map(|(_, keys)| keys).chain(moved);
    let keys = keys.filter_map(|key| {
        let kind = players.kind_of(key)?;
        Some((kind, players.collectable_key(kind, key)?.to_owned()))
    });
    let mut drawn: BTreeSet<(i64, String)> =
        keys.filter(|(kind, _)| draw.kinds.contains(kind)).collect();
    let style = collection_type::EQUIPMENT_APPEARANCE;
    if draw.kinds.contains(&style) {
        let groups = content.style_groups.values().flatten();
        let groups = groups.filter(|(name, _)| draw.groups.contains(name));
        let looks = groups.flat_map(|(_, looks)| looks);
        let keys = looks.filter_map(|look| players.collectable_key(style, &look.blueprint));
        drawn.extend(keys.map(|key| (style, key.to_owned())));
    }
    if draw.kinds.contains(&collection_type::RECIPE) {
        let recipes = draw
            .groups
            .iter()
            .flat_map(|name| content.recipes.group(name));
        drawn.extend(recipes.map(|recipe| (collection_type::RECIPE, recipe.id.clone())));
    }
    drawn.into_iter().collect()
}

/// The collectables of `given` (each `KCollectionType` and key) that the player who earned
/// `collected` has not, with what they bring ([`PlayerBuilder::collectables_given`]).
fn unearned<'a>(
    players: &PlayerBuilder,
    collected: &Collected,
    given: impl IntoIterator<Item = (i64, &'a str)>,
) -> Vec<(i64, String)> {
    let all = players.collectables_given(given).into_iter();
    all.filter(|(kind, key)| !collected.holds(*kind, key))
        .collect()
}

/// The badge's recipe that the recipe item `def` teaches beside `new` to a player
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
    /// `session`'s player uses `item`, a recipe item, an unlocker or a stash it holds (module
    /// docs); nothing for an item it does not hold or one that unlocks nothing.
    pub(crate) fn consume_item(&mut self, store: &mut Store, session: SessionId, item: i64) {
        let content = Arc::clone(self.registry.content());
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let (account, entity) = (member.account, member.entity);
        let held = u64::try_from(item)
            .ok()
            .and_then(|id| self.registry.inventory(session)?.usable(EntityId(id)))
            .map(|(kind, at, slot)| (kind, at, slot.item.prefab.clone()));
        let Some((kind, at, prefab)) = held else {
            debug!(session = %session, "a consume of an item the player does not hold");
            return;
        };
        let def = content.items.get(&prefab);
        let players = self.entry.players();
        let teaches = def.map_or(&[][..], |def| def.teaches.as_slice());
        let unlocks = def.map_or(&[][..], |def| def.unlocks.as_slice());
        let unlocks: Vec<(i64, &str)> = (unlocks.iter())
            .filter(|found| found.kind != collection_type::RECIPE)
            .map(|found| (found.kind, found.key.as_str()))
            .collect();
        let drawn = def.map_or_else(Vec::new, |def| drawn_from(&content, players, def));
        if teaches.is_empty() && drawn.is_empty() && unlocks.is_empty() {
            if let Some((group, rank)) = self.consumed_for(store, session, &prefab) {
                let paid = self.check_badges(store, session, Some(&prefab));
                if paid.is_some_and(|paid| paid.get(&group) >= Some(&rank)) {
                    let held = (kind, at, item);
                    let answer = protocol::recipe_learnt;
                    self.consume_one(store, session, held, answer, Default::default());
                }
            } else {
                debug!(session = %session, prefab = %prefab, "a consume of an item that unlocks nothing");
            }
            return;
        }
        let requirements = def.map_or(&[][..], |def| def.requirements.as_slice());
        let owned = store.profile().owned_classes(account).unwrap_or_default();
        let lacked = |result: &RecipeItem| lacks(&content, players, member, &owned, result);
        let wall = self.registry.wall_ms(std::time::Instant::now());
        let (completed, tagged, host) = super::golden_thread::player_tests(member, &content, wall);
        if !self.registry.meets_with(
            session,
            requirements,
            (&lacked, &completed, &tagged),
            (member.mastery.level, &host),
        ) {
            debug!(session = %session, prefab = %prefab, "an item's requirement not met");
            return;
        }
        let collected = &member.collected;
        let mut new = Granted::default();
        let seed = crate::admin::roll_seed();
        // A stash, or an unlocker of one of its list: one of what the player lacks, drawn.
        let picked = if !drawn.is_empty() {
            let recipes: Vec<String> = (drawn.iter())
                .filter(|(kind, _)| *kind == collection_type::RECIPE)
                .map(|(_, id)| id.clone())
                .collect();
            let lacked = lacking(&content.recipes, &member.recipes, &recipes);
            let lacked = lacked.into_iter().map(|id| (collection_type::RECIPE, id));
            let others = drawn
                .iter()
                .filter(|(kind, _)| *kind != collection_type::RECIPE);
            let others = others.map(|(kind, key)| (*kind, key.as_str()));
            let lacked: Vec<(i64, String)> =
                lacked.chain(unearned(players, collected, others)).collect();
            draw_evenly(&lacked, seed).cloned()
        } else if def.is_some_and(|def| def.unlock_one) {
            let lacked = unlocks
                .iter()
                .filter(|found| !unearned(players, collected, [**found]).is_empty());
            let lacked: Vec<(i64, &str)> = lacked.copied().collect();
            draw_evenly(&lacked, seed).map(|(kind, key)| (*kind, (*key).to_owned()))
        } else {
            new.recipes = lacking(&content.recipes, &member.recipes, teaches);
            new.collectables = unearned(players, collected, unlocks.iter().copied());
            None
        };
        match &picked {
            Some((collection_type::RECIPE, id)) => new.recipes.push(id.clone()),
            Some(found) => new.collectables.push(found.clone()),
            None => {}
        }
        // A player who knew all its recipes before still gets the badge's, the item used.
        new.recipes
            .extend(badge_recipe(&content, def, &member.recipes, &new.recipes));
        if new.is_empty() {
            // An unlocker of nothing new stays, and nothing answers (the client refuses its use).
            let recipe = drawn
                .iter()
                .any(|(kind, _)| *kind == collection_type::RECIPE);
            if !teaches.is_empty() || recipe {
                let first = teaches.first().map_or("", String::as_str);
                let known = protocol::recipe_unlock_fail(first);
                self.deliver_frame(session, vec![known], Delivery::Reliable);
            }
            return;
        }
        let picked = picked.map(|(drawn, key)| {
            protocol::random_collectable(entity.0, kind.index(), item, &key, drawn)
        });
        let around = (picked.into_iter().collect(), Vec::new());
        let used = ((kind, at, item), protocol::recipe_learnt as Answer);
        self.consume_for(store, session, used, around, &new);
    }

    /// `session`'s player's use of `item`, a crate of one of `pool`'s collectables it lacks
    /// (`super::welcome_back`). One is drawn evenly and kept as an unlocker's are. The crate is
    /// used up and answered `OnConsumed` on its consumable (as a box's use is). Returns whether it
    /// lacked one.
    pub(super) fn open_crate(
        &mut self,
        store: &mut Store,
        session: SessionId,
        item: i64,
        pool: &[(i64, String)],
    ) -> bool {
        let held = u64::try_from(item)
            .ok()
            .and_then(|id| self.registry.inventory(session)?.usable(EntityId(id)));
        let (Some((kind, at, _)), Some(member)) = (held, self.members.get(&session)) else {
            return false;
        };
        let given = pool.iter().map(|(kind, key)| (*kind, key.as_str()));
        let lacked = unearned(self.entry.players(), &member.collected, given);
        let Some(picked) = draw_evenly(&lacked, crate::admin::roll_seed()).cloned() else {
            return false;
        };
        debug!(session = %session, collectable = %picked.1, "a crate opened");
        let granted = Granted {
            collectables: vec![picked],
            ..Granted::default()
        };
        let answer: Answer =
            |own, container, item| protocol::box_consumed(own, container, item.unsigned_abs());
        let around = (Vec::new(), Vec::new());
        self.consume_for(store, session, ((kind, at, item), answer), around, &granted);
        true
    }

    /// Gives `session`'s player one of `pool`'s collectables it lacks, drawn evenly: a
    /// welcome-back crate used on grant (`bag`, `super::welcome_back`), kept as an unlocker's are;
    /// nothing when it owns the whole pool.
    pub(super) fn open_granted_crate(
        &mut self,
        store: &mut Store,
        session: SessionId,
        pool: &[(i64, String)],
    ) {
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let given = pool.iter().map(|(kind, key)| (*kind, key.as_str()));
        let lacked = unearned(self.entry.players(), &member.collected, given);
        let Some(picked) = draw_evenly(&lacked, crate::admin::roll_seed()).cloned() else {
            return;
        };
        debug!(session = %session, collectable = %picked.1, "a crate used on grant");
        let granted = Granted {
            collectables: vec![picked],
            ..Granted::default()
        };
        self.unlock(store, session, &granted);
    }

    /// `session`'s player uses up one `item`, held in `kind` at `at`, for the recipes and
    /// collectables of `granted` it lacks, answered `answer`. They are stored in the item's take's
    /// commit, so that a crash keeps both or neither. Then they are shown as [`WorldHost::unlock`]
    /// shows them.
    fn consume_for(
        &mut self,
        store: &mut Store,
        session: SessionId,
        (held, answer): ((ContainerKind, usize, i64), Answer),
        around: (Vec<RawMessage>, Vec<RawMessage>),
        granted: &Granted,
    ) {
        let content = Arc::clone(self.registry.content());
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let (account, entity) = (member.account, member.entity);
        let recipes = lacking(&content.recipes, &member.recipes, &granted.recipes);
        let Some(before) = self.player_profile(store, session) else {
            return;
        };
        let ids = self.own_ids(entity);
        let given = (granted.collectables.iter()).map(|(kind, key)| (*kind, key.as_str()));
        let collectables = self.collectable_rows(store, account, given);
        let recipe_rows = recipes.iter().map(|key| (RECIPE_COLLECTION, key.as_str()));
        let rows: Vec<(&str, &str)> = (collectables.iter())
            .map(|(_, key, name)| (name.as_str(), key.as_str()))
            .chain(recipe_rows)
            .collect();
        let Some(new) = self.consume_storing(store, session, (held, answer), around, &rows) else {
            return;
        };
        let (new_collectables, new_recipes) = new.split_at(collectables.len());
        let learnt: Vec<String> = (recipes.into_iter().zip(new_recipes))
            .filter_map(|(key, &new)| new.then_some(key))
            .collect();
        let collected: Vec<(i64, String)> = (collectables.into_iter().zip(new_collectables))
            .filter_map(|((kind, key, _), &new)| new.then_some((kind, key)))
            .collect();
        self.show_unlocked(store, session, (&before, &ids), (&learnt, &collected), true);
    }

    /// `session`'s player uses `item`, a dragon soul it holds, its `Consume` on the soul's own
    /// component; nothing for an item it does not hold or one that is no soul.
    pub(crate) fn consume_soul_item(&mut self, store: &mut Store, session: SessionId, item: i64) {
        let content = Arc::clone(self.registry.content());
        let held = u64::try_from(item)
            .ok()
            .and_then(|id| self.registry.inventory(session)?.usable(EntityId(id)));
        let Some((kind, at, slot)) = held else {
            debug!(session = %session, "a soul's consume of an item the player does not hold");
            return;
        };
        match content
            .items
            .get(&slot.item.prefab)
            .and_then(|def| def.dragon_soul)
        {
            Some(soul) => self.consume_soul(store, session, (kind, at, item), soul),
            None => debug!(session = %session, prefab = %slot.item.prefab, "no dragon soul"),
        }
    }

    /// `session`'s player uses up its dragon soul `item`, held in `kind` at `at`, for its `souls`
    /// of a dragon.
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
        let total = tally.souls_of(dragon).saturating_add(souls);
        let count = tally.souls().len() + usize::from(tally.souls_of(dragon) <= 0);
        let delta = protocol::souls_delta(count, &[(dragon.unsigned_abs(), total)]);
        let Ok(delta) = delta.inspect_err(|error| warn!(%error, "a dragon soul not told")) else {
            return;
        };
        let update = protocol::delta_update(member.entity.0, &delta);
        let answer = protocol::soul_consumed;
        if self.consume_one(store, session, held, answer, (Vec::new(), vec![update])) {
            let tally = self
                .members
                .get_mut(&session)
                .and_then(|m| m.tally.as_mut());
            if let Some(tally) = tally {
                tally.put_souls(dragon, total, true);
            }
        }
    }

    /// Takes one `item`, held in `kind` at `at`, from `session`'s player: its `answer`
    /// (`OnConsumed` on the component it was used on) between the messages `around`, then its
    /// slot's update; whether it was taken.
    fn consume_one(
        &mut self,
        store: &mut Store,
        session: SessionId,
        held: (ContainerKind, usize, i64),
        answer: Answer,
        around: (Vec<RawMessage>, Vec<RawMessage>),
    ) -> bool {
        (self.consume_storing(store, session, (held, answer), around, &[])).is_some()
    }

    /// [`WorldHost::consume_one`], with the collection rows `granted` (each kind and key) stored
    /// in the take's commit; whether each was new, `None` when nothing was taken.
    fn consume_storing(
        &mut self,
        store: &mut Store,
        session: SessionId,
        ((kind, at, item), answer): ((ContainerKind, usize, i64), Answer),
        (before, after): (Vec<RawMessage>, Vec<RawMessage>),
        granted: &[(&str, &str)],
    ) -> Option<Vec<bool>> {
        let member = self.members.get(&session)?;
        let (account, own) = (member.account, member.entity.0);
        let starter = self.entry.starter_items();
        let commit = |store: &mut Store, filled: &[ItemRow], emptied: &[(u32, u32)]| {
            let stored =
                (store.profile()).grant_collections_with_items(account, granted, (filled, emptied));
            stored.map_err(|error| GrantError::World(error.into()))
        };
        let taken =
            (self.registry).take_items_with(store, account, (kind, at, 1), &starter, commit);
        match taken {
            Ok((change, new)) => {
                let learnt = answer(own, kind.index(), item);
                let frame = before.into_iter().chain([learnt]).chain(after).collect();
                self.deliver_frame(session, frame, Delivery::Reliable);
                self.route(change.events, None);
                Some(new)
            }
            Err(error) => {
                debug!(session = %session, %error, "a consumed item not taken");
                None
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
            // A craft may raise a profession a title's rule asks (`titles`).
            self.titles_due(outgoing.to);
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

    /// Gives `session`'s player what of `granted` it lacks. The store keeps it and its own
    /// entity shows it in place. Each recipe new to it gives its mastery. A collectable new to
    /// it, kept as its row with what it brings ([`WorldHost::collect`]), adds its stats and
    /// ally.
    fn unlock(&mut self, store: &mut Store, session: SessionId, granted: &Granted) {
        let content = Arc::clone(self.registry.content());
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let (account, entity) = (member.account, member.entity);
        let recipes = lacking(&content.recipes, &member.recipes, &granted.recipes);
        let Some(before) = self.player_profile(store, session) else {
            return;
        };
        let ids = self.own_ids(entity);
        let mut learnt = Vec::new();
        for key in recipes {
            match store
                .profile()
                .grant_collection_local(account, RECIPE_COLLECTION, &key)
            {
                Ok(true) => learnt.push(key),
                Ok(false) => {}
                Err(error) => warn!(account = %account, %error, "a recipe learnt was not stored"),
            }
        }
        for class in granted
            .classes
            .iter()
            .filter_map(|stem| content.classes.by_key(stem))
        {
            let weapon = self.starter_weapon(class.id);
            match (self.registry).grant_class(store, session, class.id, weapon.as_slice()) {
                Ok(granted) => {
                    self.route(granted.map(|g| g.events).unwrap_or_default(), None);
                }
                Err(error) => warn!(account = %account, %error, "a class granted was not stored"),
            }
        }
        let given = (granted.collectables.iter()).map(|(kind, key)| (*kind, key.as_str()));
        let collected = self.collect(store, account, given);
        let collected = collected
            .inspect_err(|error| warn!(account = %account, %error, "a collectable was not stored"));
        let collected = collected.unwrap_or_default();
        let earned = (&learnt[..], &collected[..]);
        self.show_unlocked(store, session, (&before, &ids), earned, true);
        if !granted.titles.is_empty() {
            self.give_titles(store, account, &granted.titles);
        }
    }

    /// Shows `session`'s player what the store keeps of it now, its own entity having been the
    /// player of `before` with its ids. That is its recipes, classes, the recipes `learnt` and the
    /// collectables `collected` it just earned ([`WorldHost::collect`]). Also a new emblem in the
    /// flask's first empty slot ([`WorldHost::fill_flask`]), and each bar slot whose item changed
    /// under a fresh id. Called after every grant. Earned in `play`, they pay their mastery.
    pub(super) fn show_unlocked(
        &mut self,
        store: &mut Store,
        session: SessionId,
        (before, ids): (&PlayerProfile, &OwnIds),
        (learnt, collected): (&[String], &[(i64, String)]),
        play: bool,
    ) {
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return;
        };
        let given = !collected.is_empty();
        let known = self.stored_recipes(store, account);
        if let Some(member) = self.members.get_mut(&session) {
            // A recipe learnt or a collectable earned may meet a badge's.
            if let Some(tally) = member.tally.as_mut() {
                tally.due |= !learnt.is_empty() || given;
            }
            member.recipes = known;
            for (kind, key) in collected {
                member.collected.insert(*kind, key.clone());
            }
        }
        self.recently_acquired(store, session, collected);
        // A new emblem goes into the flask's first empty slot, shown with the rest (`flask`).
        let placed = self.fill_flask(store, session, collected);
        if let Some(after) = self.player_profile(store, session) {
            self.renew(session, self.entry.renewed_roles(before, &after));
            self.send_changes(session, before, ids, &after);
        }
        if given {
            self.regrant(store, session);
            self.sync_ally(store, session);
        }
        // Each one earned in play moves the `collectionUnlock` objectives (`golden_thread`).
        for (kind, key) in collected.iter().filter(|_| play) {
            let key = key
                .trim_start_matches("prefabs/")
                .trim_end_matches(".binfab");
            let unlocked =
                libretrv_world::adventures::Event::CollectionUnlocked { kind: *kind, key };
            self.adventure_event(session, &unlocked);
        }
        if placed {
            self.rewear(session);
        }
        if play {
            let recipes = learnt
                .iter()
                .map(|id| (collection_type::RECIPE, id.clone()));
            let earned: Vec<(i64, String)> = recipes.chain(collected.iter().cloned()).collect();
            for track in libretrv_world::progress::Track::ALL {
                let grants = self.collected_mastery(track, &earned);
                self.earn_track(store, session, track, &grants);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every stash of the install draws from something but those whose groups it no longer has.
    /// The Super Mount Stash draws from its official 58 and the Super Style Stash from the
    /// styles. An extra one is worth at the Loot Collector what the install's table says.
    #[test]
    fn install_stashes_draw_and_collect() {
        use libretrv_content::tables::upgrade_station::DECONSTRUCTOR;
        use libretrv_world::deconstruct::subject;
        use libretrv_world::inventory::ItemData;

        const GONE: [&str; 7] = [
            "recipe_neoncity_resistor",
            "recipe_radiant",
            "recipe_shadow",
            "style_fishing_chocolate",
            "style_fishing_lava",
            "style_fishing_plasma",
            "style_fishing_water",
        ];
        let Some(root) = std::env::var_os("TRV_INSTALL").map(std::path::PathBuf::from) else {
            return;
        };
        let content = crate::world::tables::from_install(&root).unwrap();
        let install = libretrv_content::Install::open(&root).unwrap();
        let base = crate::world::content::BaseStats::of(libretrv_world::data::Data::builtin());
        let players = PlayerBuilder::load(&install, base).unwrap();
        let players = players.with_world(&content);
        let pool = |def: &ItemDef| drawn_from(&content, &players, def).len();
        let stashes = content.items.items.iter();
        let stashes = stashes.filter(|def| def.random_unlock.is_some());
        let empty = stashes.filter(|def| pool(def) == 0);
        let empty: Vec<&str> = empty
            .filter_map(|def| def.path.rsplit('/').next())
            .collect();
        assert_eq!(empty, GONE);
        for (path, least, prefab, count) in [
            ("chaotic", 400, "item/lootbox/chaoschest_notrade", 50),
            ("mount_omni", 58, "item/crafting/flux", 1_000),
            ("style_omni", 3_900, "item/crafting/flux", 1),
            ("style_luxion", 200, "item/crafting/dragoncoin", 15),
        ] {
            let def = content.items.get(&format!("item/unlocker/{path}")).unwrap();
            let drawn = pool(def);
            assert!(
                drawn >= least && (path != "mount_omni" || drawn == least),
                "{path}: {drawn}"
            );
            let given = content
                .deconstruct
                .yields(&subject(def, &ItemData::default()), DECONSTRUCTOR);
            let given: Vec<(&str, i64)> = (given.iter())
                .map(|m| (m.prefab.as_str(), m.count))
                .collect();
            assert_eq!(given, [(prefab, count)], "{path}");
        }
    }
}
