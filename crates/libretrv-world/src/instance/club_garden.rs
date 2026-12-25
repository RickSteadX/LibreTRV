//! A club's world's side of its garden (crate::club_garden): planting, growth, water, harvest,
//! the players' records, its listing and its save.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, PoisonError};

use libretrv_content::tables::{InstaGrower, SPROUT_KIND, item_rarity};
use libretrv_store::{AccountId, GardenRow, Store, WorldKind};
use tracing::warn;

use super::{EditApplied, Instance};
use crate::block::Block;
use crate::club_garden::{ClubPlant, GardenListing, GardenNews};
use crate::clubs::{LogKind, Permission};
use crate::columns::column_origin;
use crate::cornerstone::fixture_id;
use crate::error::{RejectReason, WorldError};
use crate::events::{BlockChange, EntityId, Outgoing, SessionId, WorldEvent};
use crate::garden::{
    self, GARDEN_PLANT_KIND, Harvested, OPEN_SKY, RESOURCE_PLANT_KIND, Reach, Tending,
};
use crate::gear::Dice;
use crate::geom::BlockPos;
use crate::guard::{self, EditCause};
use crate::objects::ObjectView;
use crate::placement_rules::NOT_IN_CLUB_WORLD;

/// A plant's dice: its planter, its cell and `at` (as a cornerstone's, crate::garden).
fn dice(planter: i64, pos: BlockPos, at: i64) -> Dice {
    let cell = (pos.x as u64) << 40 ^ (pos.y as u64) << 20 ^ pos.z as u64;
    Dice((planter as u64).rotate_left(32) ^ cell ^ at as u64)
}

impl Instance {
    /// Whether this world keeps a club garden: a club's world, not a vault club's.
    pub(crate) fn keeps_club_garden(&self) -> bool {
        self.club.is_some() && self.kind() == WorldKind::Club
    }

    /// The most planted cells its club garden keeps (clubs.yaml `world.garden_cap`), 0 outside a
    /// club's world.
    fn garden_cap(&self) -> usize {
        let Some(world) = self.club.as_ref().filter(|_| self.keeps_club_garden()) else {
            return 0;
        };
        let book = world.book.read().unwrap_or_else(PoisonError::into_inner);
        book.data().world.garden_cap
    }

    /// Whether this club's world's garden holds its most planted cells (placement bit 0x04).
    #[must_use]
    pub fn club_garden_full(&self) -> bool {
        self.keeps_club_garden() && self.club_garden.plants.len() >= self.garden_cap()
    }

    /// The planted cells of this club's world.
    pub fn club_garden(&self) -> impl Iterator<Item = (BlockPos, &ClubPlant)> {
        self.club_garden
            .plants
            .iter()
            .map(|(&pos, plant)| (pos, plant))
    }

    /// Takes in its saved garden `rows` (store `world_garden`), each garden plant shown with an
    /// upkeep entity. A row that doesn't read is dropped with a warning.
    pub(crate) fn load_club_garden(&mut self, rows: Vec<GardenRow>) {
        for row in rows {
            let pos = BlockPos::new(row.pos[0], row.pos[1], row.pos[2]);
            match serde_json::from_str::<ClubPlant>(&row.entry) {
                Ok(plant) => {
                    if plant.tending.is_some() {
                        self.club_garden.upkeep.insert(pos, self.sim.ids.next());
                    }
                    self.club_garden.plants.insert(pos, plant);
                }
                Err(error) => {
                    warn!(world = %self.world.id, %pos, %error, "a club garden's cell does not read; dropped")
                }
            }
        }
        self.club_garden.due = i64::MIN;
    }

    /// Writes its club garden whole when it changed.
    pub(crate) fn write_club_garden(&mut self, store: &mut Store) -> Result<(), WorldError> {
        if !self.club_garden.unsaved {
            return Ok(());
        }
        let row = |(pos, plant): (&BlockPos, &ClubPlant)| {
            let entry = serde_json::to_string(plant).ok()?;
            Some(GardenRow {
                pos: pos.to_array(),
                entry,
            })
        };
        let rows: Vec<GardenRow> = self.club_garden.plants.iter().filter_map(row).collect();
        store.worlds().save_garden(self.world.id, &rows)?;
        self.club_garden.unsaved = false;
        Ok(())
    }

    /// `session`'s player plants the seed `seed` (its 0x64 refusals `refusals`), which places
    /// `block`, at `pos` at `planted` (Unix ms) in this club's world (crate::club_garden). Its rank
    /// holds Gardening and the garden is not full. The seed is not refused in a club's world, and
    /// the edit passes ([`Instance::edit`]).
    pub(crate) fn plant_in_club(
        &mut self,
        session: SessionId,
        pos: BlockPos,
        block: Block,
        (seed, refusals): (&str, i64),
        planted: i64,
    ) -> Result<EditApplied, WorldError> {
        let planter = self.account_of(session)?;
        let standing = self.club_standing(planter);
        let gardener = standing.is_some_and(|standing| standing.has(Permission::Gardening));
        if !gardener || refusals & NOT_IN_CLUB_WORLD != 0 {
            return Err(self.object_rejection(pos, RejectReason::Club));
        }
        if self.club_garden_full() {
            return Err(self.object_rejection(pos, RejectReason::GardenFull));
        }
        let applied = self.edit(session, pos, block, EditCause::Place)?;
        if applied.change.is_some() {
            let plant = ClubPlant {
                planter: planter.0,
                seed: seed.to_owned(),
                planted,
                grown: None,
                tending: None,
                records: BTreeMap::new(),
            };
            self.club_garden.plants.insert(pos, plant);
            self.club_garden.touched();
        }
        Ok(applied)
    }

    /// The seed of the club garden's sprout at `pos`.
    pub(crate) fn club_sprout(&self, pos: BlockPos) -> Option<String> {
        let plant = self.club_garden.plants.get(&pos)?;
        plant.grown.is_none().then(|| plant.seed.clone())
    }

    /// The loot tag of the club garden's resource plant at `pos`, which its break gives.
    pub(crate) fn club_grown_tag(&self, pos: BlockPos) -> Option<String> {
        let plant = self.club_garden.plants.get(&pos)?.grown.as_deref()?;
        let tag = &self.content.plants.plant(plant)?.tag;
        (!tag.is_empty()).then(|| tag.clone())
    }

    /// The club garden's cell at `pos` was edited by `by`: it is planted no more, its upkeep
    /// entity goes, and a planted cell broken is logged (46, or 47 for a rare plant).
    pub(crate) fn club_plant_edited(&mut self, pos: BlockPos, by: AccountId) -> Vec<Outgoing> {
        let Some((plant, gone)) = self.club_plant_gone(pos) else {
            return Vec::new();
        };
        let name = plant.grown.as_deref().unwrap_or(&plant.seed);
        let entry = match self.rare_name(name) {
            Some(key) => LogKind::GardenDestructionRare.at(0).count(1).text(key),
            None => LogKind::GardenDestructionCommon.at(0).count(1),
        };
        self.club_garden.news.logs.push(entry.by(by));
        gone
    }

    /// The club garden's cell at `pos` is planted no more: its plant, and its upkeep entity taken
    /// away. The entity goes by its id, as the block that named it is gone by now.
    fn club_plant_gone(&mut self, pos: BlockPos) -> Option<(ClubPlant, Vec<Outgoing>)> {
        let plant = self.club_garden.plants.remove(&pos)?;
        self.club_garden.touched();
        let gone = self.club_garden.upkeep.remove(&pos).map(|entity| {
            self.club_garden.news.listed = true;
            self.to_all(&WorldEvent::ObjectRemoved {
                id: fixture_id(entity),
                cell: pos,
                entity: Some(entity),
            })
        });
        Some((plant, gone.unwrap_or_default()))
    }

    /// Whether the cell at `pos` still holds the block of `plant`, by its kind. A small plant's or a
    /// decoration's is of any kind.
    fn club_plant_stands(&self, pos: BlockPos, plant: &ClubPlant) -> bool {
        let Some(block) = self.edits.get(pos).filter(|block| !block.is_air()) else {
            return false;
        };
        let own = match &plant.grown {
            None => Some(SPROUT_KIND),
            Some(grown) => (self.content.plants.item(grown))
                .map(|item| item.kind)
                .filter(|&kind| matches!(kind, RESOURCE_PLANT_KIND | GARDEN_PLANT_KIND)),
        };
        let material = block.id().and_then(|id| self.content.blocks.material(id));
        own.is_none_or(|own| material.is_some_and(|material| material.block_type == own))
    }

    /// Cells of the world changed. A due sprout under one may have its light now: the next sweep
    /// looks at it again.
    pub(crate) fn club_light_changed(&mut self, changed: &[BlockPos]) {
        let under = |(pos, plant): (&BlockPos, &ClubPlant)| {
            let over = |at: &BlockPos| (at.x, at.z) == (pos.x, pos.z) && at.y > pos.y;
            plant.grown.is_none() && changed.iter().any(over)
        };
        if self.club_garden.plants.iter().any(under) {
            self.club_garden.due = i64::MIN;
        }
    }

    /// The name key of the item `path` when it is Rare or rarer (the club log's rare lines).
    fn rare_name(&self, path: &str) -> Option<String> {
        let item = self.content.items.get(path)?;
        (item.effective_rarity() >= item_rarity::RARE).then(|| item.name_key.clone())
    }

    /// The upkeep entity of the club garden's plant at `pos` ([`garden::upkeep_view`]).
    pub(crate) fn club_upkeep_view(&self, pos: BlockPos) -> Option<ObjectView> {
        let plant = self.club_garden.plants.get(&pos)?;
        let entity = *self.club_garden.upkeep.get(&pos)?;
        let upkeep = self.content.blocks.upkeep(self.edits.get(pos)?.id()?)?;
        let tending = plant.tending.as_ref()?;
        let planter = AccountId(plant.planter);
        Some(garden::upkeep_view(upkeep, pos, tending, planter, entity))
    }

    /// The upkeep entities of the club garden's plants whose column `pick` takes, by its origin.
    pub(crate) fn club_upkeep_views(&self, pick: impl Fn([i32; 2]) -> bool) -> Vec<ObjectView> {
        let cells = self.club_garden.upkeep.keys();
        let picked = cells.filter(|pos| pick(column_origin(pos.x, pos.z)));
        picked
            .filter_map(|&pos| self.club_upkeep_view(pos))
            .collect()
    }

    /// The body the club garden's plant at `pos` carries: its item's with its upkeep entity and
    /// upkeep ([`garden::plant_body`]); `None` for a sprout or a cell not planted.
    pub(crate) fn club_plant_body(&self, pos: BlockPos) -> Option<Arc<[u8]>> {
        let plant = self.club_garden.plants.get(&pos)?;
        let (grown, tending) = (plant.grown.as_ref()?, plant.tending.as_ref()?);
        let entity = *self.club_garden.upkeep.get(&pos)?;
        let template = self.content.blocks.body(self.edits.get(pos)?.id()?)?;
        garden::plant_body(template, entity, grown, tending)
    }

    /// Whether the plant at `pos` is shared ([`garden::shared`]).
    fn club_plant_shared(&self, pos: BlockPos) -> bool {
        let template = (self.edits.get(pos).and_then(|block| block.id()))
            .and_then(|id| self.content.blocks.body(id));
        template.is_none_or(|template| garden::shared(template))
    }

    /// The sunlight of `pos`: open sky over it to the world's top (crate::garden's rule).
    fn club_sun(&self, pos: BlockPos) -> u32 {
        let see_through = &self.content.data.tuning().gardening.see_through;
        let (open, top) = (self.is_open(), self.config.bounds.max()[1]);
        let lit = |y| {
            let cell = self.cell_at(BlockPos::new(pos.x, y, pos.z), open);
            cell.is_none_or(|cell| garden::lets_light(cell.kind, see_through))
        };
        if (pos.y + 1..=top).all(lit) {
            OPEN_SKY
        } else {
            0
        }
    }

    /// The club garden grown to `now`, Unix ms, when due (crate::club_garden). A planted cell
    /// whose block is gone (a reset, a terraform) or another's (a framework, a stamp) is planted no
    /// more. Each sprout due grows by its sunlight, a garden plant with an upkeep entity. Each
    /// garden plant is tended.
    pub(crate) fn tend_club_garden(&mut self, now: i64) -> Vec<Outgoing> {
        if !self.keeps_club_garden() {
            return Vec::new();
        }
        let mut events = Vec::new();
        let stale: Vec<BlockPos> = (self.club_garden.plants.iter())
            .filter(|&(&pos, plant)| !self.club_plant_stands(pos, plant))
            .map(|(&pos, _)| pos)
            .collect();
        for pos in stale {
            let gone = self.club_plant_gone(pos);
            events.extend(gone.into_iter().flat_map(|(_, gone)| gone));
        }
        if now < self.club_garden.due {
            return events;
        }
        let content = Arc::clone(&self.content);
        let facing = content.data.tuning().gardening.facing;
        let mut next = i64::MAX;
        let mut due = Vec::new();
        for (&pos, plant) in self
            .club_garden
            .plants
            .iter()
            .filter(|(_, p)| p.grown.is_none())
        {
            let Some(sprout) = content.plants.sprout(&plant.seed) else {
                continue;
            };
            let at = plant
                .planted
                .saturating_add(sprout.seconds.saturating_mul(1000));
            if at <= now {
                due.push((pos, sprout, at));
            } else {
                next = next.min(at);
            }
        }
        let (mut cells, mut spawns) = (Vec::new(), Vec::new());
        for (pos, sprout, at) in due {
            let sun = self.club_sun(pos);
            let Some(plant) = self.club_garden.plants.get(&pos) else {
                continue;
            };
            let mut dice = dice(plant.planter, pos, plant.planted);
            let Some((grown, block)) = garden::draw(sprout, sun, &content.blocks, &mut dice) else {
                continue;
            };
            let Ok(permit) = guard::authorize_stamp(&self.rules(), pos) else {
                continue;
            };
            let material = content.blocks.material(block);
            let kind = material.map(|material| material.block_type);
            let row = content.plants.garden(&grown);
            let tending = row
                .filter(|_| kind == Some(GARDEN_PLANT_KIND))
                .and_then(|row| Tending::sprouted(row, at, facing));
            self.edits.apply(&permit, Block::Palette(block));
            if let Some(tending) = &tending {
                self.edits.set_word(pos, Some(tending.word()));
                self.club_garden.upkeep.insert(pos, self.sim.ids.next());
                spawns.push(pos);
            }
            if let Some(plant) = self.club_garden.plants.get_mut(&pos) {
                (plant.grown, plant.tending) = (Some(grown), tending);
            }
            cells.push(BlockChange {
                pos,
                block: Block::Palette(block),
            });
        }
        let mut changed = Vec::new();
        for (&pos, plant) in &mut self.club_garden.plants {
            let (Some(grown), Some(tending)) = (&plant.grown, &mut plant.tending) else {
                continue;
            };
            let Some(row) = content.plants.garden(grown) else {
                continue;
            };
            let (was, state) = (tending.clone(), tending.state);
            next = next.min(tending.tend(row, now, &mut dice(plant.planter, pos, tending.stamp)));
            if *tending != was && !spawns.contains(&pos) {
                let stage = (tending.state != state).then_some(tending.state);
                changed.push((pos, stage, tending.word()));
            }
        }
        self.club_garden.due = next;
        if !cells.is_empty() || !changed.is_empty() {
            self.club_garden.unsaved = true;
        }
        self.club_garden.news.listed |= !spawns.is_empty();
        for pos in spawns {
            if let Some(upkeep) = self.club_upkeep_view(pos) {
                events.extend(self.upkeep_shown(&upkeep));
            }
        }
        events.extend(self.tell_changes(cells, None));
        events.extend(self.club_plants_shown(changed, WorldEvent::PlantsChanged));
        events
    }

    /// The event `shown` of the club garden's plants `plants`, each with its new state when that
    /// changed and its cell word, to the players that hold each one's column; a changed state is
    /// written to its cell first.
    fn club_plants_shown(
        &mut self,
        plants: Vec<(BlockPos, Option<u32>, u32)>,
        shown: fn(Vec<(BlockPos, Option<u32>)>) -> WorldEvent,
    ) -> Vec<Outgoing> {
        let mut columns: BTreeMap<[i32; 2], Vec<(BlockPos, Option<u32>)>> = BTreeMap::new();
        for (pos, stage, word) in plants {
            if stage.is_some() {
                self.edits.set_word(pos, Some(word));
            }
            let column = columns.entry(column_origin(pos.x, pos.z));
            column.or_default().push((pos, stage));
        }
        columns
            .into_values()
            .flat_map(|plants| self.plants_shown(plants, shown))
            .collect()
    }

    /// The club garden's plants with an upkeep entity whose cell and entity `meets` takes, each
    /// with its upkeep interactive.
    fn club_reached(&self, meets: impl Fn(BlockPos, EntityId) -> bool) -> Vec<(BlockPos, String)> {
        let reached = self.club_garden.upkeep.iter();
        let reached = reached.filter(|&(&pos, &entity)| meets(pos, entity));
        let upkeep = |(&pos, _): (&BlockPos, &EntityId)| {
            let upkeep = self.content.blocks.upkeep(self.edits.get(pos)?.id()?)?;
            Some((pos, upkeep.to_owned()))
        };
        reached.filter_map(upkeep).collect()
    }

    /// The upkeep interactives of the club garden's plants whose cell and upkeep entity `meets`
    /// takes, each once.
    pub(crate) fn club_upkeeps(
        &self,
        meets: impl Fn(BlockPos, EntityId) -> bool,
    ) -> BTreeSet<String> {
        let reached = self.club_reached(meets).into_iter();
        reached.map(|(_, upkeep)| upkeep).collect()
    }

    /// `session`'s player waters at `now`, Unix ms, with `source` what `reach` meets of the club
    /// garden's plants. It waters by an amount those whose upkeep `allowed` names
    /// ([`garden::gives`]). It waters a shared plant's upkeep, else the player's own record of it,
    /// rolled first (`FUN_1406815e0`). Logged (50) with the count. [`WorldEvent::PlantsWatered`]
    /// goes for the shared.
    pub(crate) fn club_water(
        &mut self,
        session: SessionId,
        source: &str,
        allowed: &[String],
        reach: &Reach,
        now: i64,
    ) -> Vec<Outgoing> {
        let Ok(account) = self.account_of(session) else {
            return Vec::new();
        };
        let content = Arc::clone(&self.content);
        let reached = self.club_reached(|pos, _| reach.meets(pos));
        let (mut watered, mut shown) = (0, Vec::new());
        for (pos, upkeep) in reached {
            let give = garden::gives(&upkeep, source, &content.plants, allowed);
            let shared = self.club_plant_shared(pos);
            let Some(plant) = self.club_garden.plants.get_mut(&pos) else {
                continue;
            };
            let (Some(grown), Some(tending)) = (&plant.grown, &mut plant.tending) else {
                continue;
            };
            let Some((row, give)) = content.plants.garden(grown).zip(give) else {
                continue;
            };
            if shared {
                let state = tending.state;
                if tending.water(row, give, now) {
                    watered += 1;
                    let stage = (tending.state != state).then_some(tending.state);
                    shown.push((pos, stage, tending.word()));
                }
                continue;
            }
            let record = plant.records.entry(account.0);
            let record = record.or_insert_with(|| tending.record());
            record.tend(row, now, &mut dice(account.0, pos, record.stamp));
            if record.water(row, give, now) {
                watered += 1;
                self.club_garden.news.records.insert(account);
            }
        }
        if watered > 0 {
            let entry = LogKind::GardenUpkeep.at(0).by(account).count(watered);
            self.club_garden.news.logs.push(entry);
            self.club_garden.touched();
        }
        self.club_plants_shown(shown, WorldEvent::PlantsWatered)
    }

    /// `session`'s player harvests at `now`, Unix ms, what `meets` takes of the club garden's
    /// ready plants whose upkeep `allowed` names: a shared plant's upkeep, else its own record
    /// ([`Tending::harvest`]).
    pub(crate) fn club_harvest(
        &mut self,
        session: SessionId,
        meets: impl Fn(BlockPos, EntityId) -> bool,
        allowed: &[String],
        now: i64,
    ) -> (Vec<Harvested>, Vec<Outgoing>) {
        let Ok(account) = self.account_of(session) else {
            return (Vec::new(), Vec::new());
        };
        let content = Arc::clone(&self.content);
        let reached = self.club_reached(meets).into_iter();
        let reached = reached.filter(|(_, upkeep)| {
            let upkeep = content.plants.upkeep(upkeep);
            upkeep.is_some_and(|upkeep| allowed.contains(&upkeep.path))
        });
        let reached: Vec<(BlockPos, bool)> = reached
            .map(|(pos, _)| (pos, self.club_plant_shared(pos)))
            .collect();
        let (mut harvested, mut shown) = (Vec::new(), Vec::new());
        for (pos, shared) in reached {
            let Some(plant) = self.club_garden.plants.get_mut(&pos) else {
                continue;
            };
            let (Some(grown), Some(tending)) = (&plant.grown, &mut plant.tending) else {
                continue;
            };
            let Some(row) = content.plants.garden(grown) else {
                continue;
            };
            let tending = if shared {
                tending
            } else {
                let Some(record) = plant.records.get_mut(&account.0) else {
                    continue;
                };
                self.club_garden.news.records.insert(account);
                record
            };
            if let Some(tag) = tending.harvest(row, now) {
                let state = tending.state;
                if shared {
                    shown.push((pos, Some(state), tending.word()));
                }
                let plant = grown.clone();
                harvested.push(Harvested {
                    pos,
                    plant,
                    tag,
                    state,
                });
            }
        }
        if harvested.is_empty() {
            return (harvested, Vec::new());
        }
        self.club_garden.touched();
        let rare: Vec<String> = (harvested.iter())
            .filter_map(|plant| self.rare_name(&plant.plant))
            .collect();
        let common = (harvested.len() - rare.len()) as i64;
        let logs = &mut self.club_garden.news.logs;
        if common > 0 {
            logs.push(LogKind::GardenHarvestCommon.at(0).by(account).count(common));
        }
        for key in rare {
            logs.push(
                LogKind::GardenHarvestRare
                    .at(0)
                    .by(account)
                    .count(1)
                    .text(key),
            );
        }
        for &(pos, _, word) in &shown {
            self.edits.set_word(pos, Some(word));
        }
        let plants = shown.into_iter().map(|(pos, stage, _)| (pos, stage));
        let events = self.to_all(&WorldEvent::PlantsHarvested(plants.collect()));
        (harvested, events)
    }

    /// `session`'s player's Insta-Grower `grower` used at `now`, Unix ms, its feet at `feet`: each
    /// club sprout of the kind it names within its radius that grows into something there is made
    /// due, as a cornerstone's ([`Instance::hasten`]). Whether any was.
    pub(crate) fn club_hasten(&mut self, feet: [f32; 3], grower: &InstaGrower, now: i64) -> bool {
        let content = Arc::clone(&self.content);
        let near = |pos: BlockPos| {
            let centre = [pos.x as f32 + 0.5, pos.y as f32 + 0.5, pos.z as f32 + 0.5];
            let gap = [0, 1, 2].map(|axis| centre[axis] - feet[axis]);
            gap.iter().map(|v| v * v).sum::<f32>().sqrt() <= grower.radius
        };
        let sprouts: Vec<(BlockPos, i64)> = (self.club_garden.plants.iter())
            .filter(|(pos, plant)| plant.grown.is_none() && near(**pos))
            .filter_map(|(&pos, plant)| {
                let id = self.edits.get(pos)?.id()?;
                let kind = content.blocks.material(id)?.block_type;
                let sprout = content.plants.sprout(&plant.seed)?;
                let due = now.saturating_sub(sprout.seconds.saturating_mul(1000));
                let fits = garden::fits_sun(sprout, self.club_sun(pos), &content.blocks);
                (kind == grower.kind && plant.planted > due && fits).then_some((pos, due))
            })
            .collect();
        for &(pos, due) in &sprouts {
            if let Some(plant) = self.club_garden.plants.get_mut(&pos) {
                plant.planted = due;
            }
        }
        if !sprouts.is_empty() {
            self.club_garden.touched();
        }
        !sprouts.is_empty()
    }

    /// `session`'s player's client asks of the plant whose upkeep entity is `entity` at `now`
    /// (`TouchGardening`, `FUN_140681310`). For one that is not shared and has not withered,
    /// its record is made (its stamp the grow start). Or it is rolled and restamped when due.
    pub(crate) fn touch_club_plant(
        &mut self,
        session: SessionId,
        entity: EntityId,
        now: i64,
    ) -> bool {
        let Ok(account) = self.account_of(session) else {
            return false;
        };
        let Some(pos) = self.club_garden.cell_of(entity) else {
            return false;
        };
        if self.club_plant_shared(pos) {
            return false;
        }
        let content = Arc::clone(&self.content);
        let Some(plant) = self.club_garden.plants.get_mut(&pos) else {
            return false;
        };
        let (Some(grown), Some(tending)) = (&plant.grown, &plant.tending) else {
            return false;
        };
        let Some(row) = content.plants.garden(grown).filter(|_| !tending.withered()) else {
            return false;
        };
        let changed = match plant.records.get_mut(&account.0) {
            None => {
                plant.records.insert(account.0, tending.record());
                true
            }
            Some(record) => {
                let was = record.clone();
                record.tend(row, now, &mut dice(account.0, pos, record.stamp));
                *record != was
            }
        };
        if changed {
            self.club_garden.news.records.insert(account);
            self.club_garden.touched();
        }
        changed
    }

    /// `account`'s records of the club garden's plants that are not shared, each by the plant's
    /// upkeep entity (its 0x3A0 f1).
    #[must_use]
    pub fn club_records(&self, account: AccountId) -> Vec<(EntityId, Tending)> {
        let upkeep = &self.club_garden.upkeep;
        (self.club_garden.plants.iter())
            .filter_map(|(pos, plant)| {
                let record = plant.records.get(&account.0)?;
                Some((*upkeep.get(pos)?, record.clone()))
            })
            .collect()
    }

    /// This club's world's `gardeningservice` lists (crate::club_garden); `None` elsewhere.
    #[must_use]
    pub fn club_garden_listing(&self) -> Option<GardenListing> {
        if !self.keeps_club_garden() {
            return None;
        }
        let mut listing = GardenListing {
            cap: self.garden_cap(),
            ..GardenListing::default()
        };
        for (&pos, &entity) in &self.club_garden.upkeep {
            let chunk = [pos.x.div_euclid(16), pos.z.div_euclid(16)];
            if self.club_plant_shared(pos) {
                listing.shared.push((entity, chunk));
            } else {
                listing.own.push((entity, chunk));
            }
        }
        Some(listing)
    }

    /// What its club garden did since the last call (crate::club_garden), and its club.
    pub(crate) fn take_garden_news(&mut self) -> Option<(crate::clubs::ClubId, GardenNews)> {
        let club = self.club()?;
        let news = std::mem::take(&mut self.club_garden.news);
        (!news.is_empty()).then_some((club, news))
    }

    /// The club garden's next growth, Unix ms ([`crate::instance::Rest`]).
    pub(crate) fn club_garden_due(&self) -> Option<i64> {
        let due = self.club_garden.due;
        (self.keeps_club_garden() && due != i64::MAX).then_some(due)
    }
}
