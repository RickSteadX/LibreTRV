//! A player's teleport's hits on its way (the neon ninja's Stasis Blade, its step NN10; FACT
//! `FUN_14075cf80`, `FUN_14075b990`, `FUN_14075b790`). At its end ([`crate::abilities`]) the line
//! runs from where the authority had the player to where it lands. Each hostile body within
//! [`DASH_RADIUS`] of it is hit once with the dash's f1, its f16 on each as a hit's, and
//! each block on it that bullets meet takes f1's block damage (ours, the cells the line crosses:
//! the exe's block query is unread).

use std::time::Instant;

use trove_content::tables::UseKind;

use super::{Target, sweep};
use crate::combat::{MOB_HEIGHT, TARGET_RADIUS, segment_segment};
use crate::events::{EntityId, Outgoing};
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
        let on_way = |target: &Target| target.hostile && meets(target, from, to);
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
}

/// Whether `target`'s body lies within [`DASH_RADIUS`] of the line from `from` to `to`: each of
/// its capsules, else the column of [`TARGET_RADIUS`] and [`MOB_HEIGHT`] on its feet.
fn meets(target: &Target, from: [f32; 3], to: [f32; 3]) -> bool {
    let mut cores = target.cores().peekable();
    if cores.peek().is_none() {
        let head = [target.feet[0], target.feet[1] + MOB_HEIGHT, target.feet[2]];
        return segment_segment(from, to, target.feet, head) <= DASH_RADIUS + TARGET_RADIUS;
    }
    cores.any(|core| segment_segment(from, to, core.from, core.to) <= DASH_RADIUS + core.radius)
}
