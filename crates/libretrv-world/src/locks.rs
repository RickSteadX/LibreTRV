//! A Shadow Tower floor's vault and its lock (WIKI ST: after the Titan, a vault the
//! difficulty's key opens). A floor's run's last room leaves it at its clear where a room leaves its
//! chest ([`Prop::Vault`]), locked for the players present then, its members. The lock is the
//! client's own interaction (FACT, `LockComponent` 0x172, exe read 9; OBSERVED once, an Everdark
//! vault):
//!
//! - It takes its prefab's key, the Delve Shadowkey, and its difficulty's old key
//!   (shadow_tower.yaml's `keys`), and shows its difficulty's sign. The client offers a key it holds
//!   to a lock within the data's `reach` that lists the key and the player ([`Lock`]).
//! - A member uses the key from the bag or the hotbar ([`crate::Registry::use_key`]). trvd shows
//!   them opening it `answer_ms` later. Once the key's channel is over (its 0x170, FACT 2.0 s from
//!   the begin), it takes the key, shows them through, and spawns the run's loot item at the vault,
//!   theirs, its tags' loot at its difficulty dropped for them ([`crate::loot_tags`]). A player
//!   gone, the key no longer held, or the client's end of the use before then (its cancel, FACT,
//!   exe read 8: the lock's end at completion or cancel, [`crate::Registry::end_key`]) ends the
//!   opening with nothing, the key kept.
//! - Each member opens it once; nobody else can. Members are accounts: one who comes back to the
//!   world is shown by its new entity (ours).
//! - Through, the member is told its floor's souls, which the host gives at the vault on
//!   their first `souls_per_week` openings of the week for the floor and difficulty ([`Souls`]).
//!
//! A delve's Shadowy Soul Vault is such a lock (`Instance::lock_delve_vault`, D6a): its kit is the
//! delve data's, it takes the key and shows its member through at once at the answer (OBSERVED one
//! 0x172 update, the key out of the bag, +0.22 s), and its loot is the delve's
//! (`crate::delves::vault`), which spawns the key loot itself.
//!
//! The Everdark Vault the Shadow Colosseum's quest leaves (`Instance::lock_invasion_vault`,
//! [`crate::invasions`]) is such a lock for the players in the Colosseum at its end, each of its
//! keys opening it to its own loot item ([`Lock::loots`]; OBSERVED once, a Class Gem Key's
//! `classgemkey_01_loot`), with no souls.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use libretrv_store::AccountId;
use serde::{Deserialize, Serialize};

use crate::content::WorldContent;
use crate::dungeon_runs::Prop;
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::geom::Position;
use crate::instance::Instance;
use crate::inventory::InventoryUpdate;
use crate::loot::ItemStack;
use crate::mobs::TICK;
use crate::tower::{Difficulty, TowerData};

/// The text of a vault's weekly reward (FACT: "You earned a reward: {0} ({1})"; INFERRED: {0} an
/// item's name, {1} its count, shown for the souls).
pub const EARNED: &str = "$ShadowTower_EarnedRewardFormat";

/// The souls a player was given at floors' vaults (WIKI, the Titans' pages: "for the first time
/// each week"; how many times a week is shadow_tower.yaml's `souls_per_week`): by floor, from 1,
/// and difficulty, when the week of the last ends ([`crate::tower::week_end`]) and how many times
/// they came that week.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Souls(BTreeMap<usize, [Given; 3]>);

/// A floor's souls at a difficulty: the end of the week they last came and how many times they
/// came that week, kept as the pair. A record kept before the count, the week end alone, reads as
/// once that week.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Kept")]
struct Given(i64, u32);

/// [`Given`] as the store may hold it.
#[derive(Deserialize)]
#[serde(untagged)]
enum Kept {
    Counted(i64, u32),
    Once(i64),
}

impl From<Kept> for Given {
    fn from(kept: Kept) -> Self {
        match kept {
            Kept::Counted(week, times) => Self(week, times),
            Kept::Once(week) => Self(week, 1),
        }
    }
}

impl Souls {
    /// Whether floor `floor`'s souls at `difficulty` are due at `now`, given fewer than `per_week`
    /// times this week; counted when they are.
    pub fn take(&mut self, floor: usize, difficulty: Difficulty, now: i64, per_week: u32) -> bool {
        let given = &mut self.0.entry(floor).or_default()[difficulty as usize];
        if given.0 <= now {
            *given = Given(crate::tower::week_end(now), 0);
        }
        let due = given.1 < per_week;
        if due {
            given.1 += 1;
        }
        due
    }
}

/// A vault's lock as the client holds it: its 0x172 and its sign.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Lock {
    /// The keys it takes, each giving `loot` (f12).
    pub keys: Vec<String>,
    /// The loot item.
    pub loot: String,
    /// Each key's own loot item, by its place in `keys`, in place of `loot`: the Everdark Vault's
    /// (FACT, `chest_shadow_animated`'s 0x172 f12); a key past its end gives `loot`.
    pub loots: Vec<String>,
    /// Its sign's title and text (0xCE f0 and f1).
    pub sign: [String; 2],
    /// The members who may still open it (f4, its reserved list).
    pub reserved: Vec<EntityId>,
    /// Those shown opening it, with when they began (f10).
    pub opening: Vec<(EntityId, Instant)>,
    /// Those through (f11).
    pub opened: Vec<EntityId>,
}

/// What a floor's run's vault is at its difficulty (shadow_tower.yaml;
/// [`crate::pads::Pads::of_floor`]): its lock but its prefab's key and its members, its floor's
/// weekly souls and how many times a week they come, how near its player the client offers a key
/// to it, and how long after a begin trvd shows the opening.
#[derive(Debug, Clone, PartialEq)]
pub struct VaultKit {
    /// The lock.
    pub lock: Lock,
    /// The floor, from 1.
    pub floor: usize,
    /// The difficulty, its loot's.
    pub difficulty: Difficulty,
    /// The souls ([`Souls`]).
    pub souls: Vec<ItemStack>,
    /// How many of a member's openings a week pay the souls.
    pub souls_per_week: u32,
    /// The reach, in blocks.
    pub reach: f32,
    /// The answer.
    pub answer: Duration,
}

impl VaultKit {
    /// Floor `floor`'s (from 1) at `difficulty` of `tower`'s data; `None` for a floor it lacks.
    #[must_use]
    pub fn of(tower: &TowerData, floor: usize, difficulty: Difficulty) -> Option<Self> {
        let at = difficulty as usize;
        let row = tower.floors.get(floor.checked_sub(1)?)?;
        let lock = Lock {
            keys: vec![tower.keys[at].clone()],
            loot: row.loot[at].clone(),
            sign: tower.signs[at].clone(),
            ..Lock::default()
        };
        let souls = row.souls.iter();
        let souls = souls.map(|(soul, counts)| ItemStack::new(soul, counts[at]));
        let souls = souls.filter(|souls| souls.count > 0).collect();
        let (reach, answer) = (tower.vault.reach, tower.vault.answer_ms);
        let answer = Duration::from_millis(answer);
        Some(Self {
            lock,
            floor,
            difficulty,
            souls,
            souls_per_week: tower.souls_per_week,
            reach,
            answer,
        })
    }
}

/// The items a vault's lock takes at any difficulty: its prefab's key, the tower data's and the
/// Everdark Vault's ([`Instance::lock_invasion_vault`]). trvd's world host takes an interaction
/// naming one of these for a key's use, and no other.
pub(crate) fn keys(content: &WorldContent) -> Vec<String> {
    let vault = content.prefabs.get(content.data.prop_prefab(Prop::Vault));
    let own = vault
        .into_iter()
        .flat_map(|vault| vault.keys.iter().cloned());
    let everdark = crate::worlds::adventure2::colosseum().into_iter();
    own.chain(TowerData::builtin().keys.iter().cloned())
        .chain(everdark.flat_map(|colosseum| colosseum.lock.iter().map(|key| key.key.clone())))
        .collect()
}

/// The longest channel a key's use is taken to have (ours: against a bad item file).
const MAX_CHANNEL: f64 = 60.0;

/// A vault standing: its kit, the lock in it as it is now, its members by account with the entity
/// each is shown by, and the openings under way.
#[derive(Debug, Clone)]
pub(crate) struct Vault {
    kit: VaultKit,
    members: Vec<(AccountId, EntityId)>,
    openings: Vec<Opening>,
    /// A delve's (module docs).
    delve: bool,
    /// The power rank a member needs to use a key on it: a delve's zone's, 0 for none.
    rank: i64,
}

impl Vault {
    /// Whether an opening is under way.
    pub(crate) fn opening(&self) -> bool {
        !self.openings.is_empty()
    }

    /// Whether a member may still open it.
    pub(crate) fn waits(&self) -> bool {
        !self.kit.lock.reserved.is_empty()
    }
}

/// A member's opening under way: its session and entity, its key item, the loot it gives and the
/// interaction that uses it, its begin, how long the key channels, and whether the client ended the
/// use.
#[derive(Debug, Clone)]
struct Opening {
    session: SessionId,
    member: EntityId,
    key: EntityId,
    loot: String,
    counter: i64,
    began: Instant,
    channel: Duration,
    ended: bool,
}

/// A member through a vault: its loot is the registry's to drop, the key taken (with the quick
/// slots as the store keeps them, when they changed) its to note, the souls its to tell.
pub(crate) struct Opened {
    pub(crate) vault: EntityId,
    /// A delve's vault's (module docs): its loot is the delve's.
    pub(crate) delve: bool,
    pub(crate) session: SessionId,
    pub(crate) owner: EntityId,
    pub(crate) account: AccountId,
    pub(crate) at: [f32; 3],
    pub(crate) loot: String,
    pub(crate) floor: usize,
    pub(crate) difficulty: Difficulty,
    pub(crate) souls: Vec<ItemStack>,
    pub(crate) souls_per_week: u32,
    pub(crate) taken: InventoryUpdate,
    pub(crate) quick_slots: Option<serde_json::Value>,
}

impl Lock {
    /// The loot item the key `key` gives.
    #[must_use]
    pub fn loot_of(&self, key: &str) -> &str {
        let at = self
            .keys
            .iter()
            .position(|taken| taken.eq_ignore_ascii_case(key));
        let own = at.and_then(|at| self.loots.get(at));
        own.unwrap_or(&self.loot)
    }
}

impl Instance {
    /// Locks the vault `vault`, just spawned, for the players present; nothing outside a floor's
    /// run.
    pub(crate) fn lock_vault(&mut self, vault: EntityId) {
        let Some(mut kit) = self.pads().and_then(|pads| pads.vault()).cloned() else {
            return;
        };
        let content = self.content();
        let prefab = content.prefabs.get(content.data.prop_prefab(Prop::Vault));
        let own = prefab.map(|prefab| prefab.keys.clone()).unwrap_or_default();
        kit.lock.keys.splice(0..0, own);
        let present = self.sim.players.values();
        let members: Vec<(AccountId, EntityId)> = present
            .map(|player| (player.account, player.entity))
            .collect();
        kit.lock.reserved = members.iter().map(|&(_, member)| member).collect();
        let openings = Vec::new();
        let held = Vault {
            kit,
            members,
            openings,
            delve: false,
            rank: 0,
        };
        self.runs.vaults.insert(vault, held);
    }

    /// Locks the delve vault `vault`, just spawned, with `kit` for the players present (module
    /// docs): its prefab's keys beside the kit's; a member below power rank `rank` uses no key on
    /// it, which so stays in its bag.
    pub(crate) fn lock_delve_vault(
        &mut self,
        vault: EntityId,
        mut kit: VaultKit,
        (prefab, rank): (&str, i64),
    ) {
        let content = self.content();
        let own = content
            .prefabs
            .get(prefab)
            .map(|prefab| prefab.keys.clone());
        kit.lock.keys.splice(0..0, own.unwrap_or_default());
        let present = self.sim.players.values();
        let members: Vec<(AccountId, EntityId)> = present
            .map(|player| (player.account, player.entity))
            .collect();
        kit.lock.reserved = members.iter().map(|&(_, member)| member).collect();
        let held = Vault {
            kit,
            members,
            openings: Vec::new(),
            delve: true,
            rank,
        };
        self.runs.vaults.insert(vault, held);
    }

    /// Locks the Everdark Vault `vault`, just spawned by the Shadow Colosseum woken at `origin`,
    /// for the players in it (module docs; [`crate::invasions`]): each key of the data's `lock`
    /// opens it to its own loot item, its sign its prefab's, its reach and answer the tower vault's
    /// (the same lock, OBSERVED on this vault).
    pub(crate) fn lock_invasion_vault(&mut self, vault: EntityId, origin: [i32; 3]) {
        let Some(colosseum) = crate::worlds::adventure2::colosseum() else {
            return;
        };
        let prefab = self.content().prefabs.get(&colosseum.chest);
        let sign = prefab.and_then(|prefab| prefab.sign.as_deref());
        let first = |keys: &Vec<String>| keys.first().cloned().unwrap_or_default();
        let sign = sign.map(|(title, text)| [first(title), first(text)]);
        let members: Vec<(AccountId, EntityId)> = (self.players_in_dungeons(&[origin]).iter())
            .filter_map(|session| self.sim.players.get(session))
            .map(|player| (player.account, player.entity))
            .collect();
        let lock = Lock {
            keys: colosseum.lock.iter().map(|key| key.key.clone()).collect(),
            loots: colosseum.lock.iter().map(|key| key.loot.clone()).collect(),
            sign: sign.unwrap_or_default(),
            reserved: members.iter().map(|&(_, member)| member).collect(),
            ..Lock::default()
        };
        let rule = &TowerData::builtin().vault;
        let kit = VaultKit {
            lock,
            floor: 0,
            difficulty: Difficulty::Normal,
            souls: Vec::new(),
            souls_per_week: 0,
            reach: rule.reach,
            answer: Duration::from_millis(rule.answer_ms),
        };
        let held = Vault {
            kit,
            members,
            openings: Vec::new(),
            delve: false,
            rank: 0,
        };
        self.runs.vaults.insert(vault, held);
    }

    /// The player of `session`, who just came, takes its account's place among each vault's
    /// members, by its new entity.
    pub(crate) fn rejoin_vaults(&mut self, session: SessionId) {
        let Some(player) = self.sim.players.get(&session) else {
            return;
        };
        for held in self.runs.vaults.values_mut() {
            let mut members = held.members.iter_mut();
            let Some((_, member)) = members.find(|(account, _)| *account == player.account) else {
                continue;
            };
            let old = std::mem::replace(member, player.entity);
            let lock = &mut held.kit.lock;
            for shown in lock.reserved.iter_mut().chain(&mut lock.opened) {
                if *shown == old {
                    *shown = player.entity;
                }
            }
        }
    }

    /// The lock of the vault `vault`.
    pub(crate) fn lock_of(&self, vault: EntityId) -> Option<Lock> {
        Some(self.runs.vaults.get(&vault)?.kit.lock.clone())
    }

    /// The living player of `session` uses its item `item` at `now` with its interaction `counter`
    /// ([`crate::Registry::use_key`]): the first vault within its reach that takes the item and
    /// still holds the player among its members, not opening it, begins to open; `false` when none
    /// does.
    pub(crate) fn use_key(
        &mut self,
        session: SessionId,
        item: EntityId,
        counter: i64,
        now: Instant,
    ) -> bool {
        let player = self.sim.players.get(&session);
        let Some(player) = player.filter(|player| player.death.is_none()) else {
            return false;
        };
        let Some((_, _, slot)) = player.inventory.usable(item) else {
            return false;
        };
        let (key, member, at) = (&slot.item.prefab, player.entity, player.position);
        let power = player.stats.power_rank();
        let channel = self.content().items.get(key).and_then(|def| def.channel);
        let channel = Duration::from_secs_f64(channel.unwrap_or(0.0).clamp(0.0, MAX_CHANNEL));
        let place = &self.sim.ents.place;
        let found = self.runs.vaults.iter_mut().find(|(vault, held)| {
            let lock = &held.kit.lock;
            let near = place.get(vault).is_some_and(|place| {
                let [x, y, z] = place.at;
                at.distance_squared(Position::new(x, y, z)) <= f64::from(held.kit.reach).powi(2)
            });
            let takes = lock
                .keys
                .iter()
                .any(|taken| taken.eq_ignore_ascii_case(key));
            near && takes
                && power >= held.rank
                && lock.reserved.contains(&member)
                && held.openings.iter().all(|opening| opening.member != member)
        });
        let Some((_, vault)) = found else {
            return false;
        };
        let loot = vault.kit.lock.loot_of(key).to_owned();
        vault.openings.push(Opening {
            session,
            member,
            key: item,
            loot,
            counter,
            began: now,
            channel,
            ended: false,
        });
        true
    }

    /// The client of `session` ended its interaction `counter` at `now`
    /// ([`crate::Registry::end_key`]): an opening it began with it ends at the next tick, unless
    /// its channel is over within a tick (ours: a client that ends a use it completed); `false`
    /// when none does.
    pub(crate) fn end_key(&mut self, session: SessionId, counter: i64, now: Instant) -> bool {
        let openings = self.runs.vaults.values_mut();
        let mut openings = openings.flat_map(|held| &mut held.openings);
        let ended = openings.find(|opening| {
            (opening.session, opening.counter) == (session, counter)
                && now + TICK < opening.began + opening.channel
        });
        ended.map(|opening| opening.ended = true).is_some()
    }

    /// The vaults' openings due by `now`: shown, through with the key taken, or
    /// ended. Each changed lock is told to every player present, then each opener's loot item.
    pub(crate) fn tick_locks(&mut self, now: Instant) -> (Vec<Outgoing>, Vec<Opened>) {
        let (mut told, mut through) = (Vec::new(), Vec::new());
        for (&vault, held) in &mut self.runs.vaults {
            if held.openings.is_empty() {
                continue;
            }
            let place = self.sim.ents.place.get(&vault);
            let at = place.map_or([0.0; 3], |place| place.at);
            let before = held.kit.lock.clone();
            let lock = &mut held.kit.lock;
            for opening in std::mem::take(&mut held.openings) {
                let member = opening.member;
                let player = self.sim.players.get_mut(&opening.session);
                let player = player.filter(|player| player.entity == member && !opening.ended);
                let Some(player) = player else {
                    lock.opening.retain(|&(opener, _)| opener != member);
                    continue;
                };
                // A delve's goes through at the answer (module docs).
                let hold = if held.delve {
                    held.kit.answer
                } else {
                    opening.channel
                };
                if now < opening.began + hold {
                    let shown = lock.opening.iter().any(|&(opener, _)| opener == member);
                    if now >= opening.began + held.kit.answer && !shown {
                        lock.opening.push((member, opening.began));
                    }
                    held.openings.push(opening);
                    continue;
                }
                lock.opening.retain(|&(opener, _)| opener != member);
                let found = player.inventory.usable(opening.key);
                let found = found.map(|(kind, slot, _)| (kind, slot));
                let taken = found.map(|(kind, slot)| player.inventory.take(kind, slot, 1));
                if let Some(Ok(taken)) = taken {
                    lock.reserved.retain(|&reserved| reserved != member);
                    lock.opened.push(member);
                    let quick_slots = (!taken.quick_slots.is_empty())
                        .then(|| player.inventory.quick_slots_json());
                    through.push(Opened {
                        vault,
                        delve: held.delve,
                        session: opening.session,
                        owner: member,
                        account: player.account,
                        at,
                        loot: opening.loot.clone(),
                        floor: held.kit.floor,
                        difficulty: held.kit.difficulty,
                        souls: held.kit.souls.clone(),
                        souls_per_week: held.kit.souls_per_week,
                        taken,
                        quick_slots,
                    });
                }
            }
            if held.kit.lock != before {
                let lock = held.kit.lock.clone();
                told.extend(self.sim.to_all(&WorldEvent::LockChanged { vault, lock }));
            }
        }
        for opened in through.iter().filter(|opened| !opened.delve) {
            let item = WorldEvent::LootItemSpawned {
                entity: self.sim.ids.next(),
                prefab: opened.loot.clone(),
                owner: opened.owner,
                position: opened.at,
            };
            told.extend(self.to_all(&item));
        }
        (told, through)
    }
}
