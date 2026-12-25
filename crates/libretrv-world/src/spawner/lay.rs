//! Lays the residents of an adventure world's columns: at once on the world's thread, or on a
//! ground thread ahead of the players ([`crate::ground_pool`]), the same either way.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use libretrv_store::Aabb;

use super::{
    Laying, OpenGround, PointMemo, Prop, Resident, Spawner, flakbeard, populate_with, props_with,
};
use crate::columns::ColumnTerrain;
use crate::{AdventureGround, WorldContent};

/// How long a check waits for a ground thread to lay the columns a waking player might reach,
/// before the world's thread lays them itself.
const LAY_WAIT: Duration = Duration::from_secs(1);

/// Columns to lay, and all that lays them.
pub(crate) struct Lay {
    pub(crate) origins: Vec<[i32; 2]>,
    pub(crate) ground: Arc<AdventureGround>,
    pub(crate) content: Arc<WorldContent>,
    pub(crate) bounds: Aabb,
    /// The world's spawn point.
    pub(crate) spawn: [f32; 3],
}

/// A laying's result.
struct Laid {
    /// The world's residents of a spot of their own, where the laying looked for them.
    placed: Option<Vec<Resident>>,
    columns: Vec<([i32; 2], Vec<Prop>, Vec<Resident>)>,
    memo: PointMemo,
}

/// A laying on a ground thread.
#[derive(Debug)]
pub(super) struct Ahead(Receiver<Laid>);

impl Lay {
    /// Lays the columns, the points model's laid before in `memo`; `first` for the world's first
    /// columns, before which its residents of a spot of their own are found.
    fn run(self, first: bool, mut memo: PointMemo) -> Laid {
        let (ground, content) = (&*self.ground, &*self.content);
        let open = OpenGround {
            ground,
            bounds: &self.bounds,
        };
        // A kind the world knows searches as its prefab says; every kind is known where the
        // content holds none (tests without the install).
        let known = &content.mob_kinds;
        let search = |kind| match known.get(&kind) {
            Some(kind) => Some(kind.prefab.search.unwrap_or(crate::mobs::ROSTER_SEARCH)),
            None => known.is_empty().then_some(crate::mobs::ROSTER_SEARCH),
        };
        let recipe = ground.recipe();
        let laying = Laying {
            seed: u64::from(ground.world().seed),
            spawn: self.spawn,
            level: ground.world().tier.get(),
            npc_tags: recipe.lists_npc_tags(),
            quest_elites: recipe.promotes_quest_elites(),
            world_boss: recipe.world_boss_share(),
            invasion: recipe.lists_invasion(),
            data: &content.data,
            search: &search,
        };
        // Flakbeard's spot, once a world ([`flakbeard`]).
        let placed = first.then(|| {
            flakbeard(ground, &open, &content.data)
                .into_iter()
                .collect()
        });
        let mut lay = |origin| {
            let props = props_with(origin, &open, &laying, &mut memo);
            let residents = populate_with(origin, &open, &laying, &mut memo);
            (origin, props, residents)
        };
        Laid {
            placed,
            columns: self.origins.into_iter().map(&mut lay).collect(),
            memo,
        }
    }
}

impl Spawner {
    /// Lays the columns of `lay` now.
    pub(crate) fn lay_now(&mut self, lay: Lay) {
        let laid = lay.run(self.placed.is_none(), std::mem::take(&mut self.memo));
        self.settle_laid(laid);
    }

    /// Has a ground thread of `terrain` lay the columns of `lay`, one laying at a time; lays them
    /// now without ground threads.
    pub(crate) fn lay_ahead(&mut self, terrain: Option<&ColumnTerrain>, lay: Lay) {
        let Some(terrain) = terrain.filter(|terrain| terrain.is_pooled()) else {
            return self.lay_now(lay);
        };
        let (first, memo) = (self.placed.is_none(), std::mem::take(&mut self.memo));
        let (done, laid) = channel();
        terrain.queue(move || {
            // A world gone meanwhile needs it no more.
            let _ = done.send(lay.run(first, memo));
        });
        self.ahead = Some(Ahead(laid));
    }

    /// Takes in what a ground thread laid since the last call. Returns whether one is still at it.
    pub(crate) fn take_laid(&mut self) -> bool {
        let Some(Ahead(laid)) = &self.ahead else {
            return false;
        };
        match laid.try_recv() {
            Ok(laid) => self.settle_laid(laid),
            Err(TryRecvError::Empty) => return true,
            // It panicked: its columns are laid anew.
            Err(TryRecvError::Disconnected) => {}
        }
        self.ahead = None;
        false
    }

    /// Whether the check at `now` waits for a ground thread, at most [`LAY_WAIT`]: one is laying
    /// and a column of `reached` has no residents yet.
    pub(crate) fn waits_for(&mut self, reached: &[[i32; 2]], now: Instant) -> bool {
        let laid = |origin: &[i32; 2]| self.columns.contains_key(origin);
        let lacking = self.ahead.is_some() && !reached.iter().all(laid);
        let since = *self.waiting.get_or_insert(now);
        let waits = lacking && now.saturating_duration_since(since) < LAY_WAIT;
        if !waits {
            self.waiting = None;
        }
        waits
    }

    fn settle_laid(&mut self, laid: Laid) {
        if self.placed.is_none() {
            self.placed = laid.placed;
        }
        for (origin, props, residents) in laid.columns {
            // The world's thread may have laid it meanwhile.
            if !self.columns.contains_key(&origin) {
                self.settle_column(origin, props, residents);
                self.laid += 1;
            }
        }
        if laid.memo.len() > self.memo.len() {
            self.memo = laid.memo;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::columns::{ColumnSet, ShellTemplate};
    use crate::ground_pool::GroundPool;
    use crate::test_rig::{class, palette};
    use crate::worlds::{TierWorld, ZoneLevel};
    use crate::{BlockCatalog, ClassCatalog, column_origin};

    /// A ground thread lays the residents the world's thread lays, one laying at a time, and the
    /// check waits for it a second at most.
    #[test]
    fn ground_threads_lay_the_same() {
        let blocks = BlockCatalog::from_palette(&palette()).unwrap();
        let classes = ClassCatalog::from_classes(&[class("knight")]).unwrap();
        let content = Arc::new(WorldContent::new(blocks, classes));
        let world = TierWorld::new(ZoneLevel::new(10).unwrap(), 7);
        let ground = AdventureGround::new(world, ShellTemplate::blank()).unwrap();
        let [x, z] = ground.spawn_column();
        let set = ColumnSet::adventure(ground, []).unwrap();
        let ground = Arc::clone(set.adventure_ground().unwrap());
        let terrain = ColumnTerrain::from_set(set, &content.blocks, [x, z]).unwrap();
        let [x, z] = column_origin(x, z);
        let lay = |from: i32| Lay {
            origins: (0..64)
                .map(|i| [x + 16 * (i % 8), z + 16 * (from + i / 8)])
                .collect(),
            ground: Arc::clone(&ground),
            content: Arc::clone(&content),
            bounds: Aabb::from_corners([-8_192, 0, -8_192], [8_191, 255, 8_191]),
            spawn: [0.0, 100.0, 0.0],
        };
        let mut now = Spawner::default();
        now.lay_now(lay(8));
        now.lay_now(lay(16));

        // Without a pool it lays them at once.
        let mut ahead = Spawner::default();
        ahead.lay_ahead(Some(&terrain), lay(8));
        assert_eq!((ahead.take_laid(), ahead.columns.len()), (false, 64));
        let pool = GroundPool::new(1).unwrap();
        terrain.attach_pool(&pool);
        // The thread is held until the check has waited.
        let (go, gone) = channel::<()>();
        pool.spawn(move || {
            let _ = gone.recv();
        });
        let lacking = lay(16).origins;
        ahead.lay_ahead(Some(&terrain), lay(16));
        let began = Instant::now();
        assert!(ahead.take_laid());
        assert!(ahead.waits_for(&lacking, began));
        assert!(!ahead.waits_for(&lay(8).origins, began), "laid already");
        assert!(ahead.waits_for(&lacking, began));
        assert!(!ahead.waits_for(&lacking, began + LAY_WAIT));
        drop(go);
        while ahead.take_laid() {
            std::thread::yield_now();
        }
        assert!(now.columns.values().flatten().count() > 0);
        assert_eq!(ahead.columns, now.columns);
        assert_eq!(ahead.props, now.props);
        assert_eq!(ahead.laid, 128);
    }
}
