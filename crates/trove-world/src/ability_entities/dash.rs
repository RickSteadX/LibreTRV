//! A player's teleport's hits on its way (the neon ninja's Stasis Blade, its step NN10; FACT
//! `FUN_14075cf80`, `FUN_14075b990`, `FUN_14075b790`). At its end ([`crate::abilities`]) the line
//! runs from where the authority had the player to where it lands. Each hostile body within
//! [`DASH_RADIUS`] of it is hit once with the dash's f1, its f16 on each as a hit's, and
//! each block on it that bullets meet takes f1's block damage (ours, the cells the line crosses:
//! the exe's block query is unread).
//!
//! A charge's flight (the knight's Charge!, its step KN8; FACT `FUN_14075bd30`, `FUN_14075bfc0`,
//! `FUN_14075b990`) hits about its player's box centre: on its way, swept from the last position
//! its client reported to this one (ours: troved sees packets, not frames), each hostile body
//! within its f3 is hit once a use with its f12; where it stops, each in that sphere with its f1,
//! those its way hit too, and the cell a block ahead of that centre, along its jump, takes f1's
//! block damage when a block stands there (ours, the one cell: the exe's block query is unread).

use std::collections::BTreeSet;
use std::time::Instant;

use trove_content::tables::{Rush, UseKind};

use super::{Target, sweep};
use crate::combat::{MOB_HEIGHT, TARGET_RADIUS, segment_segment};
use crate::events::{EntityId, Outgoing};
use crate::geom::Position;
use crate::instance::Sim;
use crate::motion::Blocks;

/// The radius of a teleport's way, in blocks: its path query is a capsule of 1.0 about it (FACT
/// `FUN_14075cf80` → `FUN_14090ca10`, `FUN_140f56830`; the ninja's exe check X3).
pub(crate) const DASH_RADIUS: f32 = 1.0;

impl Sim {
    /// The hits of `owner`'s teleport at `path` on its way `(from, to)` at `now` over `blocks`
    /// (module docs): what they tell.
    pub(crate) fn dash(
        &mut self,
        blocks: &Blocks,
        owner: EntityId,
        path: &str,
        (from, to): ([f32; 3], [f32; 3]),
        now: Instant,
    ) -> Vec<Outgoing> {
        let content = std::sync::Arc::clone(&self.content);
        let Some(UseKind::Dash(dash)) = content.abilities.get(path).map(|use_| &use_.kind) else {
            return Vec::new();
        };
        let on_way = |target: &Target| target.hostile && meets(target, (from, to), DASH_RADIUS);
        let targets: Vec<Target> = self
            .targets(owner, now)
            .into_iter()
            .filter(on_way)
            .collect();
        let mut events =
            self.hit_targets(blocks, (owner, owner, None), (&targets, &dash.hit), now, 0);
        if let Some(attack) = dash.hit.hit.block_attack() {
            for cell in sweep::crossed(from, to, blocks) {
                events.extend(self.wear_cell(blocks, owner, cell, attack, now));
            }
        }
        events
    }

    /// The path hit of `owner`'s charge `rush` at `now`, its feet gone from `from` to `to` over
    /// `blocks` (module docs): each hostile not in `hit`, which takes them in. What it tells.
    pub(crate) fn rush_path(
        &mut self,
        blocks: &Blocks,
        owner: EntityId,
        rush: &Rush,
        (from, to): ([f32; 3], [f32; 3]),
        hit: &mut BTreeSet<EntityId>,
        now: Instant,
    ) -> Vec<Outgoing> {
        let Some(lift) = self.lift(owner, now) else {
            return Vec::new();
        };
        let way = (lifted(from, lift), lifted(to, lift));
        let new = |target: &Target| !hit.contains(&target.entity);
        let targets: Vec<Target> = (self.targets(owner, now).into_iter())
            .filter(|target| target.hostile && new(target) && meets(target, way, rush.radius))
            .collect();
        hit.extend(targets.iter().map(|target| target.entity));
        self.hit_targets(blocks, (owner, owner, None), (&targets, &rush.path), now, 0)
    }

    /// The end hit of `owner`'s charge `rush` at `now` where it stands, its jump heading along
    /// `heading` (module docs). What it tells.
    pub(crate) fn rush_end(
        &mut self,
        blocks: &Blocks,
        owner: EntityId,
        rush: &Rush,
        heading: [f32; 3],
        now: Instant,
    ) -> Vec<Outgoing> {
        let Some(centre) = self.box_centre(owner, now) else {
            return Vec::new();
        };
        let near = |target: &Target| target.hostile && meets(target, (centre, centre), rush.radius);
        let targets: Vec<Target> = self.targets(owner, now).into_iter().filter(near).collect();
        let mut events =
            self.hit_targets(blocks, (owner, owner, None), (&targets, &rush.end), now, 0);
        let flat = heading[0].hypot(heading[2]);
        let ahead = || {
            let (x, z) = (centre[0] + heading[0] / flat, centre[2] + heading[2] / flat);
            Position::new(x, centre[1], z).block()
        };
        let cell = if flat > 0.0 { ahead() } else { None };
        let cell = cell.filter(|cell| blocks.bullet_block(*cell).is_some());
        if let (Some(cell), Some(attack)) = (cell, rush.end.hit.block_attack()) {
            events.extend(self.wear_cell(blocks, owner, cell, attack, now));
        }
        events
    }

    /// How far above its feet `id`'s box centre stands at `now`.
    fn lift(&self, id: EntityId, now: Instant) -> Option<f32> {
        Some(self.box_centre(id, now)?[1] - self.at(id, now)?[1])
    }
}

/// `feet` raised by `lift`.
fn lifted([x, y, z]: [f32; 3], lift: f32) -> [f32; 3] {
    [x, y + lift, z]
}

/// Whether `target`'s body lies within `radius` of the line from `from` to `to`: each of its
/// capsules, else the column of [`TARGET_RADIUS`] and [`MOB_HEIGHT`] on its feet.
fn meets(target: &Target, (from, to): ([f32; 3], [f32; 3]), radius: f32) -> bool {
    let mut cores = target.cores().peekable();
    if cores.peek().is_none() {
        let head = [target.feet[0], target.feet[1] + MOB_HEIGHT, target.feet[2]];
        return segment_segment(from, to, target.feet, head) <= radius + TARGET_RADIUS;
    }
    cores.any(|core| segment_segment(from, to, core.from, core.to) <= radius + core.radius)
}
