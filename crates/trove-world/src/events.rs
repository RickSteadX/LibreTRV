//! Outgoing events, addressed to sessions.
//!
//! Every state change returns the events it causes as [`Outgoing`] values; troved encodes each one
//! for the session it names, once the wire messages are known (S7b for presence and chunks, S7c for
//! edits, cornerstones and class changes). An event never names a session of another instance.
//!
//! Who receives what:
//!
//! | Cause | Event | Recipients |
//! |---|---|---|
//! | join | [`WorldEvent::Joined`], then [`WorldEvent::PlayerSpawned`] per present player (a placed cornerstone shows in its plot's [`WorldEvent::PlotShown`]) | the newcomer |
//! | join | [`WorldEvent::PlayerSpawned`] | every other player |
//! | leave | [`WorldEvent::PlayerDespawned`] | every other player |
//! | move | [`WorldEvent::PlayerMoved`] | other players within the interest radius (and the mover, for players that just came into range) |
//! | a move into, within or out of a liquid ([`crate::liquids`]) | [`WorldEvent::LiquidChanged`], then the environment effect's [`WorldEvent::EffectRemoved`] and [`WorldEvent::EffectAdded`] | every player present, the mover included |
//! | a move or the tick: a spike a player touches, or acid that gives it its effect ([`crate::traps`]) | [`WorldEvent::PlayerHurt`] of [`crate::HitKind::Trap`]; acid's [`WorldEvent::EffectAdded`] before its first hit | every player present |
//! | the tick: the vanishing blocks due since a player first touched them ([`crate::traps`]) | one [`WorldEvent::BlocksChanged`] for all of them | every player present |
//! | the tick: a dungeon's clear switches its traps off and opens its gates, or the end of a part's quests opens that part's ([`crate::traps`]) | one [`WorldEvent::BlocksChanged`] for all of them | every player present |
//! | the tick: a run's last room cleared ([`crate::pads::Pads::of_floor`]) | [`WorldEvent::FloorCleared`], after the clear's props and traps | every player present |
//! | the tick, after the mobs': a woken dungeon's turret shoots, or its falling trap warns or drops ([`crate::traps`]) | the trap's [`WorldEvent::BlocksChanged`] when its cell changes, its shot's or bomb's [`WorldEvent::AbilityEntitySpawned`], then what its first sweep tells (below) | every player present |
//! | the tick, after the entities: the block converters ([`crate::converters`]) | one [`WorldEvent::BlocksChanged`] for the cells due back, then one per act, then a spike a player now stands on (the touch row) | every player present |
//! | class switch | [`WorldEvent::ClassChanged`] | every other player |
//! | block edit | [`WorldEvent::BlocksChanged`], then the [`WorldEvent::ObjectRemoved`] of the upkeep entity of a garden plant whose cell it took (crate::garden) | every other player; the removal to every player present |
//! | a hit of the block tool on blocks ([`crate::Registry::hit_blocks`]) or on placed objects ([`crate::Registry::hit_objects`]) | [`WorldEvent::BlockDamaged`] per block or object hit, player by player | every player present, the hitter included |
//! | the block tool takes a block away ([`crate::Registry::break_block`]) | [`WorldEvent::BlockDamaged`] with the rest of its health, then [`WorldEvent::BlocksChanged`] and a garden plant's upkeep entity's [`WorldEvent::ObjectRemoved`], as a block edit's | the hit to every player present, the change to every other player, the removal to every player present |
//! | a claim ([`crate::Registry::claim_plot`]): a move's pick-up, then the claim | the pick-up's rows (below), then [`WorldEvent::CornerstonePlaced`], [`WorldEvent::ObjectPlaced`] per fixture and per garden plant's upkeep entity | every player present, the owner included; each spawn to those that hold its column |
//! | the tick: a claim's layer steps (crate::cornerstone) | [`WorldEvent::BlocksChanged`] per step that changes a block (its client cannot know the saved content) | every player present, the owner included |
//! | the tick: a standing garden's sweep (crate::garden) | per cornerstone [`WorldEvent::ObjectPlaced`] of each sprouted garden plant's upkeep entity, then one [`WorldEvent::BlocksChanged`] of the sprouts grown and one [`WorldEvent::PlantsChanged`] of the garden plants rolled or withered | the change to every player present, the rest to every player present that holds the lot's column |
//! | [`crate::Registry::water`], [`crate::Registry::finish_hold`] (crate::garden) | one [`WorldEvent::PlantsWatered`] of the garden plants watered; the Insta-Grower's as the sweep's | every player present that holds the lot's column |
//! | [`crate::Registry::harvest`] (crate::garden) | one [`WorldEvent::PlantsHarvested`] of the garden plants harvested, then each one's loot as [`crate::Registry::drop_loot`]'s | every player present; the loot as a drop's |
//! | the tick: the claim's plot turns ready, then the lot's chunks are relit | [`WorldEvent::CornerstoneReady`], then [`WorldEvent::CornerstoneLit`] per chunk | every player present that holds the plot's column |
//! | a pick-up (leave, [`crate::Registry::remove_cornerstone`]), admin reset | [`WorldEvent::CornerstoneRemoved`], [`WorldEvent::ObjectRemoved`] per fixture and per garden plant's upkeep entity, then [`WorldEvent::BlocksChanged`] | every player present, the owner included |
//! | the owner's cornerstone settings ([`crate::Registry::set_cornerstone_settings`]): the damage setting, then for another slot a pick-up and a claim of the same plot | [`WorldEvent::CornerstoneDamage`], then the rows of a pick-up and a claim | every player present (troved shows the plot's part to those who hold its column); as those rows |
//! | a slot cleared ([`crate::Registry::clear_cornerstone_slot`]) while it stands | the rows of a pick-up and a claim of the same plot | as those rows |
//! | admin stamp, taking it back | [`WorldEvent::BlocksChanged`] | every player present, the admin included |
//! | object placed (by a player, an admin, a stamp) | [`WorldEvent::ObjectPlaced`] | every player present that holds its map column ([`crate::Instance::has_column`]), the one who acted included (its client does not spawn the object itself) |
//! | object removed (by a player, an admin, an admin reset) | [`WorldEvent::ObjectRemoved`] | every player present |
//! | mobs spawned ([`crate::Registry::spawn_mobs`]) | [`WorldEvent::MobSpawned`] per mob, its own effects' mods in it, then what they and its zone spawn's effects did at its birth and [`WorldEvent::MobHealth`] where its health is not its spawn's (where those zone spawn's effects changed it, a transform period on) | every player present, the spawner included |
//! | a `WorldHealth` mob born or removed: after the births of a spawn, the removals of a despawn, and last at the tick | [`WorldEvent::WorldHealthMobs`] | every player present |
//! | mobs activated ([`crate::Registry::activate_mobs`]) | [`WorldEvent::MobActivated`] per mob | the players told of their births who are still present |
//! | a Pinnacle's Titan born ([`crate::skulls`]) | [`WorldEvent::MobSpawned`], [`WorldEvent::MobAwoke`]; at the next tick its [`WorldEvent::MobActivated`] before its first think | every player present |
//! | a player who comes after mobs' births ([`crate::Registry::show_mobs`]) | per live mob [`WorldEvent::MobSpawned`], [`WorldEvent::MobActivated`], then [`WorldEvent::MobMoved`], [`WorldEvent::MobState`], a fighting shooter's [`WorldEvent::MobPace`] and [`WorldEvent::MobCast`], [`WorldEvent::MobHealth`] and [`WorldEvent::MobPartsLost`] where it moved, is not idle, has its slows on, its health is not its spawn's or it lost parts; last [`WorldEvent::WorldHealthMobs`] when it lists any | that player |
//! | mobs despawned ([`crate::Registry::despawn_mobs`]) | [`WorldEvent::AbilityEntityGone`] per entity they cast, then [`WorldEvent::MobRemoved`] per mob | the players told of the entity's birth who are still present; every player present |
//! | a strike ([`crate::Registry::strike`]) | [`WorldEvent::MobHit`] per mob hit, then [`WorldEvent::PlayerHurt`] (and [`WorldEvent::PlayerDied`] after it, or [`WorldEvent::Knockout`] with deaths off) per player hit, last [`WorldEvent::MobPartsLost`] per mob its hits took parts off | every player present, the attacker included |
//! | the tick ([`crate::Registry::tick`]): mobs | what the mobs do ([`WorldEvent::MobMoved`], [`WorldEvent::MobPosition`], [`WorldEvent::MobPlaced`], [`WorldEvent::MobPushed`], [`WorldEvent::MobTurned`], [`WorldEvent::MobState`], [`WorldEvent::MobAttack`], [`WorldEvent::MobPace`], [`WorldEvent::MobCast`], [`WorldEvent::MobHealed`], [`WorldEvent::MobCooled`]) in mob order, then what their played states' keys change of their pace and turn ([`WorldEvent::MobSheetChanged`], [`WorldEvent::MobAiFlags`]), then per bullet they shoot [`WorldEvent::BulletFired`] and what its first sweep tells (the row "a shot fired"), [`WorldEvent::MobRemoved`] for the dead ones due, then [`WorldEvent::PlayerHurt`] (and [`WorldEvent::PlayerDied`] after it) per swing that lands | every player present |
//! | the tick: ability entities, after the mobs and before health and wear ([`crate::ability_entities`]) | the births of the spawns the damage over time's hits asked for, then each entity's part in id order, an entity born at this tick doing nothing until the next (the rows on ability entities below) | as below |
//! | the tick: health and wear | [`WorldEvent::HealthRegenerated`] per player whose health came back, then [`WorldEvent::BlockRegrown`] per regrown block | every player present |
//! | a strike's kill of a mob | [`WorldEvent::ExperienceGained`] for the killer after the kill's [`WorldEvent::MobHit`] | every player present |
//! | the tick: deaths | [`WorldEvent::RespawnAllowed`] per dead player whose tuning.yaml's `combat.respawn_delay_ms` ran out, but a Pinnacle's | that player |
//! | the tick: a Pinnacle's dead ([`crate::skulls`]) | [`WorldEvent::PlayerTaken`] per dead player taken to its room's arrival, then its [`WorldEvent::PlayerRespawned`] when it is raised, a tick or more later | every player present |
//! | the tick, last: the players' interactions ([`crate::abilities`]), player by player | the queue's and the cooldowns' events, as the rows on ability input below say | as below |
//! | the tick, after the interactions: the parts the tick's hits took off a mob or a player's minion, a birth's below their shares or a death's (crate::mobs) | [`WorldEvent::MobPartsLost`] per mob or minion | every player present; a minion's, those told of its birth |
//! | a respawn ([`crate::Registry::respawn`]) | [`WorldEvent::PlayerRespawned`], then its worn items' effects ([`crate::Registry::wear`], the rows on effects) | every player present, the respawned one included |
//! | a player's placed objects at its entry ([`crate::Registry::show_objects`]) | [`WorldEvent::PlotShown`] per plot, then [`WorldEvent::ObjectPlaced`] per placed object, in the columns it holds | that player |
//! | streaming ([`crate::Registry::columns_due`]) | [`WorldEvent::ColumnsDue`], then [`WorldEvent::PlotShown`] and [`WorldEvent::ObjectPlaced`] per plot and placed object in those columns | that player |
//! | a protection switch's re-send ([`crate::Registry::resend_due`]) | [`WorldEvent::ColumnsDue`], then [`WorldEvent::PlotShown`] and [`WorldEvent::ObjectPlaced`] per plot and placed object in those columns | that player |
//! | loot given ([`crate::Registry::drop_loot`]) | [`WorldEvent::LootCollected`] per stack that went in | every player present, the owner included |
//! | loot given ([`crate::Registry::drop_loot`]) | [`WorldEvent::InventoryChanged`] with every slot it filled | the owner |
//! | loot given | [`WorldEvent::InventoryChanged`] with the slots of the containers others are shown, when there are any | every other player present |
//! | loot given that waits (gear, gems, no room) | [`WorldEvent::LootSpawned`] per cube | every player present, the owner included |
//! | a chest's, a wave's or a vault's loot whose rolls name a find ([`crate::loot_tags`]) | after its loot, [`WorldEvent::ItemFound`] per find | the owner |
//! | a dungeon chest broken ([`crate::Registry::tick`] and the hits) | after its loot, [`WorldEvent::ChestBroken`] | the player whose chain broke it |
//! | a player's ally chosen or taken away ([`crate::Registry::set_ally`]), its player's leaving; an attached familiar's at a class switch ([`crate::Registry::switch_familiar`]) | [`WorldEvent::AllyGone`] of the old one, [`WorldEvent::AllySpawned`] of the new | every player present |
//! | an ally follows its player (the tick) | [`WorldEvent::AllyMoved`] at each start, turn, change of pace, stop and catch-up | every player present |
//! | a player's `Loot` ([`crate::Registry::loot`]) | [`WorldEvent::LootPickedUp`] per cube looted, then [`WorldEvent::InventoryChanged`] as for loot given | every player present; the change as for loot given |
//! | a loot cube's flight is over, or a waiting cube's lifetime or its owner's presence (the world's tick, [`crate::Registry::tick`]) | [`WorldEvent::LootGone`] | every player present |
//! | a 0x1D4's drop ([`crate::effects`]), then its cubes' pick-up by the server (the tick), each with its item's effects | [`WorldEvent::LootSpawned`] per cube per player near, then [`WorldEvent::LootPickedUp`] and [`WorldEvent::LootGone`] | every player present |
//! | a 0x156 on a player begins or ends ([`crate::effects`]) | [`WorldEvent::PlayerResized`] | every player present |
//! | a 0x156 on a minion begins or ends ([`crate::effects`]) | [`WorldEvent::Scaled`] | the players told of it |
//! | a player's collected loot, tuning.yaml's `loot.notice_after_ms` after its first item (the tick) | [`WorldEvent::LootNoticed`] | that player |
//! | a vault's opening shown, through or ended ([`crate::locks`], the tick) | [`WorldEvent::LockChanged`]; through, [`WorldEvent::LootItemSpawned`], then the key's [`WorldEvent::InventoryChanged`] and the loot as for loot given, then [`WorldEvent::VaultOpened`] | every player present; the change and the last to the opener |
//! | a player's inventory request ([`crate::Registry::inventory_request`]) | [`WorldEvent::InventoryChanged`] with every slot it changed | that player |
//! | a player's inventory request | [`WorldEvent::InventoryChanged`] with the slots of the containers others are shown, when there are any | every other player present |
//! | a player's stats change ([`crate::stats`]: a class switch, a level up) | [`WorldEvent::StatsChanged`] | every player present, that player included |
//! | an equip, an unequip ([`crate::gear`]) or an inventory change of the active class's gear slots | [`WorldEvent::EquipmentChanged`], in place of [`WorldEvent::InventoryChanged`] | every player present: the player every changed slot, the others the containers they are shown |
//! | a player's power rank changes | [`WorldEvent::PowerRankChanged`], after the [`WorldEvent::StatsChanged`] that changed it | that player |
//! | an ability input ([`crate::Registry::ability_input`]) or the tick's queue ([`crate::abilities`]): an ability starts or ends; a teleport's, a charge's or a leap's target; a leap's jump | [`WorldEvent::InteractionStarted`], [`WorldEvent::InteractionEnded`]; [`WorldEvent::DashAimed`]; [`WorldEvent::DashLeapt`] | every other player present |
//! | an ability input or the tick's interactions: a cancel, a refusal, or a queued begin cleared (an Other, the owner's death) | [`WorldEvent::InteractionCancelled`] | the owner alone, or every player present, as its `to` says |
//! | an ability input or the tick's queue: a spend, a cooldown's start | [`WorldEvent::EnergySet`], [`WorldEvent::CooldownStarted`], or [`WorldEvent::CooldownChanged`] for a charge spent on a live entry | the owner |
//! | an ability input or the tick's queue: a summon's cast modifiers added or removed | [`WorldEvent::StatsChanged`] | every player present, that player included |
//! | the tick: cooldowns, after the queue | [`WorldEvent::CooldownCompleted`] per completion, [`WorldEvent::CooldownChanged`] per wrap of what a change left at 0 | the owner |
//! | an effect's 0x22C ([`crate::effects`]) | [`WorldEvent::CooldownChanged`] per entry with time left | the owner |
//! | a fuel pool's change ([`crate::fuel`]): a 0x20C's start, a hit's landing, a shot, the tick's, a class switch's resets | [`WorldEvent::FuelChanged`] | every player present |
//! | a fuel pool's quiet drop at a class switch ([`crate::fuel`]) | [`WorldEvent::FuelDropped`] | every player present |
//! | a player's first held no-ride (0x300) added, its last ended by any path ([`crate::effects`]) | [`WorldEvent::RideBlocked`] | that player |
//! | a class switch's cooldowns ([`crate::Registry::switch_cooldowns`]) | [`WorldEvent::CooldownCompleted`] per pending one, then [`WorldEvent::CooldownStarted`] per slot | the owner |
//! | an effect applied ([`crate::effects`]): added or refreshed, a server-only kind told nothing | [`WorldEvent::EffectAdded`] then the mods' [`WorldEvent::EffectStatsChanged`] on a player or [`WorldEvent::MobSheetChanged`] on a mob; [`WorldEvent::EffectRefreshed`] | every player present; of a refresh, its `ResetActivationTime`, an effect RPC of mode 1, goes on a player holder to that player alone (INFERRED, troved's host splits it), and alone of one the server put on a player (OBSERVED, gaps step G3) |
//! | an effect's end: its expiry or its holder's death at the tick, a held 0x5C's with s1.f6 at the tick after its holder's begin, a trigger's with f20 at any end of the use it heard begin, a class switch's, a worn item's, once taken off ([`crate::Registry::wear`]) | [`WorldEvent::EffectRemoved`] then the mods' change; nothing for a dead mob's, a gone holder's or a leaving player's | every player present |
//! | a player who comes later ([`crate::effects`], the join and [`crate::Registry::show_mobs`]) | per effect a player present holds, [`WorldEvent::EffectAdded`] then its mods' [`WorldEvent::EffectStatsChanged`], after the players present and the cornerstones; per live mob, after its activation, [`WorldEvent::EffectAdded`] per effect, then one [`WorldEvent::MobSheetChanged`] with every effect entry | that player |
//! | a hit that takes no health on the engine's path, an effect's, a bullet's or an explosion's, or one a shield took to nothing on any path ([`crate::combat`]); today's path keeps a hit of 0 as a hit | [`WorldEvent::NothingDealt`] in place of [`WorldEvent::MobHit`] or [`WorldEvent::PlayerHurt`]; nothing for a mob's | the attacker's player alone |
//! | a hit a damage modifier that shows scaled ([`crate::effects`]) | [`WorldEvent::DamageModified`], before the hit's events | every player present |
//! | a mob's leap ([`crate::mobs`]): its jump | [`WorldEvent::MobLeapt`], then its [`WorldEvent::MobMoved`] | every player present |
//! | a stun's start and end on a mob ([`crate::effects`]); a later arrival's show of a stunned mob | [`WorldEvent::MobAiFlags`], beside the stun's [`WorldEvent::EffectAdded`] and [`WorldEvent::MobSheetChanged`] | every player present; the arrival |
//! | an effect hit's landing ([`crate::effects`]): at the tick, after the effects' ends, a damage over time's ticks and end hits; at an apply, the start hits of the damage over time it adds; at the first of the two, a class switch's end hits; at both, the start hits of the effects their f16 adds | [`WorldEvent::MobHit`] or [`WorldEvent::PlayerHurt`] in the effect form, or [`WorldEvent::NothingDealt`]; [`WorldEvent::ExperienceGained`] for a kill; the effects their f16 applies; at the tick the births of the spawns their f16 asks for come after the mobs' events ([`WorldEvent::AbilityEntitySpawned`], the row "the tick: ability entities"), at an apply as its caller makes them (the rows below) | as for a strike |
//! | a shot fired ([`crate::ability_entities`]): a player's, each shot an ability input ([`crate::Registry::ability_input`]) or the tick's queue lets through, as it is recorded ([`crate::abilities`]); a mob's, at the tick (above) | [`WorldEvent::BulletFired`], then what its first sweep tells (the hits, block contacts and a fall below y −10, below) | every player present (a player's shot: the owner included) |
//! | an ability entity's birth (a 0x11A's spawn: a self-cast's effects', a hit's effect's, a damage over time's hit's at the tick, a birth effect's; a projectile's impact; a summon) | [`WorldEvent::AbilityEntitySpawned`] with the effects it holds from its birth, then what its 0x162 took away, what its birth's other effects and spawns tell, then a projectile's first sweep | every player present |
//! | a projectile's sweep (at its birth and at the tick) or an explosion's or a beam's hit (the tick) | per target [`WorldEvent::MobHit`] or [`WorldEvent::PlayerHurt`] (with [`WorldEvent::PlayerDied`], or [`WorldEvent::Knockout`] with deaths off) of [`crate::HitKind::Shot`] (a mob's bullet's, on players alone, and what its chain casts, of [`crate::HitKind::Mob`]; a trap's, on players alone, of [`crate::HitKind::Trap`] in the effect form, a trap's blast's in the direct form naming the blast), the projectile's and the area hit's form, or [`WorldEvent::NothingDealt`] (a chest's: [`WorldEvent::PropHit`]), nothing for a hit of damage type −1, and nothing at all, nor its effect, for a type-4 hit of a classless caster; then what its effect (f16) and that effect's spawns tell; then a kill's [`WorldEvent::ExperienceGained`]; then a mob's or a trap's bullet's, or what a mob's chain cast, [`WorldEvent::BulletStopped`] where it stops, to the players told of its birth who are still present, or a projectile's impact's birth; a 0x22A's turn is its [`WorldEvent::BulletTurned`], to the same players, after the contacts of the first sweep at or past its time. A level up is restatted after the tick's or the input's events ([`crate::Registry::tick`], [`crate::Registry::ability_input`]: [`WorldEvent::StatsChanged`], [`WorldEvent::PowerRankChanged`]), then a broken chest's loot ([`WorldEvent::LootSpawned`]) | every player present; [`WorldEvent::NothingDealt`] as above; the restat as the rows on stats say |
//! | a projectile's block contact (its sweep) or an explosion's or a beam's block pass (the tick, after its target hits) with `DamageParameters` f31 above 0, the block tool's gates letting it ([`crate::ability_entities`]) | [`WorldEvent::BlockDamaged`]; [`WorldEvent::BlockWornOut`] when it wore the block out | every player present; the worn-out block to the hitter's player alone |
//! | the tick, after the chests' loot: each player's crafting histories whose timepoint passed ([`crate::crafting`]) | [`WorldEvent::CraftingReset`] | that player |
//! | the tick, after the resets: each player's craft ([`crate::Registry::begin_craft`]); its interrupt ([`crate::Registry::interrupt_craft`]) | [`WorldEvent::CraftStarted`] at the first tick after its request, then [`WorldEvent::Crafted`] at each tick that made items and at its end, with the slots they changed and what the host grants; at an interrupt the items due, then the end | that player; the slots of the containers others are shown as [`WorldEvent::InventoryChanged`] to every other player present |
//! | a forge window's preview ([`crate::Registry::preview_upgrade`]), and an upgrade of the item it shows ([`crate::Registry::upgrade_item`]) | [`WorldEvent::UpgradePreviewed`], after the upgrade's | that player |
//! | a gem's upgrade ([`crate::Registry::upgrade_item`]) | [`WorldEvent::UpgradeFinished`], before the upgrade's | that player |
//! | a lockbox's open ([`crate::Registry::open_box`]) | [`WorldEvent::LockboxRefused`], or [`WorldEvent::LockboxOpened`] with the open's slots | that player; the slots of the containers others are shown as [`WorldEvent::InventoryChanged`] to every other player present |
//! | a boost's use ([`crate::Registry::use_boost`]) | [`WorldEvent::BoostUsed`] with its slots, then its effect's add (the rows on effects) | that player; every other player present, with the slots of the containers others are shown as [`WorldEvent::InventoryChanged`] |
//! | a ring box's use ([`crate::Registry::use_ring_box`]) | [`WorldEvent::BoxUsed`] with its cube and slots; [`WorldEvent::LootCollected`] of the cube | that player; every other player present, with the slots of the containers others are shown as [`WorldEvent::InventoryChanged`] |
//! | a Loot Collector's collect ([`crate::Registry::deconstruct`]) or Buy Back ([`crate::Registry::buy_back`]) | [`WorldEvent::Deconstructed`] with every slot it changed and the records it added or dropped, then [`WorldEvent::DeconstructFailed`] when an item failed, or [`WorldEvent::BuyBackFailed`] when a record failed | that player; the slots of the containers others are shown as [`WorldEvent::InventoryChanged`] to every other player present |
//! | a heal that restores health, a 0x1D6's add or a projectile's friendly hit ([`crate::effects`], [`crate::ability_entities`]), its effects first; on a player its energy | [`WorldEvent::Healed`], then [`WorldEvent::Scaled`] when a 0x2BC its target holds moved far enough; [`WorldEvent::EnergySet`] | every player present; the player alone |
//! | a minion's birth, a spawn of a creature prefab ([`crate::ability_entities`]); its first tick | [`WorldEvent::MinionSpawned`], a lure's then the [`WorldEvent::MobState`] of each mob it pulls, then [`WorldEvent::AbilityEntityGone`] per minion its 0x162 took away, then what its birth's effects and spawns tell; [`WorldEvent::MinionActivated`] or a walker's [`WorldEvent::WalkerActivated`] | every player present; the players told of its birth who are still present |
//! | a minion's tick: a text key of the state a 0x2BA plays on it ([`crate::ability_entities`]) | what the key's effect's apply tells (the rows on effects) | as there |
//! | an ability entity's tick: its 0x158's pulse ([`crate::ability_entities`]) | per hostile in its shape what its effect's apply tells (the rows on effects); a trap's on a player hits of [`crate::HitKind::Trap`] in the effect form | as there |
//! | a walking minion's tick after its first ([`crate::ability_entities`]) | what it does: [`WorldEvent::WalkerState`], [`WorldEvent::MobMoved`], [`WorldEvent::MobPosition`], [`WorldEvent::MobVelocity`], [`WorldEvent::MobTurned`], [`WorldEvent::MinionCooled`], [`WorldEvent::MinionUsed`], its use's [`WorldEvent::MobCast`], then what its hits tell (as a projectile's sweep's) | the players told of its birth who are still present; its hits as there |
//! | a turret minion's tick after its first ([`crate::ability_entities`]) | its volleys' [`WorldEvent::BulletFired`] and what their first sweeps tell, then [`WorldEvent::MinionTargeted`] on a new target, [`WorldEvent::MinionTurned`], [`WorldEvent::MinionUsed`] | every player present; the turret's own, the players told of its birth who are still present |
//! | the tick: a bullet or an ability entity goes; a projectile's sweep: it falls below y −10; its caster's leave or its mob's `!despawn` | [`WorldEvent::AbilityEntityGone`] | the players told of its birth who are still present |
//!
//! The acting player learns the outcome of its own edit, move or class switch from the return
//! value, not from an event.
//!
//! Every entity id the registry hands out comes from one counter, [`EntityIds`]: players who join
//! without an id of the host's, placed objects the first time a player is shown them
//! ([`crate::ObjectView::entity`]), spawned mobs and their abilities
//! ([`crate::Registry::spawn_mobs`]) and whatever the host draws itself
//! ([`crate::Registry::next_entity_id`]).

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use trove_store::{AccountId, ObjectId, WorldId, WorldKind};

use crate::block::Block;
use crate::class::ClassId;
use crate::combat::HitKind;
use crate::cornerstone::PlotView;
use crate::geom::{BlockPos, Position, Rotation};
use crate::inventory::InventoryUpdate;
use crate::liquids::Liquid;
use crate::mobs::{MobState, MobView};
use crate::objects::ObjectView;
use crate::progress::Progress;
use crate::provisional;
use crate::stats::StatChange;

/// troved's handle for one connected client. Opaque to this crate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionId(pub u64);

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// An entity id, never 0 ([`crate::provisional::FIRST_ENTITY_ID`]): a player's, a placed
/// object's, or one the host drew for an entity of its own. The registry's ids come from one
/// counter ([`EntityIds`]), so they are unique across its worlds. A player gets a new id in every
/// instance it joins: the counter's next one, or the one the host chose
/// ([`crate::PlayerSeed::entity`]; troved draws those from the same counter).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntityId(pub u64);

impl fmt::Display for EntityId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

/// The one counter of entity ids a registry hands out ([`crate::Registry::new`]), each once.
///
/// A clone shares the counter, so a host can draw ids where the registry does not run: troved
/// gives each player its id, and those of the entities its own entity embeds, at the world login,
/// before the player enters (module docs). The counter starts above every id the host gives
/// entities of its own (troved: above every id its hub entry uses) and does not run out in
/// practice: it holds 2^64 ids.
#[derive(Clone, Debug)]
pub struct EntityIds(Arc<AtomicU64>);

impl EntityIds {
    /// Ids from `first` on, and never below [`provisional::FIRST_ENTITY_ID`].
    pub fn new(first: u64) -> Self {
        Self(Arc::new(AtomicU64::new(
            first.max(provisional::FIRST_ENTITY_ID),
        )))
    }

    /// The next id.
    pub fn next(&self) -> EntityId {
        EntityId(self.0.fetch_add(1, Ordering::Relaxed))
    }

    /// The next id, with the id after it drawn too and handed to nothing: the id + 1 a
    /// projectile's hits and an ability entity's birth effects carry as their source, which names
    /// no entity (OBSERVED, docs/research/abilities-icemage.md section 3.6;
    /// [`crate::ability_entities`]).
    pub(crate) fn next_with_spare(&self) -> EntityId {
        EntityId(self.0.fetch_add(2, Ordering::Relaxed))
    }

    /// The next id, or `None` once the counter is at its end.
    pub(crate) fn try_next(&self) -> Option<EntityId> {
        let mut next = self.0.load(Ordering::Relaxed);
        loop {
            let after = next.checked_add(1)?;
            match self
                .0
                .compare_exchange_weak(next, after, Ordering::Relaxed, Ordering::Relaxed)
            {
                Ok(_) => return Some(EntityId(next)),
                Err(now) => next = now,
            }
        }
    }

    /// Whether the counter is at its end.
    pub(crate) fn exhausted(&self) -> bool {
        self.0.load(Ordering::Relaxed) == u64::MAX
    }

    /// Moves the counter past `id`, an id the host chose, so that no later id equals it.
    pub(crate) fn skip_past(&self, id: EntityId) {
        self.0.fetch_max(id.0.saturating_add(1), Ordering::Relaxed);
    }
}

/// One block that now holds a different value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BlockChange {
    /// Where.
    pub pos: BlockPos,
    /// The block now visible there.
    pub block: Block,
}

/// A damage over time's hit a refresh grew, each value where it changed (FACT `FUN_140669c90`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GrownHit {
    /// Its field of the 0x138's s1: 1 the start's, 2 the end's, 3 the tick's.
    pub hit: u64,
    /// Its `DamageParameters` f12, the stat's factor.
    pub factor: Option<f32>,
    /// Its f32, the flat amount.
    pub flat: Option<i64>,
}

/// A player's minion its owner's skin may dress ([`WorldEvent::MobPartsLost`]): troved finds its
/// pieces in that dressing, from key 0 as at its birth, where the prefab's rig holds none of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dressed {
    /// Its owner, whose worn skin dresses it.
    pub owner: EntityId,
    /// Its skeleton, 0x50 f0.
    pub skeleton: String,
    /// The attach points of every part off, those just lost too.
    pub off: Vec<String>,
}

/// What other players see of a player.
#[derive(Clone, Debug, PartialEq)]
pub struct PlayerView {
    /// Entity id in this instance.
    pub entity: EntityId,
    /// Local account id (safe to log; never a Glyph id).
    pub account: AccountId,
    /// In-game display name, when known (never an email: trove-store refuses `@` in names).
    pub name: Option<String>,
    /// Current class.
    pub class: ClassId,
    /// Current position.
    pub position: Position,
    /// Current facing.
    pub rotation: Rotation,
    /// When its last movement arrived, if it has moved since it came or was put somewhere.
    pub moved_at: Option<std::time::Instant>,
}

/// A replication event (see the module table for recipients).
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum WorldEvent {
    /// The recipient joined this world: its own entity, where it stands and its class.
    Joined {
        /// The world.
        world: WorldId,
        /// Hub or adventure.
        kind: WorldKind,
        /// The recipient's entity id.
        entity: EntityId,
        /// Where the recipient appears.
        position: Position,
        /// Its facing.
        rotation: Rotation,
        /// Its class.
        class: ClassId,
    },
    /// Another player is present.
    PlayerSpawned(PlayerView),
    /// A player left the instance.
    PlayerDespawned {
        /// Its entity id.
        entity: EntityId,
    },
    /// A player moved or turned.
    PlayerMoved {
        /// Its entity id.
        entity: EntityId,
        /// New position.
        position: Position,
        /// New facing.
        rotation: Rotation,
    },
    /// A player switched class.
    ClassChanged {
        /// Its entity id.
        entity: EntityId,
        /// The new class.
        class: ClassId,
    },
    /// Blocks changed, in position order.
    BlocksChanged(Vec<BlockChange>),
    /// Garden plants' bodies changed in place (crate::garden), each with its state (R10) when
    /// that changed.
    PlantsChanged(Vec<(BlockPos, Option<u32>)>),
    /// Garden plants were watered (crate::garden): their bodies changed, and their data words
    /// with the state, which each has when it changed.
    PlantsWatered(Vec<(BlockPos, Option<u32>)>),
    /// Garden plants were harvested (crate::garden): their cells, their data words changed with
    /// their bodies, each with its state since.
    PlantsHarvested(Vec<(BlockPos, Option<u32>)>),
    /// A cornerstone is placed on a plot, its plot under construction until
    /// [`WorldEvent::CornerstoneReady`]; its blocks follow layer by layer.
    CornerstonePlaced {
        /// The plot's entity id.
        plot: EntityId,
        /// Owner's account.
        owner: AccountId,
        /// The plot it stood on before, when the claim moved it.
        moved_from: Option<EntityId>,
    },
    /// A claim's plot is ready: its owner may build.
    CornerstoneReady {
        /// The plot's entity id.
        plot: EntityId,
    },
    /// A chunk of a ready plot's column is relit.
    CornerstoneLit {
        /// The plot's entity id.
        plot: EntityId,
        /// The chunk's index in the column, from the bottom.
        chunk: u32,
    },
    /// A placed cornerstone's owner made it damageable or not: whether the owner's hits of every
    /// damage type pass in its lot ([`crate::CornerstoneSettings::damageable`]).
    CornerstoneDamage {
        /// The plot's entity id.
        plot: EntityId,
        /// The cornerstone's owner.
        owner: AccountId,
        /// Whether it is damageable now.
        damageable: bool,
    },
    /// A cornerstone was picked up, its plot free again; its blocks reverted in the accompanying
    /// [`WorldEvent::BlocksChanged`].
    CornerstoneRemoved {
        /// The plot's entity id.
        plot: EntityId,
        /// Owner's account.
        owner: AccountId,
        /// Whether a claim moves it (its [`WorldEvent::CornerstonePlaced`] follows).
        part_of_move: bool,
    },
    /// A placed object is there for the recipient: just placed, there when the recipient entered
    /// ([`crate::Registry::show_objects`]), or in a map column it was just sent
    /// ([`WorldEvent::ColumnsDue`]); with the entity id it is shown with
    /// ([`ObjectView::entity`]).
    ObjectPlaced(ObjectView),
    /// A plot is there for the recipient, as it stands: there when the recipient entered
    /// ([`crate::Registry::show_objects`]) or in a map column it was just sent
    /// ([`WorldEvent::ColumnsDue`]).
    PlotShown(PlotView),
    /// A placed object went away.
    ObjectRemoved {
        /// Its id.
        id: ObjectId,
        /// The cell it stood on.
        cell: BlockPos,
        /// The entity id it was shown with ([`ObjectView::entity`]); `None` when it was never
        /// shown, so that no client holds it.
        entity: Option<EntityId>,
    },
    /// What the recipient has seen of its adventure world changed, or it entered one
    /// ([`crate::explored`]): each region whole, `WORLD_ZONE_STATE`.
    Explored {
        /// The regions, each with all of its cells.
        regions: Vec<crate::explored::Region>,
    },
    /// A dungeon's prop is there for the recipient: a cleared dungeon's chest or completion
    /// portal ([`crate::dungeon_runs`]), as it appeared or for a player who comes later.
    PropSpawned {
        /// Its entity id.
        entity: EntityId,
        /// What it is.
        prop: crate::dungeon_runs::Prop,
        /// Where it stands.
        position: [f32; 3],
        /// A chest's hits left ([`crate::WorldContent::chest_health`]); 0 for a portal, or a
        /// chest whose prefab gives no health.
        health: u8,
        /// A Cursed Skulls totem's quest ([`WorldEvent::QuestShown`]), which the client looks up
        /// at the Loot key or a hit; `None` for another prop.
        quest: Option<EntityId>,
        /// A vault's lock ([`crate::locks`]); `None` for another prop.
        lock: Option<crate::locks::Lock>,
    },
    /// A vault's lock changed ([`crate::locks`]): a member is shown opening it, through, or no
    /// longer opening it.
    LockChanged {
        /// The vault.
        vault: EntityId,
        /// Its lock now.
        lock: crate::locks::Lock,
    },
    /// A vault's loot item came into being for the member who opened it ([`crate::locks`]), its
    /// tags' loot dropped beside it.
    LootItemSpawned {
        /// Its entity id.
        entity: EntityId,
        /// Its prefab.
        prefab: String,
        /// The member's entity, its owner.
        owner: EntityId,
        /// Where it stands.
        position: [f32; 3],
    },
    /// The recipient is through a floor's vault ([`crate::locks`]): the host gives it the floor's
    /// souls there on its first opening of the week ([`crate::locks::Souls`]).
    VaultOpened {
        /// The floor, from 1.
        floor: usize,
        /// Its difficulty.
        difficulty: crate::tower::Difficulty,
        /// The souls.
        souls: Vec<crate::loot::ItemStack>,
        /// Where the vault stands.
        at: [f32; 3],
    },
    /// A Cursed Skulls totem's quest is there for the recipient, not started ([`crate::skulls`]):
    /// once its totem may start, or for a player who comes later. Without it the client refuses
    /// the totem's Loot key and hits itself (FACT, `FUN_14082d200`).
    QuestShown {
        /// The quest's entity.
        quest: EntityId,
        /// Its totem's spot.
        at: [i32; 3],
        /// Its waves' mobs' prefabs.
        waves: Vec<Vec<String>>,
        /// A Pinnacle's: its floor's text and region size (shadow_tower.yaml's `quest`).
        titan: Option<crate::tower::FloorQuest>,
    },
    /// A totem's quest changed ([`crate::skulls`]): a wave of it began, mobs of it died, a wipe
    /// armed it again, or it ended.
    QuestChanged {
        /// The quest.
        quest: EntityId,
        /// Its totem.
        totem: EntityId,
        /// Where it stands now.
        stage: crate::skulls::Stage,
    },
    /// A hit landed on a dungeon's chest: it lost one hit, and at 0 it broke
    /// ([`crate::dungeon_runs`]); it goes tuning.yaml's `dungeons.break_removal_ms` later.
    PropHit {
        /// The chest.
        entity: EntityId,
        /// Who hit it.
        attacker: EntityId,
        /// What struck.
        kind: crate::combat::HitKind,
        /// Its hits left.
        health_after: u8,
    },
    /// The world's cleared dungeons changed, or a player who comes is shown them: the world
    /// map's dungeons go again with the cleared ones marked ([`crate::dungeon_runs`];
    /// [`crate::Instance::dungeon_cleared`]).
    DungeonsCleared,
    /// A run's last room, its floor's Pinnacle, was cleared ([`crate::dungeon_runs`]): its floor
    /// is cleared at its difficulty for the recipient ([`crate::tower::Clears`]).
    FloorCleared {
        /// The floor, from 1.
        floor: usize,
        /// Its difficulty.
        difficulty: crate::tower::Difficulty,
        /// The run's time in seconds, from its first totem's first start ([`crate::skulls`]);
        /// `None` when none started.
        seconds: Option<f32>,
    },
    /// A dungeon's prop or a totem's quest went away.
    PropRemoved {
        /// Its entity id.
        entity: EntityId,
        /// Where it stood.
        position: [f32; 3],
    },
    /// A mob came into being, as it was born: at its birth, or for a player who comes later.
    MobSpawned(MobView),
    /// The mob may act now: troved sends its activation (docs/refactor.md step 5.2).
    MobActivated {
        /// The mob.
        mob: EntityId,
        /// Whether it took its target in its birth's frame ([`WorldEvent::MobAwoke`]): its
        /// walking slow goes off, and it stays in its attack state.
        fighting: bool,
    },
    /// A Pinnacle's Titan's first update, in its birth's frame (`crate::mobs`; Shadow Titans B2):
    /// its floor's search radius, where the floor sets one, and the player it took, if any. Its
    /// activation follows at the next tick.
    MobAwoke {
        /// The mob.
        mob: EntityId,
        /// Its 0x56 f6, shadow_tower.yaml's `search`.
        search: Option<f32>,
        /// The player it took.
        target: Option<EntityId>,
    },
    /// The mob turned to `yaw` and moves at `velocity` from `position`, or stopped there (a zero
    /// velocity); for a player who comes later, where it is and how it moves now. A client that
    /// misses it shows the mob walking on.
    MobMoved {
        /// The mob.
        mob: EntityId,
        /// Where it sets off or stops.
        position: [f32; 3],
        /// The way it faces.
        yaw: f32,
        /// The way it looks: a shooting mob's target's bearing while it fights, else `yaw`
        /// (crate::mobs).
        look: f32,
        /// Its velocity, in blocks per second.
        velocity: [f32; 3],
    },
    /// Where a moving mob is now: a correction of the client's own reckoning, which may be
    /// missed.
    MobPosition {
        /// The mob.
        mob: EntityId,
        /// Where it is.
        position: [f32; 3],
        /// Its velocity.
        velocity: [f32; 3],
        /// The way it faces.
        yaw: f32,
    },
    /// Where a mob is now, its place alone: while its played state's root motion drives it, which
    /// its client plays itself, and where that drive ends (crate::mobs's `played`, Shadow Titans
    /// step T1). A client that misses it is put right by the mob's next move.
    MobPlaced {
        /// The mob.
        mob: EntityId,
        /// Where it is.
        position: [f32; 3],
    },
    /// The mob's velocity changed on its way: each tick of a fall, its landing (vertical 0), a
    /// block that stopped an axis of its move (crate::mobs). A client that misses it carries the
    /// mob on along the velocity before.
    MobVelocity {
        /// The mob.
        mob: EntityId,
        /// Its velocity now, in blocks per second.
        velocity: [f32; 3],
    },
    /// The push of a mob's crowd, or its pulls' pull, changed its velocity while it moves on
    /// (crate::mobs, Shadow Titans step PG6, the Vanguardian's step CF1). A client that misses it
    /// is put right by the mob's next [`WorldEvent::MobPosition`].
    MobPushed {
        /// The mob.
        mob: EntityId,
        /// Its velocity now, in blocks per second.
        velocity: [f32; 3],
    },
    /// A mob's bullet stops within the next tick, where it hits a player or meets a block: it
    /// flies there at `velocity`, its way, and is gone at the next tick
    /// ([`WorldEvent::AbilityEntityGone`]).
    BulletStopped {
        /// The bullet.
        bullet: EntityId,
        /// The velocity that takes it to where it stops in a tick, at most its speed.
        velocity: [f32; 3],
    },
    /// A mob's pace changed: a shooting mob runs at its target, its walking slow off, or walks
    /// round its target or away from it, the slow on, and a Titan past its leash walks at its
    /// 0x56 f12 (crate::mobs).
    MobPace {
        /// The mob.
        mob: EntityId,
        /// Its walking slow, a factor on its movement speed; `None` while it runs.
        slow: Option<f32>,
        /// Whether a shot's slow is on beside it ([`WorldEvent::MobCast`]).
        casting: bool,
        /// How many entries its modifier sheet holds after the change, its effects' mods counted
        /// ([`crate::mobs::sheet`]): the map's count, as it stood when the change was told.
        size: usize,
    },
    /// A shooting mob's shot began or ended slowing it (crate::mobs).
    MobCast {
        /// The mob.
        mob: EntityId,
        /// Its ability, the source of the slow ([`crate::MobView::ability`]).
        ability: EntityId,
        /// The shot's slow, a factor on its movement speed; `None` when it ends.
        slow: Option<f32>,
        /// Whether its walking slow is on beside it ([`WorldEvent::MobPace`]).
        walking: bool,
        /// How many entries its modifier sheet holds after the change, its effects' mods counted
        /// ([`crate::mobs::sheet`]): the map's count, as it stood when the change was told.
        size: usize,
    },
    /// A mob's leap jumped at `velocity` (`SetLeapVelocity`, FACT `FUN_14075c980`; Shadow Titans
    /// step DN5).
    MobLeapt {
        /// The mob.
        mob: EntityId,
        /// Its leap's ability item.
        item: EntityId,
        /// Its velocity, in blocks per second.
        velocity: [f32; 3],
    },
    /// The mob turned where it stands.
    MobTurned {
        /// The mob.
        mob: EntityId,
        /// The way it faces now.
        yaw: f32,
    },
    /// The mob's AI state changed; for a player who comes later, its state when it is not idle.
    MobState {
        /// The mob.
        mob: EntityId,
        /// Its state.
        state: MobState,
    },
    /// The mob swings its basic attack at the player entity `target`.
    MobAttack {
        /// The mob.
        mob: EntityId,
        /// The player it swings at; itself for a use that aims at nothing.
        target: EntityId,
        /// The ability slot it uses (0, its basic attack, but for a boss's moves).
        slot: u8,
        /// What its first use of the slot touches of the slot's item (Shadow Titans B3).
        touch: Option<crate::mobs::SlotTouch>,
    },
    /// A Titan's drawn ability cooled, in the walkers' form: `CooldownComplete`, the ability's
    /// path with two empty strings, where its prefab holds 0x112 (Shadow Titans B3; OBSERVED
    /// 103-463 capture 2026-11-14: the Spike Walker's Spikebots, the Hydrakken's snakes, 36 of the
    /// Dreadnought's; its cleave's and its salvo's came not, UNKNOWN why). An effect's apply
    /// cooldown on it ([`crate::effects`]) goes so too at its end, with the cooldown sound (the
    /// same capture: the Dreadnought's `immunity_medium_spawn` 10.00 to 10.04 s after each of its
    /// shields' adds, 9 of 9; Shadow Titans T5).
    MobCooled {
        /// The mob.
        mob: EntityId,
        /// The ability's prefab, or the effect's.
        path: String,
        /// Whether it is an effect's apply cooldown.
        effect: bool,
        /// Whether that effect's prefab is tagged `silentcooldown`, so its end has no sound (FACT
        /// the start's choice, `FUN_14065ccf0`; INFERRED the end's; the Shadow Hunter's step SH1).
        silent: bool,
    },
    /// The mob is home and whole again.
    MobHealed {
        /// The mob.
        mob: EntityId,
        /// Its health now, its most.
        health: f64,
    },
    /// For a player who comes after a mob was hurt, or at a drain's tick on a minion: its health
    /// now.
    MobHealth {
        /// The mob.
        mob: EntityId,
        /// Its health.
        health: f64,
    },
    /// Parts of a mob, or since piratelord step PC4 a player's minion, came off (crate::mobs, step
    /// PG2): after the tick's hits or a strike's that took its health below their shares, at its
    /// first tick below them or after its death; or, for a player who comes later, all a mob lost.
    MobPartsLost {
        /// The mob, or the minion.
        mob: EntityId,
        /// The parts, by their index in its 0x1B2 list, in its order.
        parts: Vec<(usize, trove_content::tables::PartEntry)>,
        /// How many entries the list holds.
        entries: usize,
        /// How many pieces its rig holds once they are off.
        pieces: usize,
        /// Whether they came off now, so that each client throws their debris: not for a player
        /// who comes later.
        now: bool,
        /// A minion's: its owner and skeleton, and every part off; `None` for a mob.
        dressed: Option<Dressed>,
    },
    /// A player's hit on a mob, or a minion's own death ([`crate::ability_entities`]).
    MobHit {
        /// Whether it has a creature's state, which its death clears; a fuse has none (OBSERVED
        /// 2 of 2).
        creature: bool,
        /// The mob, or the minion.
        mob: EntityId,
        /// The player entity that hit it, or the minion.
        attacker: EntityId,
        /// What hit it.
        kind: HitKind,
        /// Its health after the hit, 0 when it died.
        health_after: f64,
        /// Whether the hit killed it; a mob goes away after tuning.yaml's
        /// `combat.remove_after_death_ms` ([`WorldEvent::MobRemoved`]), a minion two ticks later
        /// ([`WorldEvent::AbilityEntityGone`]).
        died: bool,
        /// Whether the hit made it chase the attacker (it was not chasing before).
        provoked: bool,
        /// The damage the hit did, critical or not.
        amount: f64,
        /// Whether the hit was critical.
        critical: bool,
        /// The kind its number shows, the hit's f22 ([`trove_content::tables::DamageInfo::text`]).
        text: i64,
        /// The way the mob faces.
        yaw: f32,
        /// Where a mob that was moving when it died stopped; `None` for one that stood, or lives.
        stopped: Option<[f32; 3]>,
        /// How its `DamageReceived` names it: a strike's, or an effect's with
        /// `SetHitInvincibility` (docs/abilities-plan.md step 5).
        form: crate::combat::HitForm,
        /// The player whose minion `attacker` is, or whose minion's effect applied the effect that
        /// hit, whose client shows the number (OBSERVED: 24 of 24 plant bullets and 28 of the
        /// lasher's 32 lashes in golden C).
        owner: Option<EntityId>,
    },
    /// A mob went away: dead, or despawned.
    MobRemoved {
        /// The mob.
        mob: EntityId,
        /// Where it was.
        position: [f32; 3],
    },
    /// The world's mobs whose prefabs are `WorldHealth`
    /// ([`trove_content::tables::Prefab::world_health`]) changed by a birth or a removal, or a
    /// player who comes is shown them: the world health bar's list (0x2CE f0), which only the
    /// server writes (FACT `FUN_1407c99a0`, `FUN_1407c9d60`).
    WorldHealthMobs {
        /// Those mobs, in spawn order, the dead ones not yet gone among them.
        mobs: Vec<EntityId>,
    },
    /// A player was hurt: by a mob's swing ([`HitKind::Mob`]), a trap ([`HitKind::Trap`]) or, in
    /// a PvP world, by another player.
    PlayerHurt {
        /// The player entity hurt.
        victim: EntityId,
        /// The mob or player entity that hit it.
        attacker: EntityId,
        /// What hit it.
        kind: HitKind,
        /// Its health after the hit: 0 when the hit killed it, 1 when it was saved.
        health_after: f64,
        /// The health the hit took; a save's, the whole blow.
        amount: f64,
        /// Whether a player's hit was critical; a mob's never is.
        critical: bool,
        /// The kind a player's hit's number shows, as [`WorldEvent::MobHit`]'s.
        text: i64,
        /// When a lethal hit left it at 1 by the death save, which this is ([`crate::combat`]).
        saved: Option<Instant>,
        /// How its `DamageReceived` names it: a swing's, a bullet's, or an effect's with
        /// `SetHitInvincibility` (docs/abilities-plan.md step 5).
        form: crate::combat::HitForm,
        /// The velocity a mob's hit pushes it with, its own included
        /// ([`crate::combat::knockback`]), when it does.
        push: Option<[f32; 3]>,
    },
    /// A hurt player's health came back by tuning.yaml's `combat.regen_share` of its maximum.
    HealthRegenerated {
        /// The player entity.
        entity: EntityId,
        /// Its health now.
        health: f64,
        /// Whether it is whole again, which ends its regeneration.
        full: bool,
    },
    /// A heal restored health ([`crate::effects`]: a 0x1D6 heal's add, a projectile's heal of a
    /// friend).
    Healed {
        /// The entity healed.
        target: EntityId,
        /// Its healer: the heal's caster, else its holder.
        healer: EntityId,
        /// The health it restored, within the target's most.
        amount: f64,
        /// The target's health after it.
        health_after: f64,
    },
    /// A player died of the hit before it, a [`WorldEvent::PlayerHurt`] to 0: it is
    /// out of the fight until its respawn ([`crate::combat`]).
    PlayerDied {
        /// The player entity.
        victim: EntityId,
        /// The mob or player entity whose hit killed it.
        killer: EntityId,
        /// The unit vector on the ground plane from the killer to it (+z when they stand on one
        /// spot).
        away: [f32; 3],
        /// Whether it died in a Pinnacle, whose dead the server raises itself ([`crate::skulls`]).
        raised: bool,
    },
    /// With deaths off ([`crate::Registry::set_player_death`]), a hit that would have killed a
    /// player knocks it out instead: it is whole again and goes to the world's spawn, in a run's
    /// world the start of its room (after its [`WorldEvent::PlayerHurt`], which shows 1).
    Knockout {
        /// The player entity.
        victim: EntityId,
        /// Its health again, its most.
        health: f64,
        /// Where it goes: the world's spawn.
        spawn: Position,
    },
    /// A player's kill of a mob granted its active class experience ([`crate::progress`]), after
    /// the kill's [`WorldEvent::MobHit`].
    ExperienceGained {
        /// The player entity.
        player: EntityId,
        /// The class that gained it, the player's active one.
        class: ClassId,
        /// How much it gained.
        amount: u32,
        /// The class's progress now.
        progress: Progress,
        /// How many levels the experience took it up.
        levels: u32,
        /// How many kills it is for.
        kills: u32,
    },
    /// A dead player's respawn is allowed, tuning.yaml's `combat.respawn_delay_ms` after its death;
    /// to that player alone.
    RespawnAllowed {
        /// The player entity.
        entity: EntityId,
    },
    /// A dead player lives again ([`crate::Registry::respawn`]), or a Pinnacle's dead was raised
    /// where it was taken ([`WorldEvent::PlayerTaken`]).
    PlayerRespawned {
        /// The player entity.
        entity: EntityId,
        /// Its health again, its most.
        health: f64,
        /// Where it lives again: the world's spawn.
        spawn: Position,
        /// Whether the server raised it, with no request.
        raised: bool,
    },
    /// A Pinnacle's dead player was taken to its room's arrival, to be raised there
    /// ([`crate::skulls`]).
    PlayerTaken {
        /// The player entity.
        entity: EntityId,
        /// Where it went.
        spawn: Position,
    },
    /// The liquid at a player's feet changed ([`crate::liquids`]): its 0x26 goes from `was` to
    /// `now`, each field that differs.
    LiquidChanged {
        /// The player entity.
        player: EntityId,
        /// The state its 0x26 had.
        was: Liquid,
        /// The state it has now.
        now: Liquid,
    },
    /// A hit of the block tool wore the block, or the placed object, at `pos` down by `amount`,
    /// never 0 (the client takes a hit of 0 as the end of the block's crack): a hit the client's
    /// gates let through ([`crate::Registry::hit_blocks`]) or on a placed object its hitter may
    /// take ([`crate::Registry::hit_objects`]), or the last hit of the rest of a
    /// block's health when the block tool takes it away ([`crate::Registry::break_block`]).
    BlockDamaged {
        /// The block, or the cell the placed object stands on.
        pos: BlockPos,
        /// The damage the hit did, at most what the block had left of its maximum.
        amount: u32,
        /// The power of what hit it: the block tool's, an attack's or a trampling mount's
        /// (OBSERVED, `MAPDATA_BLOCK_DAMAGE` field 4; the client never reads it, FACT).
        power: u32,
        /// The player entity that hit it, or a mob for its own use.
        hitter: EntityId,
    },
    /// A projectile's block contact or an explosion's block pass wore the block at `pos` out
    /// (`crate::ability_entities`): the hitter's client, whose prediction reached the block's
    /// maximum, writes air there itself, so the authority takes the block away from its own tally
    /// (docs/research/protocol-map/mining.md section 1.3). troved's take of a worn-out block with
    /// `tool` does it (abilities plan step 8).
    BlockWornOut {
        /// The block.
        pos: BlockPos,
        /// The power and the hit that wore it.
        tool: crate::wear::BlockTool,
    },
    /// A worn block that still stands regrew: the damage it had is gone
    /// (tuning.yaml's `wear.regrow_after_ms` after its last hit).
    BlockRegrown {
        /// The block.
        pos: BlockPos,
        /// The damage it had.
        damage: u32,
    },
    /// Map columns the recipient is sent now, in this order, each as the world sends it
    /// ([`crate::Instance::column`]: the world's edits inside it) in the variant `open` names:
    /// streamed to it as it moves ([`crate::Registry::columns_due`]), or a protection switch's
    /// re-send of the columns it holds ([`crate::Registry::resend_due`]). The placed objects in
    /// them follow, as [`WorldEvent::ObjectPlaced`].
    ColumnsDue {
        /// The columns' origins, their minimum corners, nearest first.
        origins: Vec<[i32; 2]>,
        /// Whether they go out opened: the world's protection switch is off.
        open: bool,
    },
    /// Slots of a player's inventory changed: to the player, every slot that changed; to the
    /// others, the slots of the containers they are shown ([`InventoryUpdate::for_others`]).
    /// Each slot holds what it holds now; an item that kept its id stays the same entity on the
    /// client, so the host sends only the slots named (docs/research/gear-inventory.md section
    /// 3.1).
    InventoryChanged {
        /// The player entity whose inventory it is.
        player: EntityId,
        /// What changed.
        update: InventoryUpdate,
    },
    /// A player's Loot Collector collected or bought back items ([`crate::deconstruct`]): its
    /// slots as [`WorldEvent::InventoryChanged`] has them, then its records added (`Some`) or
    /// dropped (`None`) by key, and how many it holds after them.
    Deconstructed {
        /// The player entity.
        player: EntityId,
        /// What changed.
        update: InventoryUpdate,
        /// The records that changed.
        log: Vec<crate::deconstruct::RecordChange>,
        /// The records held after them.
        held: usize,
    },
    /// Records of a player's `BuyBack` were not bought back ([`crate::deconstruct`]): how many
    /// were (FACT, `FUN_1402494b0`).
    BuyBackFailed {
        /// The player entity.
        player: EntityId,
        /// The records bought back.
        bought: i64,
    },
    /// Items of a player's `Deconstruct` were not collected ([`crate::deconstruct`]): how many
    /// were, and the flags the client picks its text by (FACT, `FUN_1402495c0`).
    DeconstructFailed {
        /// The player entity.
        player: EntityId,
        /// The items collected.
        collected: i64,
        /// Whether one failed for a reason the window has no text for.
        unknown: bool,
        /// Whether one failed for want of room.
        full: bool,
    },
    /// Loot fell as a cube that collects itself ([`crate::loot::LootCube`]): it appears holding its
    /// item and flies to its owner at once.
    LootCollected(crate::loot::LootCube),
    /// A community chest's slots changed ([`crate::chests`]): its entity and the change.
    ChestChanged {
        /// The chest's entity.
        chest: EntityId,
        /// Its changed slots.
        change: crate::inventory::InventoryChange,
    },
    /// A player's ally came into being beside it, or a familiar on its bone ([`crate::allies`]).
    AllySpawned(crate::allies::AllyView),
    /// An ally set off, turned, changed its pace, stopped or was put back beside its player at
    /// `position`: at each start, turn, change of pace, stop and catch-up.
    AllyMoved {
        /// The ally.
        ally: EntityId,
        /// Where it is.
        position: [f32; 3],
        /// Its velocity from there.
        velocity: [f32; 3],
        /// The way it faces.
        yaw: f32,
        /// How fast the clients let it go from now.
        pace: crate::allies::Pace,
        /// How fast they let it go until now.
        was: crate::allies::Pace,
    },
    /// An ally went away from `position`: its player chose another or none, or left.
    AllyGone {
        /// The ally.
        ally: EntityId,
        /// Where it was.
        position: [f32; 3],
    },
    /// `player`'s first held no-ride (0x300) came, `on`, or its last went: while one holds, it
    /// rides and glides on nothing (FACT `FUN_14066f9b0`, `FUN_14066fa30`; the Dino Tamer's step
    /// DT6).
    RideBlocked {
        /// The player.
        player: EntityId,
        /// Whether one holds now.
        on: bool,
    },
    /// A held 0x298 or polymorph, or an ability entity's 0x216, came or went: `player`'s slot
    /// type `slot` has the hide flags `mask` now.
    SlotHidden {
        /// The player.
        player: EntityId,
        /// The slot type.
        slot: i64,
        /// Its reason bits, 0x84 f2's element.
        mask: i64,
    },
    /// Loot fell as a cube that waits for its owner's `Loot` ([`crate::loot::LootCube`], its
    /// `collects_itself` false), or a drop's that the server picks up ([`crate::effects`]): it
    /// appears tossed up, holding its item, and stays.
    LootSpawned(crate::loot::LootCube),
    /// A waiting cube was looted or a drop's picked up: it flies to `collector` over `flight` seconds, then goes
    /// ([`WorldEvent::LootGone`]).
    LootPickedUp {
        /// The cube.
        cube: EntityId,
        /// The player entity that looted it, its owner.
        collector: EntityId,
        /// Its flight, in seconds.
        flight: f32,
    },
    /// A collected cube's flight is over: it goes from `at`.
    LootGone {
        /// The cube.
        cube: EntityId,
        /// Where it appeared.
        at: Position,
    },
    /// What the player collected lately, for its "+n" notice: each item's name key and how many,
    /// at most tuning.yaml's `loot.notice_items`.
    LootNoticed {
        /// Name key, count and whether it went to the build bag, in the order they came.
        items: Vec<(String, u32, bool)>,
    },
    /// The player found loot whose roll tells it so ([`crate::loot_tags::Found`]), such as a
    /// Chaos Chest.
    ItemFound(crate::loot_tags::Found),
    /// The player broke a dungeon chest, whose loot fell for it (troved's rewards of play,
    /// [`crate::Registry::chest_credited`]).
    ChestBroken {
        /// The props row that placed it.
        role: crate::dungeon_runs::ChestRole,
        /// Where it stood.
        at: [f32; 3],
    },
    /// A player's active class's gear changed ([`crate::gear`]): an equip, an unequip, or a change
    /// of its class inventory's slots of the class. To the player, every slot that changed; to
    /// the others, the slots of the containers they are shown; to both, the slot types bound anew
    /// (each the global slot it binds, −1 for none) and the stats the change made
    /// ([`WorldEvent::StatsChanged`]'s form), sent together in place (OBSERVED,
    /// docs/research/gear-items.md section 3.4).
    EquipmentChanged {
        /// The player entity.
        player: EntityId,
        /// The slots that changed.
        update: InventoryUpdate,
        /// Each slot type whose binding the change set, and its global slot or −1.
        bindings: Vec<(i64, i64)>,
        /// What the change made of its stats.
        stats: StatChange,
    },
    /// A player's gem was upgraded ([`crate::forge`]): the registry index of the container holding
    /// it, the gem and the result, a `gem_upgrade_result`, which the gem windows show (FACT,
    /// `FUN_140683110`).
    UpgradeFinished {
        /// The player entity.
        player: EntityId,
        /// The registry index of the gem's container.
        container: u32,
        /// The gem.
        item: EntityId,
        /// What came of it.
        result: i64,
    },
    /// A player's open of its lockbox was refused ([`crate::lootbox`]): the registry index of the
    /// container holding the box, and the box.
    LockboxRefused {
        /// The player entity.
        player: EntityId,
        /// The registry index of the box's container.
        container: u32,
        /// The box.
        item: EntityId,
    },
    /// A player's lockbox opened ([`crate::lootbox`]): the registry index of the container that
    /// held the box, the box, what it gave, the slots it changed and, when it changed them, the
    /// player's karma counts whole.
    LockboxOpened {
        /// The player entity.
        player: EntityId,
        /// The registry index of the box's container.
        container: u32,
        /// The box.
        item: EntityId,
        /// What it gave.
        reward: crate::lootbox::Reward,
        /// The slots it changed.
        update: InventoryUpdate,
        /// The player's karma, when the open changed it.
        karma: Option<crate::lootbox::Karma>,
    },
    /// A player used up its ring box ([`crate::lootbox`]): the registry index of the container that
    /// held the box, the box, its path, the cube that brings the ring, collected at once, and the
    /// slots the use changed.
    BoxUsed {
        /// The player entity.
        player: EntityId,
        /// The registry index of the box's container.
        container: u32,
        /// The box.
        item: EntityId,
        /// The box's prefab path.
        path: String,
        /// The ring's cube.
        cube: crate::loot::LootCube,
        /// The slots it changed.
        update: InventoryUpdate,
    },
    /// A player used up one of its boosts ([`crate::boosts`]): the registry index of the container
    /// that held it, the boost, its path, and the slots the use changed.
    BoostUsed {
        /// The player entity.
        player: EntityId,
        /// The registry index of the boost's container.
        container: u32,
        /// The boost.
        item: EntityId,
        /// The boost's prefab path.
        path: String,
        /// The slots it changed.
        update: InventoryUpdate,
    },
    /// What a player's forge window would show of an upgrade ([`crate::forge`]): the item as the
    /// upgrade would make it, under an id of its own, and the id of the item it is made from;
    /// `None` when there is nothing to show.
    UpgradePreviewed {
        /// The player entity.
        player: EntityId,
        /// The item made, and the item's id.
        preview: Option<(crate::inventory::Item, EntityId)>,
    },
    /// A player's stats changed ([`crate::stats`]): the keys of its modifier map that went, the
    /// entries that came and the context when it changed, for its stats component's delta.
    StatsChanged {
        /// The player entity.
        player: EntityId,
        /// What changed.
        change: StatChange,
    },
    /// The player's power rank changed ([`crate::Registry::power_rank`]); to that player. Its
    /// client computes the same number from the stats it gets with the change that caused it
    /// ([`WorldEvent::StatsChanged`]), so the host sends nothing for it; it tells the world's own
    /// rules (worlds' admission).
    PowerRankChanged {
        /// The player entity.
        player: EntityId,
        /// Its power rank now.
        power_rank: i64,
    },
    // ----- docs/abilities-plan.md step 3: the interaction ([`crate::abilities`]) -----
    /// A player's ability started on the engine: the others see `BeginInteraction (item)` (FACT,
    /// mode 2, docs/research/abilities-icemage.md section 3.2); its owner gets nothing.
    InteractionStarted {
        /// The player entity.
        player: EntityId,
        /// The ability item's entity id.
        item: u64,
    },
    /// A player's ability ended on the engine: the others see `EndInteraction ()` (FACT, mode 2).
    InteractionEnded {
        /// The player entity.
        player: EntityId,
    },
    /// A player's teleport or charge 0x78 was aimed: the others' copies of its item go to `target`
    /// from `position`, as its client sent them (`SetPositionTarget`; FACT `FUN_14075cb10`, mode 2).
    DashAimed {
        /// The player entity.
        player: EntityId,
        /// The dash's item's entity id.
        item: u64,
        /// Where it goes.
        target: [f32; 3],
        /// Where its client had it.
        position: [f32; 3],
    },
    /// A player's leap 0x78 jumped at `velocity`: the others' copies of its item are told it
    /// (`SetLeapVelocity`; FACT `FUN_14075c980`, mode 2; the Lunar Lancer's step LL7).
    DashLeapt {
        /// The player entity.
        player: EntityId,
        /// The leap's item's entity id.
        item: u64,
        /// Its velocity, in blocks per second.
        velocity: [f32; 3],
    },
    /// A player's interaction of `counter` was cancelled or refused: `CancelInteractionRPC
    /// (counter)` to its owner alone or to every viewer, as `to` says (FACT, modes 1 and 3).
    InteractionCancelled {
        /// The player entity.
        player: EntityId,
        /// The interaction's counter.
        counter: i64,
        /// Who gets it.
        to: crate::abilities::CancelTo,
    },
    /// A player's energy was set to a new whole number ([`crate::energy`]): `SetCombatEnergyLocal
    /// (int)` to its owner (FACT `FUN_1408c2030`, mode 1).
    EnergySet {
        /// The player entity.
        player: EntityId,
        /// Its energy now, the whole number.
        energy: i32,
    },
    /// A fuel pool's add, spend or reset ([`crate::fuel`]): `OnFuelChanged (type, old, new)` and
    /// the pool's 0x1CC entry, to every player present (FACT `FUN_1406dc030`, mode 3).
    FuelChanged {
        /// The pool's holder.
        entity: EntityId,
        /// The fuel type.
        kind: u32,
        /// The amount before.
        old: f32,
        /// The amount after.
        new: f32,
        /// When the call wrote the pool's time, if it did.
        at: Option<Instant>,
    },
    /// A fuel pool a class switch dropped with no event ([`crate::fuel`]): its 0x1CC entry back to
    /// 0, to every player present (OBSERVED, the knight design's D5).
    FuelDropped {
        /// The pool's holder.
        entity: EntityId,
        /// The fuel type.
        kind: u32,
        /// The amount it held.
        old: f32,
    },
    /// A cooldown of a player's made its entry ([`crate::cooldowns`]): the whole entry, a 0x112 op
    /// 1, to its owner.
    CooldownStarted {
        /// The player entity.
        player: EntityId,
        /// The entry after the start.
        started: crate::cooldowns::Started,
    },
    /// A cooldown effect changed a player's running cooldown (0x22C), the tick wrapped what it
    /// left at 0, or a charge was spent on a live entry: a 0x112 op 2 of `remaining`, and of
    /// `charges` at a wrap or a spend (OBSERVED, the owner's sync; design A3).
    CooldownChanged {
        /// The player entity.
        player: EntityId,
        /// The item's prefab path.
        path: String,
        /// The time left in seconds.
        remaining: f64,
        /// The charges left, at a wrap or a spend.
        charges: Option<i32>,
    },
    /// A cooldown of a player's came back to its maximum charges: `CooldownComplete (path, vfx,
    /// sound)` to its owner (FACT `FUN_14065ce70`, mode 1), and its entry gone.
    CooldownCompleted {
        /// The player entity.
        player: EntityId,
        /// The completion.
        completion: crate::cooldowns::Completion,
    },
    // Step 4 of docs/abilities-plan.md: effects ([`crate::effects`]).
    /// An effect was added to `holder` ([`crate::effects`]): what the 0x102 add carries (the note's
    /// section 3.6), its map, its id, its prefab and the wire id of its effect component, its
    /// section 0 f1 and f5, its caster and the caster's team (0x0C f0 and f1), its 0xD4
    /// `transient`, and its kind's fields.
    EffectAdded {
        /// The holder, section 0 f0.
        holder: EntityId,
        /// The effect's id, the map's key and the prefab reference's id.
        effect: EntityId,
        /// Its map.
        map: crate::effects::EffectMap,
        /// Its prefab, short form.
        prefab: String,
        /// The wire id of its effect component.
        component: u64,
        /// Section 0 f1, as the apply carried it; `None` leaves it out.
        source: Option<i64>,
        /// The caster, 0x0C f0.
        caster: EntityId,
        /// The caster's team, 0x0C f1.
        team: i64,
        /// Its start on the instance's clock, section 0 f5 in the world clock's seconds once the
        /// host has turned it ([`crate::effects`]).
        start: Instant,
        /// Whether 0xD4 f1 carries `transient`.
        transient: bool,
        /// A damage over time's next tick on the instance's clock, s1.f7 in the world clock's
        /// seconds; `None` for any other kind or until step 5 sets it.
        next_tick: Option<Instant>,
        /// The entity it came from, 0x0C f2: the holder for an effect an ability entity holds
        /// from its birth (OBSERVED the lava converter on Ice Crash's impact entity, 27 of 27,
        /// docs/research/abilities-icemage.md section 3.6; [`crate::ability_entities`]), else
        /// the caster (OBSERVED 78 of 78 adds with a 0x0C).
        from: EntityId,
    },
    /// A held effect was refreshed in place: the 0x102 patch of its effect component, to every
    /// player present, and `ResetActivationTime` with the component's index (the note's section
    /// 3.6), an effect RPC of mode 1, which goes on a player holder to that player's session
    /// alone and on any other holder to everyone (INFERRED, the note's section 3.1).
    EffectRefreshed {
        /// The holder.
        holder: EntityId,
        /// The effect's id.
        effect: EntityId,
        /// Its map.
        map: crate::effects::EffectMap,
        /// The wire id of its effect component.
        component: u64,
        /// The component's index, half its wire id (136 for 0x110).
        index: u64,
        /// The patched section 0 f1, where its add carried one; `None` leaves it as it was.
        source: Option<i64>,
        /// The refresh on the instance's clock, section 0 f5 in the world clock's seconds once the
        /// host has turned it ([`crate::effects`]).
        start: Instant,
        /// The hits of a damage over time the refresh grew, in the patch to everyone (FACT, exe
        /// reads of Shadow Titans step LU3, row 7).
        grown: Vec<GrownHit>,
        /// Whether the patch goes: false for one told by its mods alone
        /// ([`crate::effects::Via::System`]), whose refresh is its `ResetActivationTime` alone, to
        /// its player holder (OBSERVED 0 of 124 with a 0x102; gaps step G3).
        patch: bool,
    },
    /// A held effect ended: the 0x102 removal from its map.
    EffectRemoved {
        /// The holder.
        holder: EntityId,
        /// The effect's id.
        effect: EntityId,
        /// Its map.
        map: crate::effects::EffectMap,
    },
    /// An effect's mods came on a player's stats or went ([`crate::stats::Source::Effect`]): its
    /// stats component's delta as [`WorldEvent::StatsChanged`]'s, the entries added in the effect
    /// form, `source` their f4 (the effect, or the player when the effect's s1.f9 says so).
    EffectStatsChanged {
        /// The player entity.
        player: EntityId,
        /// The effect.
        effect: EntityId,
        /// The entries' source, f4.
        source: EntityId,
        /// What changed.
        change: StatChange,
    },
    /// A mob's modifier sheet changed by an effect's mods or a key's slow ([`crate::mobs::sheet`]):
    /// its stats component's delta, the added entries, the removed keys and the map's size after
    /// them, its slows counted.
    MobSheetChanged {
        /// The mob.
        mob: EntityId,
        /// What changed.
        change: crate::mobs::sheet::SheetChange,
    },
    // ----- docs/abilities-plan.md step 5: stun, damage over time and the shield -----
    /// A hit took no health ([`crate::combat`]): no `DamageReceived`, no health change and no
    /// `SetHitInvincibility`, only `OnDamageDealt (target, 0)` to its attacker's player alone
    /// (FACT, docs/research/abilities-icemage.md section 3.8). A damage over time's end hit (f12
    /// 0), a hit a shield clamped to nothing; never told for a mob's. A hit of 0 on today's path, a
    /// strike's or a mob's that no shield took, stays a [`WorldEvent::MobHit`] or
    /// [`WorldEvent::PlayerHurt`] of 0 ([`crate::combat`]).
    NothingDealt {
        /// The player entity that dealt it.
        attacker: EntityId,
        /// The mob or player entity it hit.
        target: EntityId,
    },
    /// A damage modifier (0x20A) that shows it scaled a hit on its holder, before the hit's own
    /// events: its effect RPC `OnDamageModified` on the holder, to every client, which plays its
    /// particles and sound (FACT `FUN_1406f89d0`, mode 3; Shadow Titans steps DN1 and T5).
    DamageModified {
        /// Its holder, whose hit it scaled.
        holder: EntityId,
        /// The modifier, a held effect.
        effect: EntityId,
    },
    /// A mob's AI flags changed, at its first stun's start and its last one's end
    /// ([`crate::effects`]), and at its played state's `rotate_off` and `rotate_on`, its use's end
    /// and the next use's begin (`crate::mobs`'s `played`): its AI's 0x56 f17 (+0x3a0) as it now
    /// stands, a word of flags (`Brain::ai_flags`): bit 0 a key's `rotate_off`, bit 1 the stun
    /// (FACT `FUN_14079dda0`: `|= 2`, replicated; OBSERVED f17 2 at 13 of 20 first hits of the
    /// iceshards stun, 3 at one, the note's section 4.1), bit 3 a `norotate` prefab's, which its
    /// birth tells (OBSERVED 103-463 capture 2026-11-14: 1 and 0 at the keys in every Titan's uses,
    /// 8 in the Hydrakken's spawn; its 9 at activation UNKNOWN). For step 8: the official server
    /// sent the stun's f17 in the same 0x56 delta as the first hit's aggro (13 of 20), so where
    /// this comes in one frame with a provoking [`WorldEvent::MobHit`]'s chase, the encoder merges
    /// the two into one 0x56 delta rather than send two.
    MobAiFlags {
        /// The mob.
        mob: EntityId,
        /// 0x56 f17.
        flags: i64,
    },
    // ----- docs/abilities-plan.md step 6: bullets and ability entities -----
    /// A player's or a mob's bullet was fired (`Instance::fire`, `Sim::mob_shot`,
    /// [`crate::ability_entities`]): a form-A spawn of its prefab with the owner in field 6 and the
    /// draw in field 7, whose own client re-keys its prediction of that id (FACT `FUN_1404ebb50`,
    /// docs/research/abilities-icemage.md section 3.7), and 0x2E {f0 origin, f1 velocity, f6
    /// rotation}, 0xAE {f1 the clock, f2 life}, 0x0C {f0 owner, f1 team}, 0x28 {f0 true}
    /// (OBSERVED 112 of 112, section 4.1; a mob's, docs/research/s8-mob-attacks.md section 8.2).
    BulletFired {
        /// The bullet, from the registry's counter.
        bullet: EntityId,
        /// The player or mob entity that fired it.
        owner: EntityId,
        /// The owner's team, 0x0C f1.
        team: i64,
        /// The draw of the owner's prediction generator its shot took, field 7; a mob's bullet's
        /// number of its own.
        draw: u64,
        /// Its prefab, short form, field 2.
        prefab: String,
        /// Where it leaves, 0x2E f0.
        origin: [f32; 3],
        /// Its velocity in blocks per second, 0x2E f1.
        velocity: [f32; 3],
        /// Its gravity, 0x2E f3, when its spawn sets one over its prefab's: a throw's f2.
        gravity: Option<f32>,
        /// The way it faces, 0x2E f6's turn about y (0 faces +z, growing towards +x).
        yaw: f32,
        /// Its life, 0xAE f2: the shooter's f1.
        life: std::time::Duration,
        /// Its collision mask, 0xAE f6, when its spawn sets one but the schema's default: a throw's
        /// f24 (OBSERVED 27 of 27).
        mask: Option<i64>,
        /// Its spawn on the instance's clock, 0xAE f1 in the world clock's seconds once the host
        /// has turned it.
        start: Instant,
        /// A launcher's item and the direction its Shot sent, which the others are told, unlifted
        /// (`SetAimDirection`, FACT `FUN_14065a870`).
        aim: Option<(u64, [f32; 3])>,
        /// A 0x22A's spawn's own; `None` for a 0xAE.
        returner: Option<crate::ability_entities::ReturnerSpawn>,
        /// Whether it flies; one that does not, a blast leap's explosion, spawns with 0x2E f0 and
        /// 0x0C alone beside 0x28 (OBSERVED 1, the gunslinger design's section 3.4).
        flies: bool,
    },
    /// A 0x22A turned ([`crate::ability_entities`]): one update of it, no velocity, as the client
    /// flies the same turn itself (FACT `FUN_1406319e0`; OBSERVED 75 of 75, the new capture N).
    BulletTurned {
        /// The bullet.
        bullet: EntityId,
        /// What it passes through from now on, f7.
        pierce: i64,
        /// Its hit up to now, f3.
        from: trove_content::tables::DamageInfo,
        /// Its hit from now on, s1.f1, of which f3 tells what differs.
        to: trove_content::tables::DamageInfo,
    },
    /// An ability entity came into being: an icicle, an explosion, an impact entity (a form-A
    /// spawn without fields 6 and 7, then the scale and the collision mask its spawner set;
    /// [`crate::ability_entities::AbilityEntityView`]).
    AbilityEntitySpawned(crate::ability_entities::AbilityEntityView),
    /// A player's minion came into being, a creature its ability spawned (a form-A spawn without
    /// fields 6 and 7; [`crate::ability_entities::MinionView`]).
    MinionSpawned(crate::ability_entities::MinionView),
    /// A minion's activation, at its first tick: the mobs' activation without 0x0E (OBSERVED 12
    /// of 12 plants, golden C).
    MinionActivated {
        /// The minion.
        minion: EntityId,
    },
    /// A walking minion's activation, at its first tick: a mob's, its brain's state component's
    /// (OBSERVED 24 of 24 walkers, the new capture).
    WalkerActivated {
        /// The minion.
        minion: EntityId,
        /// Its brain's class, 0xDE f0's.
        brain: String,
    },
    /// A walking minion's AI state changed: a mob's form, on its brain's state component
    /// (crate::ability_entities's `walker`).
    WalkerState {
        /// The minion.
        minion: EntityId,
        /// Its brain's class, 0xDE f0's.
        brain: String,
        /// Its state.
        state: MobState,
    },
    /// A turret minion took a target, or lost it: 0x56 f8 and f18, 0x76 its state (OBSERVED, the
    /// plants of golden C).
    MinionTargeted {
        /// The minion.
        minion: EntityId,
        /// Its target; `None` for none.
        target: Option<EntityId>,
    },
    /// A turret minion turned to its target: `SetRotationLocal` and 0x2E f6 (OBSERVED, 15 of
    /// each on the plants of golden C).
    MinionTurned {
        /// The minion.
        minion: EntityId,
        /// Its facing.
        yaw: f32,
    },
    /// A turret minion used the ability of its slot `slot`: `UseItemInSlot`, as a mob's (OBSERVED,
    /// 6 of 6 plants that fired in golden C).
    MinionUsed {
        /// The minion.
        minion: EntityId,
        /// Its slot.
        slot: u8,
    },
    /// A walking minion's ability cooled: `CooldownComplete`, the ability's path with two empty
    /// strings (OBSERVED 5 of 5 on phoenixes).
    MinionCooled {
        /// The minion.
        minion: EntityId,
        /// The ability's prefab.
        path: String,
    },
    /// What a 0x2BC its entity holds, or a 0x156 on a minion, changed of its drawn size
    /// ([`crate::effects`]): 0x2E f4, 0x0A f4's f1 and f2, 0x2A f0, each in one update (OBSERVED
    /// 56 of 56, golden C).
    Scaled {
        /// The entity.
        entity: EntityId,
        /// Its scale, 0x2E f4.
        scale: f32,
        /// Its capsule's radius and height, 0x0A f4 f1 and f2, when its prefab has one.
        capsule: Option<[f32; 2]>,
        /// Its box, 0x2A f0, when its prefab has one.
        bounds: Option<[f32; 3]>,
    },
    /// A 0x156 on a player began or ended ([`crate::effects`]): its size is `factor` times its own.
    PlayerResized {
        /// The player's entity.
        player: EntityId,
        /// What its held scales make.
        factor: f32,
    },
    /// A bullet or an ability entity went, where it was: `WORLD_ENTITY_POSITION`
    /// (OBSERVED 220 of 220 removals, docs/research/abilities-icemage.md section 3.7).
    AbilityEntityGone {
        /// The bullet or the entity.
        entity: EntityId,
        /// Where it was.
        position: [f32; 3],
    },
    /// A player's craft began ([`crate::crafting`]), at the tick after its request.
    CraftStarted {
        /// The player entity.
        player: EntityId,
        /// The recipe's id, as the recipe collection spells it.
        recipe: String,
        /// How many items it makes.
        count: u32,
    },
    /// A player's craft made items at a tick, or ended ([`crate::crafting`]): the slots those
    /// items changed (their ingredients taken, their results given), and where it stands.
    Crafted {
        /// The player entity.
        player: EntityId,
        /// The slots its items changed; empty when it ended having made none since.
        update: InventoryUpdate,
        /// Where it stands.
        progress: crate::crafting::CraftProgress,
        /// The results the host grants, when it made items ([`crate::CraftRequest::lacks`]).
        grants: Vec<trove_content::tables::RecipeItem>,
    },
    /// A player's crafting histories reset at the tick ([`crate::crafting`]): each anew, by its
    /// reset kind.
    CraftingReset {
        /// The player entity.
        player: EntityId,
        /// The histories, empty, with their next timepoints.
        histories: std::collections::BTreeMap<i64, crate::History>,
    },
}

/// An event for one session.
#[derive(Clone, Debug, PartialEq)]
pub struct Outgoing {
    /// Recipient.
    pub to: SessionId,
    /// What happened.
    pub event: WorldEvent,
}

impl Outgoing {
    /// An event for `to`.
    pub fn new(to: SessionId, event: WorldEvent) -> Self {
        Self { to, event }
    }
}
