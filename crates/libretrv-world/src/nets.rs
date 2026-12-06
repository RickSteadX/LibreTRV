//! Fishing nets: the install's `item/fishing/nets/` (`libretrv_content::tables::Net`), with
//! data/fishing.yaml's `nets`.
//!
//! - A net is a bag item whose 0x7F8 throws as a 0x72 on the engine (FACT its s1 fields and
//!   defaults are the 0x72's and it takes the same `SetAimDirectionAndFire`, on 1020; INFERRED that
//!   it throws as one): its begin, one taken from its stack (s1 f9), its projectile, which liquids
//!   stop (0xAE f21), and at its impact its explosion (0x146).
//! - trvd checks the throw first ([`Registry::net_throw`]): the thrower holds a bait (WIKI "5 fish
//!   at once while a lure is active"; FACT `$FishNetFail_NoBait`) and as many open bag slots as the
//!   net lands fish (FACT `$FishNetFail_FullInventory`, its argument the count, INFERRED 5). Refused,
//!   nothing is taken or thrown ([`NetRefusal`]).
//! - The explosion's first tick asks its thrower's world (`NetAsk`). The first cell of the box of
//!   side 0x7F6 f0 about it (1.5; INFERRED a side, as a pole's probe is a 0.1 box) whose kind f2
//!   holds, a flowing kind through f3's pairs, lands the net's fish there: f1 when above 0, else
//!   `nets.fish` (5; the shipped nets' f1 is -3). Honey stays out, as no pole fishes it (ours).
//! - Each fish is a catch of its own ([`crate::fishing`]'s, with no pole): drawn with no boot ahead
//!   (ours: WIKI "5 fish"), one use of the bait, the Depths' procs, `FishCaught`, a pool's count.
//! - A net that finds no liquid drops back where it fell (INFERRED from its explosion's 0x4E, its
//!   own net, one).

use std::sync::Arc;
use std::time::Instant;

use libretrv_content::kiwi::Cell;
use libretrv_content::tables::{Net, prefab_key};
use libretrv_store::WorldId;
use tracing::{debug, warn};

use crate::events::{Outgoing, SessionId};
use crate::fishing::{FishingData, Landed};
use crate::geom::{BlockPos, Position};
use crate::instance::Instance;
use crate::inventory::ContainerKind;
use crate::loot::{ItemStack, LootDrop};
use crate::registry::Registry;

/// Why a net's throw was refused (module docs; data/telemetry.yaml `refusals`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetRefusal {
    /// No bait is held.
    NoBait,
    /// Fewer open bag slots than the net lands fish.
    NoRoom,
}

impl NetRefusal {
    /// The text key the client shows (FACT the 103-475 language file).
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::NoBait => "$FishNetFail_NoBait",
            Self::NoRoom => "$FishNetFail_FullInventory",
        }
    }
}

/// A net explosion's ask (module docs): its thrower, its prefab key and where it stands.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NetAsk {
    pub(crate) fisher: SessionId,
    pub(crate) explosion: String,
    pub(crate) at: [f32; 3],
}

/// The fish `net` lands (module docs).
fn fish_of(net: &Net, data: &FishingData) -> u32 {
    u32::try_from(net.fish)
        .ok()
        .filter(|fish| *fish > 0)
        .unwrap_or_else(|| data.net_fish())
}

impl Registry {
    /// What a throw of the item `prefab` by `session`'s player at `now` lands (module docs): the
    /// count of its fish, or why it is refused; `None` for an item that is no net or a player in no
    /// world.
    #[must_use]
    pub fn net_throw(
        &self,
        session: SessionId,
        prefab: &str,
        now: Instant,
    ) -> Option<Result<u32, NetRefusal>> {
        let content = self.content();
        let net = content.fishing.net(prefab)?;
        let fish = fish_of(net, content.data.fishing());
        let player = self.player(session)?;
        if player.held_bait(now).is_none() {
            return Some(Err(NetRefusal::NoBait));
        }
        let bag = player.inventory.container(ContainerKind::Adventure);
        let open = bag.map_or(0, |bag| {
            (0..bag.len()).filter(|at| bag.get(*at).is_none()).count()
        });
        if open < usize::try_from(fish).unwrap_or(usize::MAX) {
            return Some(Err(NetRefusal::NoRoom));
        }
        Some(Ok(fish))
    }

    /// The nets' asks of `world` taken up at `now` (module docs): each one's fish left to land as
    /// catches ([`Registry::land_catches`]), or its net dropped back. A drop that fails is logged.
    pub(crate) fn land_nets(&mut self, world: WorldId, now: Instant) -> Vec<Outgoing> {
        let content = Arc::clone(self.content());
        let Some(instance) = self.instance_mut(world) else {
            return Vec::new();
        };
        let mut events = Vec::new();
        for ask in std::mem::take(&mut instance.sim.nets) {
            let mut nets = content.fishing.nets.iter();
            let Some((item, net)) =
                nets.find(|(_, net)| prefab_key(&net.explosion) == ask.explosion)
            else {
                continue;
            };
            let Some(instance) = self.instance_mut(world) else {
                break;
            };
            if let Some(fished) = instance.net_cell(net, ask.at) {
                let fish = fish_of(net, content.data.fishing());
                debug!(fisher = %ask.fisher, fish, "a net landed in a liquid");
                let landed = Landed {
                    fisher: ask.fisher,
                    fished,
                    pole: None,
                };
                let landed = std::iter::repeat_n(landed, usize::try_from(fish).unwrap_or(0));
                instance.sim.catches.extend(landed);
                continue;
            }
            debug!(fisher = %ask.fisher, "a net landed on no liquid; it drops back");
            let [x, y, z] = ask.at;
            let drop = LootDrop {
                owner: ask.fisher,
                at: Position::new(x, y, z),
                items: vec![ItemStack::new(item.clone(), 1)],
            };
            match self.drop_loot(world, drop, now) {
                Ok(outcome) => events.extend(outcome.events),
                Err(error) => warn!(fisher = %ask.fisher, %error, "a net's drop back failed"),
            }
        }
        events
    }
}

impl Instance {
    /// The first cell of the box of side `net.reach` about `at` whose kind the net takes, its own
    /// cell first (module docs).
    fn net_cell(&self, net: &Net, at: [f32; 3]) -> Option<(BlockPos, Cell)> {
        let content = Arc::clone(self.content());
        let data = content.data.fishing();
        let open = self.is_open();
        let half = (net.reach / 2.0).clamp(0.0, 4.0);
        let cell_of = |p: [f32; 3]| {
            BlockPos::new(
                p[0].floor() as i32,
                p[1].floor() as i32,
                p[2].floor() as i32,
            )
        };
        let [lo, hi] = [at.map(|axis| axis - half), at.map(|axis| axis + half)];
        let (lo, hi) = (cell_of(lo), cell_of(hi));
        let mut cells = vec![cell_of(at)];
        for x in lo.x..=hi.x {
            for y in lo.y..=hi.y {
                for z in lo.z..=hi.z {
                    let pos = BlockPos::new(x, y, z);
                    if !cells.contains(&pos) {
                        cells.push(pos);
                    }
                }
            }
        }
        let takes = |cell: Cell| {
            let kind = i64::from(cell.kind);
            let still = (net.flows.iter())
                .find(|[flowing, _]| *flowing == kind)
                .map_or(kind, |[_, still]| *still);
            let pool = cell.kind == crate::fishing::FISHING_POOL;
            net.kinds.contains(&still) && (pool || data.liquid(cell).is_some())
        };
        cells.into_iter().find_map(|pos| {
            let cell = self.cell_at(pos, open)?;
            takes(cell).then_some((pos, cell))
        })
    }
}
