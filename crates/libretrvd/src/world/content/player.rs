//! A player as the hub entry gets it from trvd's records ([`PlayerProfile`]), and the ids of its
//! own entity ([`OwnIds`]).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use libretrv_content::tables::{EffectMappings, Polymorph};
use libretrv_store::Wallet;
use libretrv_world::deconstruct::DeconstructRecord;
use libretrv_world::inventory::Inventory;
use libretrv_world::lootbox::Karma;
use libretrv_world::stats::StatSheet;
use libretrv_world::tower::Difficulty;
use libretrv_world::{Crafting, Progress};

use crate::protocol::HeldCornerstones;

/// A player as its own entity shows it ([`super::HubEntry::player_loaded_messages`]), and as the
/// other players see it ([`super::HubEntry::others_entity`]). `Debug` leaves the name, the health,
/// the items, the stats and the wallet out.
#[derive(Clone, PartialEq)]
#[non_exhaustive]
pub struct PlayerProfile {
    /// The in-game name (the account's display name); empty for an entry trvd did not fill in.
    pub name: String,
    /// The active class's wire number (crate::world::classes).
    pub active_class: i64,
    /// The wire numbers of the classes the player owns, the active one included; none while its
    /// starter class waits to be picked ([`PlayerProfile::starter_pending`]).
    pub owned_classes: Vec<i64>,
    /// Whether it waits to pick its starter class (the tutorial's class picker): it owns no class
    /// yet and shows its active class at level 0, 0x14 f3 true (OBSERVED, the tutorial's entry).
    pub starter_pending: bool,
    /// Where the player stands.
    pub position: [f32; 3],
    /// Its facing, a yaw in radians.
    pub facing: f32,
    /// Its current health, for the others' view; `None` gives the content's maximum.
    pub health: Option<f64>,
    /// Its progress in its classes, by wire number; a class without an entry is at
    /// [`Progress::START`] (`libretrv_world::progress`).
    pub progress: BTreeMap<i64, Progress>,
    /// The subclass of each class that has one, wire number to wire number, which 0x14 f8 shows
    /// (`libretrv_world::subclass`).
    pub subclasses: BTreeMap<i64, i64>,
    /// The collectable it chose of each collection kind (`KCollectionType` to key,
    /// [`super::COLLECTION_KINDS`]); a kind without one takes the builder's first.
    pub selected: BTreeMap<i64, String>,
    /// The collectables it starred, by kind and position: each kind object's f2 in 0x1BC.
    pub favorites: Favorites,
    /// The emblems it put in the flask's two slots, slot types 30 and 31 (0x22E's `Equip`,
    /// [`super::EMBLEM_SLOT_TYPES`]), "" for none; the builder shows those it owns.
    pub emblems: [String; 2],
    /// What it holds, as libretrv-world keeps it (`libretrv_world::Registry::inventory`): its containers
    /// with their items and its quick slots.
    pub inventory: Inventory,
    /// Its stats, as libretrv-world keeps them (`libretrv_world::Registry::stats`); `None` gives the
    /// builder's base stats with no modifier.
    pub stats: Option<StatSheet>,
    /// The slot types whose class inventory piece it unbound (`libretrv_world::Registry::unequip`),
    /// which its equipment leaves unbound.
    pub unbound: BTreeSet<i64>,
    /// The styles it put over its gear, by class wire number and then item type: the style's
    /// name (0x1B6, `super::look`).
    pub styles: BTreeMap<i64, BTreeMap<i64, String>>,
    /// Its classes' heads as the barbershop made them, by class wire number (0xDC f5 and f6,
    /// `super::look`).
    pub heads: super::look::CustomHeads,
    /// The hide bits of its weapon slot, element 0 of 0x84 field 2, as its client last set them
    /// (riding, gliding, building; `crate::world::actions`): while any is set its weapon is off
    /// its model.
    pub weapon_hidden: i64,
    /// The model of the fishing pole in its hand while it fishes, "" for none: a part at the
    /// rig's `AP_pole` (`libretrv_world::fishing`; FACT `FUN_1406d36c0`). Its weapon is off its
    /// model then, as `weapon_hidden` holds [`super::POLE_HIDES_WEAPON`].
    pub pole: String,
    /// The costume it chose for each class, by wire number: a skin's stem (0x1AC field 1,
    /// `super::costume`).
    pub costumes: BTreeMap<i64, String>,
    /// The secondary skins it put on each class, by wire number (0x1AC field 2).
    pub secondary: BTreeMap<i64, Vec<String>>,
    /// Its TRV mastery as 0x1C4 shows it; `None`, a player without mastery, leaves 0x1C4 at the
    /// client's defaults.
    pub mastery: Option<MasteryShown>,
    /// What its account earned of the collectables, and its all-collections switch
    /// ([`super::PlayerBuilder::owns`]).
    pub collected: Collected,
    /// The recipes it unlocked, as the registry spells their ids; it knows the ones every player
    /// knows as well, which the builder holds ([`super::PlayerBuilder::with_recipes`]).
    pub recipes: BTreeSet<String>,
    /// Its profession skills and crafting histories (`libretrv_world::crafting`), which its entry's
    /// crafting component shows.
    pub crafting: Crafting,
    /// Its loot-all rarity, the own section's field 28 (`SetMinLootAllRarity`; 0 the client's
    /// default, every rarity).
    pub loot_all_rarity: i64,
    /// Its privilege level, the own section's field 4 and the entry's `SetEffectivePrivilegeLevel`
    /// (docs/research/protocol-map/player-build.md section 1: 400 or more is staff); 0 leaves
    /// both as the entry has them, a player's (OBSERVED: 100).
    pub privilege: i64,
    /// Its Patron level, the own section's field 26; 0 when it is no Patron.
    pub patron: i64,
    /// The class abilities its socketed gems swap, by prefab key, each to the item that takes its
    /// bar slot (`super::PlayerBuilder::layout`).
    pub swaps: BTreeMap<String, super::Equippable>,
    /// What its pickers play, by prefab key ([`libretrv_content::tables::Picker`]): a slot's 0x144.
    pub picks: BTreeMap<String, super::Pick>,
    /// Whether its bar holds its fuel pickers' tier items (`super::PlayerBuilder::with_tiers`): a
    /// class the engine runs.
    pub tiers: bool,
    /// Its cornerstones as its 0x96 shows them: those standing in its world, and its slots.
    pub cornerstones: HeldCornerstones,
    /// The launcher its conveyance puts on its bar while it rides it, at the slot type the
    /// conveyance gives it (`crate::world::host::WorldHost::ride`).
    pub launcher: Option<super::Equippable>,
    /// The particle mappings the boat it sails adds after its own in 0x1CA
    /// ([`super::costume::boat_mappings`]); empty off a boat.
    pub boat: EffectMappings,
    /// Its Shadow Tower floors as the tower window reads them from its 0x272 f0
    /// (`libretrv_world::tower::Times::shown`): floor, difficulty and best seconds.
    pub tower: Vec<(usize, Difficulty, f32)>,
    /// Its Loot Collector records by key, which its 0x214 holds for Buy Back
    /// (`libretrv_world::Registry::deconstruct_log`).
    pub deconstructed: Vec<(u64, DeconstructRecord)>,
    /// Its lockbox karma, which its 0x2A4 holds for the LOOT BOX window (`libretrv_world::lootbox`).
    pub karma: Karma,
    /// Its account's credits and cubits, which its 0xA6 holds for the store
    /// ([`crate::protocol::wallet_body`]).
    pub wallet: Wallet,
    /// What its account owns of the store, 0xA6 f8: its classes' products, its buy-once keys and
    /// its Patron while it lasts.
    pub entitlements: BTreeSet<String>,
    /// Whether a flash deal is live, 0xA6 f14, which plays the store button's deal animation
    /// (FACT).
    pub flash: bool,
    /// Its account's NPC store purchases by offer key, 0xA6 f15
    /// ([`crate::protocol::npc_purchase_counts`]); none for the client's defaults.
    pub npc_purchases: BTreeMap<String, i64>,
    /// What its 0x188 shows of its clubs (`protocol::clubs::badge_body`); the default for a player
    /// in no club, whose 0x188 keeps the client's defaults.
    pub club_badge: libretrv_world::clubs::Badge,
    /// The claims its Claims window lists, 0x2E8 f0, each `(seq, element)`
    /// ([`crate::protocol::claim_element`]).
    pub claims: Vec<(u64, libretrv_entity::Val)>,
    /// What its Star Bar shows, 0x148; none for the client's defaults.
    pub star_bar: Option<crate::protocol::StarBarShown>,
    /// Its tome bars, 0x66; none for the client's defaults.
    pub tomes: Option<crate::protocol::Tomes>,
    /// Its hourly challenges, 0x250; none for the client's defaults.
    pub challenges: Option<crate::protocol::challenges::ChallengesShown>,
    /// Its objectives component 0x23A whole, its adventures in it
    /// ([`crate::protocol::objectives::body`]); none for trvd's fixed one.
    pub objectives: Option<Vec<u8>>,
    /// Its New Player Rewards' days and their schedule's id, 0x350; none for the client's defaults.
    pub login_rewards: Option<(crate::protocol::LoginDays, i64)>,
    /// Its counters by `KPlayerMetric`, 0x1F2 f0; none for the client's defaults.
    pub metrics: Option<Vec<i64>>,
    /// Its dragon souls consumed, `(dragon, souls)`, 0x258 f0; none for the client's defaults.
    pub souls: Vec<(u64, i64)>,
    /// Its favourite leaderboards, 0x2D4 f1, an empty list too; none for the client's defaults,
    /// before any is ticked.
    pub board_favorites: Option<Vec<i64>>,
    /// Its progression statuses by system, 0x7E8 f1; none for the client's defaults (an empty
    /// map).
    pub progression: Vec<(String, crate::protocol::ProgressionShown)>,
    /// Its fuel pools as its 0x1CC holds them (`libretrv_world::fuel`), on its own entity and the
    /// others' view of it alike; a bar item they feed shows its count from them.
    pub fuel: Vec<crate::protocol::FuelEntry>,
    /// The polymorph it wears (`libretrv_world::Registry::polymorph`): its rig, animation set,
    /// footsteps and hidden slots while held.
    pub form: Option<Polymorph>,
    /// What it rides as the others' copies are spawned with it, in 0xA2
    /// ([`crate::protocol::MountState`]); `None` leaves 0xA2 at the client's defaults, as its own
    /// entity has it.
    pub mount: Option<crate::protocol::MountState>,
}

/// What an account earned of the collectables: its rows, each kind's keys as the builder spells
/// them (`KCollectionType` to keys), and its all-collections switch, an admin's test setting that
/// owns every collectable the switch covers without writing a row
/// ([`super::PlayerBuilder::owns`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Collected {
    /// Whether the switch is on.
    pub all: bool,
    /// Whether the account goes without trvd's stand-ins for the tutorial
    /// ([`super::PlayerBuilder::is_stand_in`]): an account on the new-account start while
    /// new accounts begin in the tutorial (`world.tutorial`), which owns one only once play
    /// gives it.
    pub no_stand_ins: bool,
    /// The keys it earned, by kind.
    pub keys: BTreeMap<i64, BTreeSet<String>>,
}

impl Collected {
    /// Whether it earned the collectable of kind `kind` keyed `key`.
    #[must_use]
    pub fn holds(&self, kind: i64, key: &str) -> bool {
        self.keys.get(&kind).is_some_and(|keys| keys.contains(key))
    }

    /// Adds the collectable of kind `kind` keyed `key`; whether it was new.
    pub fn insert(&mut self, kind: i64, key: impl Into<String>) -> bool {
        self.keys.entry(kind).or_default().insert(key.into())
    }
}

/// The collectables a player starred in its collections window, by `KCollectionType`: each kind's
/// keys by position, which its 0x1BC kind object holds in f2, a map of position to `{0: key}`; the
/// HUD's badge tracker reads it in rising position (FACT, element `FUN_14058c810`, reader
/// `FUN_1402090b0`). The store keeps it as it is (`profile_meta`'s `extra`).
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Favorites(BTreeMap<i64, BTreeMap<u64, String>>);

impl Favorites {
    /// How many favourites a kind keeps: a star past it drops the lowest position (FACT,
    /// `FUN_140650c20`).
    pub const CAP: usize = 200;

    /// Each kind with a favourite, and its keys by position.
    pub fn kinds(&self) -> impl Iterator<Item = (i64, &BTreeMap<u64, String>)> {
        self.0.iter().map(|(kind, keys)| (*kind, keys))
    }

    /// The keys of kind `kind` by position; empty for a kind with none.
    #[must_use]
    pub fn of(&self, kind: i64) -> BTreeMap<u64, String> {
        self.0.get(&kind).cloned().unwrap_or_default()
    }

    /// Stars (`on`) or unstars `key` of kind `kind` as the exe's authority does (FACT,
    /// `FUN_140650c20`): a new star takes the position after the highest (0 for the first), then
    /// the lowest positions go while more than [`Favorites::CAP`] are left; an unstar erases its
    /// entry. Positions are never closed up. Whether anything changed.
    pub fn star(&mut self, kind: i64, key: &str, on: bool) -> bool {
        let keys = self.0.entry(kind).or_default();
        let held = keys
            .iter()
            .find(|(_, held)| *held == key)
            .map(|(at, _)| *at);
        let changed = match (held, on) {
            (None, true) => {
                let next = keys.last_key_value().map_or(0, |(at, _)| at + 1);
                keys.insert(next, key.to_owned());
                while keys.len() > Self::CAP {
                    keys.pop_first();
                }
                true
            }
            (Some(at), false) => keys.remove(&at).is_some(),
            _ => false,
        };
        if keys.is_empty() {
            self.0.remove(&kind);
        }
        changed
    }

    /// Trades the positions of `a` and `b` of kind `kind` (FACT, `FUN_140651020`); `false`, and
    /// nothing changed, when either is no favourite.
    pub fn swap(&mut self, kind: i64, a: &str, b: &str) -> bool {
        let Some(keys) = self.0.get_mut(&kind) else {
            return false;
        };
        let at = |key: &str| {
            keys.iter()
                .find(|(_, held)| *held == key)
                .map(|(at, _)| *at)
        };
        let (Some(at_a), Some(at_b)) = (at(a), at(b)) else {
            return false;
        };
        keys.insert(at_a, b.to_owned());
        keys.insert(at_b, a.to_owned());
        true
    }
}

/// A player's TRV mastery as its 0x1C4 shows it ([`super::PlayerBuilder::mastery_body`]): the
/// level, the experience into it and in all (`libretrv_world::progress::Mastery`), and the reward
/// ids of every level from 1 to it (the install's mastery track).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MasteryShown {
    /// The level, 1 or more.
    pub level: u32,
    /// The experience into it.
    pub xp: u32,
    /// The experience gathered in all.
    pub total: u64,
    /// The reward ids of the levels 1 to [`MasteryShown::level`], in order.
    pub rewards: Vec<u64>,
}

impl PlayerProfile {
    /// A player named `name` in class `active_class` (a wire number), owning that class only,
    /// at `position`, facing yaw 0, with no current health given, holding nothing in the
    /// standard containers ([`Inventory::new`]).
    #[must_use]
    pub fn new(name: impl Into<String>, active_class: i64, position: [f32; 3]) -> Self {
        Self {
            name: name.into(),
            active_class,
            owned_classes: vec![active_class],
            starter_pending: false,
            position,
            facing: 0.0,
            health: None,
            progress: BTreeMap::new(),
            subclasses: BTreeMap::new(),
            selected: BTreeMap::new(),
            favorites: Favorites::default(),
            emblems: Default::default(),
            inventory: Inventory::new(),
            stats: None,
            unbound: BTreeSet::new(),
            styles: BTreeMap::new(),
            heads: BTreeMap::new(),
            weapon_hidden: 0,
            pole: String::new(),
            costumes: BTreeMap::new(),
            secondary: BTreeMap::new(),
            mastery: None,
            loot_all_rarity: 0,
            collected: Collected::default(),
            recipes: BTreeSet::new(),
            crafting: Crafting::default(),
            privilege: 0,
            patron: 0,
            swaps: BTreeMap::new(),
            picks: BTreeMap::new(),
            tiers: false,
            cornerstones: HeldCornerstones::default(),
            launcher: None,
            boat: EffectMappings::default(),
            tower: Vec::new(),
            deconstructed: Vec::new(),
            karma: Karma::new(),
            wallet: Wallet::default(),
            entitlements: BTreeSet::new(),
            flash: false,
            npc_purchases: BTreeMap::new(),
            club_badge: libretrv_world::clubs::Badge::default(),
            claims: Vec::new(),
            star_bar: None,
            tomes: None,
            challenges: None,
            objectives: None,
            login_rewards: None,
            metrics: None,
            souls: Vec::new(),
            board_favorites: None,
            progression: Vec::new(),
            fuel: Vec::new(),
            form: None,
            mount: None,
        }
    }

    /// This profile with the emblems `emblems` in its flask (see [`PlayerProfile::emblems`]).
    #[must_use]
    pub fn with_emblems(mut self, emblems: [String; 2]) -> Self {
        self.emblems = emblems;
        self
    }

    /// This profile with `swaps` (see [`PlayerProfile::swaps`]).
    #[must_use]
    pub fn with_swaps(mut self, swaps: BTreeMap<String, super::Equippable>) -> Self {
        self.swaps = swaps;
        self
    }

    /// This profile with its tier items or not (see [`PlayerProfile::tiers`]).
    #[must_use]
    pub fn with_tiers(mut self, tiers: bool) -> Self {
        self.tiers = tiers;
        self
    }

    /// This profile with `picks` (see [`PlayerProfile::picks`]).
    #[must_use]
    pub fn with_picks(mut self, picks: BTreeMap<String, super::Pick>) -> Self {
        self.picks = picks;
        self
    }

    /// This profile wearing `form` (see [`PlayerProfile::form`]).
    #[must_use]
    pub fn with_form(mut self, form: Option<Polymorph>) -> Self {
        self.form = form;
        self
    }

    /// This profile riding as `mount` says (see [`PlayerProfile::mount`]).
    #[must_use]
    pub fn with_mount(mut self, mount: crate::protocol::MountState) -> Self {
        self.mount = Some(mount);
        self
    }

    /// This profile with `launcher` on its bar (see [`PlayerProfile::launcher`]).
    #[must_use]
    pub fn with_launcher(mut self, launcher: Option<super::Equippable>) -> Self {
        self.launcher = launcher;
        self
    }

    /// This profile sailing a boat that adds `boat` (see [`PlayerProfile::boat`]).
    #[must_use]
    pub fn with_boat(mut self, boat: EffectMappings) -> Self {
        self.boat = boat;
        self
    }

    /// This profile with its Shadow Tower floors `tower` (see [`PlayerProfile::tower`]).
    #[must_use]
    pub fn with_tower(mut self, tower: Vec<(usize, Difficulty, f32)>) -> Self {
        self.tower = tower;
        self
    }

    /// This profile with its lockbox `karma` (see [`PlayerProfile::karma`]).
    #[must_use]
    pub fn with_karma(mut self, karma: Karma) -> Self {
        self.karma = karma;
        self
    }

    /// This profile with its account's `wallet` (see [`PlayerProfile::wallet`]).
    #[must_use]
    pub fn with_wallet(mut self, wallet: Wallet) -> Self {
        self.wallet = wallet;
        self
    }

    /// This profile with its account's NPC store purchases (see [`PlayerProfile::npc_purchases`]).
    #[must_use]
    pub fn with_npc_purchases(mut self, counts: BTreeMap<String, i64>) -> Self {
        self.npc_purchases = counts;
        self
    }

    /// This profile with its clubs' badge (see [`PlayerProfile::club_badge`]).
    #[must_use]
    pub fn with_club_badge(mut self, badge: libretrv_world::clubs::Badge) -> Self {
        self.club_badge = badge;
        self
    }

    /// This profile with its account's `entitlements` (see [`PlayerProfile::entitlements`]).
    #[must_use]
    pub fn with_entitlements(mut self, entitlements: BTreeSet<String>) -> Self {
        self.entitlements = entitlements;
        self
    }

    /// This profile with the claims its window lists (see [`PlayerProfile::claims`]).
    #[must_use]
    pub fn with_claims(mut self, claims: Vec<(u64, libretrv_entity::Val)>) -> Self {
        self.claims = claims;
        self
    }

    /// This profile with what its Star Bar shows (see [`PlayerProfile::star_bar`]).
    #[must_use]
    pub fn with_star_bar(mut self, star_bar: Option<crate::protocol::StarBarShown>) -> Self {
        self.star_bar = star_bar;
        self
    }

    /// This profile with its tome bars (see [`PlayerProfile::tomes`]).
    #[must_use]
    pub fn with_tomes(mut self, tomes: Option<crate::protocol::Tomes>) -> Self {
        self.tomes = tomes;
        self
    }

    /// This profile with its hourly challenges (see [`PlayerProfile::challenges`]).
    #[must_use]
    pub fn with_challenges(
        mut self,
        challenges: Option<crate::protocol::challenges::ChallengesShown>,
    ) -> Self {
        self.challenges = challenges;
        self
    }

    /// This profile with its objectives (see [`PlayerProfile::objectives`]).
    #[must_use]
    pub fn with_objectives(mut self, objectives: Option<Vec<u8>>) -> Self {
        self.objectives = objectives;
        self
    }

    /// This profile with its counters and dragon souls (see [`PlayerProfile::metrics`]).
    #[must_use]
    pub fn with_metrics(mut self, metrics: Option<Vec<i64>>, souls: Vec<(u64, i64)>) -> Self {
        self.metrics = metrics;
        self.souls = souls;
        self
    }

    /// This profile with its favourite leaderboards (see [`PlayerProfile::board_favorites`]).
    #[must_use]
    pub fn with_board_favorites(mut self, favorites: Option<Vec<i64>>) -> Self {
        self.board_favorites = favorites;
        self
    }

    /// This profile with its progression statuses (see [`PlayerProfile::progression`]).
    #[must_use]
    pub fn with_progression(
        mut self,
        progression: Vec<(String, crate::protocol::ProgressionShown)>,
    ) -> Self {
        self.progression = progression;
        self
    }

    /// This profile with its New Player Rewards (see [`PlayerProfile::login_rewards`]).
    #[must_use]
    pub fn with_login_rewards(mut self, days: Option<(crate::protocol::LoginDays, i64)>) -> Self {
        self.login_rewards = days;
        self
    }

    /// This profile with a flash deal live or not (see [`PlayerProfile::flash`]).
    #[must_use]
    pub fn with_flash(mut self, flash: bool) -> Self {
        self.flash = flash;
        self
    }

    /// This profile with its Loot Collector records (see [`PlayerProfile::deconstructed`]).
    #[must_use]
    pub fn with_deconstructed(mut self, records: Vec<(u64, DeconstructRecord)>) -> Self {
        self.deconstructed = records;
        self
    }

    /// This profile with what its account earned (see [`PlayerProfile::collected`]).
    #[must_use]
    pub fn with_collected(mut self, collected: Collected) -> Self {
        self.collected = collected;
        self
    }

    /// This profile with the recipes `recipes` unlocked (see [`PlayerProfile::recipes`]).
    #[must_use]
    pub fn with_recipes(mut self, recipes: BTreeSet<String>) -> Self {
        self.recipes = recipes;
        self
    }

    /// This profile with its crafting (see [`PlayerProfile::crafting`]).
    #[must_use]
    pub fn with_crafting(mut self, crafting: Crafting) -> Self {
        self.crafting = crafting;
        self
    }

    /// This profile with `rarity` as its loot-all rarity (see [`PlayerProfile::loot_all_rarity`]).
    #[must_use]
    pub fn with_loot_all_rarity(mut self, rarity: i64) -> Self {
        self.loot_all_rarity = rarity;
        self
    }

    /// This profile with `privilege` as its privilege level (see [`PlayerProfile::privilege`]).
    #[must_use]
    pub fn with_privilege(mut self, privilege: i64) -> Self {
        self.privilege = privilege;
        self
    }

    /// This profile with `patron` as its Patron level (see [`PlayerProfile::patron`]).
    #[must_use]
    pub fn with_patron(mut self, patron: i64) -> Self {
        self.patron = patron;
        self
    }

    /// This profile with its fuel pools (see [`PlayerProfile::fuel`]).
    #[must_use]
    pub fn with_fuel(mut self, fuel: Vec<crate::protocol::FuelEntry>) -> Self {
        self.fuel = fuel;
        self
    }

    /// This profile with `cornerstones` (see [`PlayerProfile::cornerstones`]).
    #[must_use]
    pub fn with_cornerstones(mut self, cornerstones: HeldCornerstones) -> Self {
        self.cornerstones = cornerstones;
        self
    }

    /// This profile with `mastery` (see [`PlayerProfile::mastery`]).
    #[must_use]
    pub fn with_mastery(mut self, mastery: Option<MasteryShown>) -> Self {
        self.mastery = mastery;
        self
    }

    /// This profile with its costumes and secondary skins (see [`PlayerProfile::costumes`]).
    #[must_use]
    pub fn with_costumes(
        mut self,
        costumes: BTreeMap<i64, String>,
        secondary: BTreeMap<i64, Vec<String>>,
    ) -> Self {
        self.costumes = costumes;
        self.secondary = secondary;
        self
    }

    /// This profile with its barbershop heads (see [`PlayerProfile::heads`]).
    #[must_use]
    pub fn with_heads(mut self, heads: super::look::CustomHeads) -> Self {
        self.heads = heads;
        self
    }

    /// This profile with `styles` (see [`PlayerProfile::styles`]).
    #[must_use]
    pub fn with_styles(mut self, styles: BTreeMap<i64, BTreeMap<i64, String>>) -> Self {
        self.styles = styles;
        self
    }

    /// This profile with its weapon's hide bits (see [`PlayerProfile::weapon_hidden`]).
    #[must_use]
    pub fn with_weapon_hidden(mut self, hidden: i64) -> Self {
        self.weapon_hidden = hidden;
        self
    }

    /// This profile fishing with the pole of model `pole`, "" none: the pole in its hand and its
    /// weapon off ([`PlayerProfile::pole`]).
    #[must_use]
    pub fn with_pole(mut self, pole: &str) -> Self {
        if !pole.is_empty() {
            self.weapon_hidden |= super::POLE_HIDES_WEAPON;
        }
        pole.clone_into(&mut self.pole);
        self
    }

    /// This profile with `unbound` (see [`PlayerProfile::unbound`]).
    #[must_use]
    pub fn with_unbound(mut self, unbound: BTreeSet<i64>) -> Self {
        self.unbound = unbound;
        self
    }

    /// This profile with `stats` (see [`PlayerProfile::stats`]).
    #[must_use]
    pub fn with_stats(mut self, stats: Option<StatSheet>) -> Self {
        self.stats = stats;
        self
    }

    /// This profile holding `inventory`.
    #[must_use]
    pub fn with_inventory(mut self, inventory: Inventory) -> Self {
        self.inventory = inventory;
        self
    }

    /// This profile with the collectables it chose, by collection kind.
    #[must_use]
    pub fn with_selected(mut self, selected: BTreeMap<i64, String>) -> Self {
        self.selected = selected;
        self
    }

    /// This profile with the collectables it starred.
    #[must_use]
    pub fn with_favorites(mut self, favorites: Favorites) -> Self {
        self.favorites = favorites;
        self
    }

    /// This profile with its progress in its classes, by wire number.
    #[must_use]
    pub fn with_progress(mut self, progress: BTreeMap<i64, Progress>) -> Self {
        self.progress = progress;
        self
    }

    /// This profile with the subclasses of its classes (see [`PlayerProfile::subclasses`]).
    #[must_use]
    pub fn with_subclasses(mut self, subclasses: BTreeMap<i64, i64>) -> Self {
        self.subclasses = subclasses;
        self
    }

    /// The subclass of the class of wire number `class`, -1 for none, as 0x14 f8 and
    /// `OnSubclassChangeComplete` give it.
    #[must_use]
    pub fn subclass_of(&self, class: i64) -> i64 {
        self.subclasses.get(&class).copied().unwrap_or(-1)
    }

    /// Its progress in the class of wire number `class`.
    #[must_use]
    pub fn progress_of(&self, class: i64) -> Progress {
        self.progress.get(&class).copied().unwrap_or_default()
    }

    /// The level of its active class, as the builder lays out the class's abilities and skin.
    #[must_use]
    pub fn level(&self) -> u64 {
        u64::from(self.progress_of(self.active_class).level)
    }

    /// This profile facing `yaw` (radians).
    #[must_use]
    pub fn facing(mut self, yaw: f32) -> Self {
        self.facing = yaw;
        self
    }

    /// This profile with `health` as its current health (`None`: the content's maximum).
    #[must_use]
    pub fn with_health(mut self, health: Option<f64>) -> Self {
        self.health = health;
        self
    }

    /// This profile waiting to pick its starter class ([`PlayerProfile::starter_pending`]):
    /// owning no class, not even its active one.
    #[must_use]
    pub fn awaiting_starter(mut self) -> Self {
        self.owned_classes.clear();
        self.starter_pending = true;
        self
    }

    /// This profile owning `owned` (wire numbers) besides its active class.
    #[must_use]
    pub fn with_owned(mut self, owned: impl IntoIterator<Item = i64>) -> Self {
        for class in owned {
            if !self.owned_classes.contains(&class) {
                self.owned_classes.push(class);
            }
        }
        self
    }
}

impl fmt::Debug for PlayerProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlayerProfile")
            .field("name_chars", &self.name.chars().count())
            .field("active_class", &self.active_class)
            .field("owned_classes", &self.owned_classes.len())
            .field("starter_pending", &self.starter_pending)
            .field("position", &self.position)
            .field("facing", &self.facing)
            .field("health", &self.health.map(|_| "given"))
            .field("progress", &self.progress.len())
            .field("subclasses", &self.subclasses)
            .field("selected", &self.selected.len())
            .field("favorites", &self.favorites.0.len())
            .field(
                "emblems",
                &self.emblems.iter().filter(|e| !e.is_empty()).count(),
            )
            .field(
                "styles",
                &self.styles.values().map(BTreeMap::len).sum::<usize>(),
            )
            .field("weapon_hidden", &self.weapon_hidden)
            .field("pole", &self.pole)
            .field("costumes", &self.costumes.len())
            .field(
                "secondary",
                &self.secondary.values().map(Vec::len).sum::<usize>(),
            )
            .field("mastery", &self.mastery.as_ref().map(|_| "given"))
            .field("swaps", &self.swaps.len())
            .field("recipes", &self.recipes.len())
            .field("launcher", &self.launcher.as_ref().map(|item| &item.path))
            .field("boat", &self.boat.particles.len())
            .field("form", &self.form.as_ref().map(|form| &form.skeleton))
            .field("mount", &self.mount)
            .field("items", &self.inventory.items().count())
            .field(
                "modifiers",
                &self.stats.as_ref().map(|stats| stats.modifiers().len()),
            )
            .finish()
    }
}

/// The ids of a player's own entity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnIds {
    /// The player's entity id.
    pub entity: u64,
    /// Fresh ids for the entities its ability bar embeds (a built player's abilities and chosen
    /// collectables), from trvd's entity counter; the items it holds have libretrv-world's ids.
    pub embedded: Vec<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_of_a_profile_leaves_the_name_out() {
        let text = format!("{:?}", PlayerProfile::new("Zqnamemarker", 3, [0.0; 3]));
        assert!(!text.contains("Zqnamemarker"), "{text}");
        assert!(text.contains("name_chars: 12"), "{text}");
    }
}
