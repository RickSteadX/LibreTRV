//! A run's players on the world host (D3c; plan D3c, `libretrv_world::delves::{dpd, death}`):
//!
//! - a player's seat at its join: its DelvePlayerData from its account ([`dpd::Seed::of`]: the
//!   mode's pair of the class it queued with, else its active class; its karma counts; its power
//!   rank), written before the next flush tells it as op 1;
//! - a rating fact (`RecordsPart::Rated`): the pair kept in its `DelveRecord`;
//! - a tombstone's 0xCE: the world's epitaph with the player's shown name, in the spawn.

use libretrv_entity::{Delta, Val};
use libretrv_store::{Store, WorldId};
use libretrv_world::delves::dpd::{self, Seed};
use libretrv_world::delves::rating::Pair;
use libretrv_world::delves::store::DelveRecord;
use libretrv_world::{DelveKind, EntityId, SessionId};
use tracing::warn;

use super::super::WorldHost;

/// 0xCE, the sign text (FACT): f0 the title, f1 the text, each a format string.
const SIGN: u64 = 0xCE;

impl WorldHost {
    /// The class (wire number) `session`'s player is rated on in the delve `world`: the one it
    /// queued with, else its active one.
    fn delve_class(&self, session: SessionId, world: WorldId) -> Option<i64> {
        let account = self.members.get(&session)?.account;
        let rows = &self.registry.delve(world)?.order().ratings;
        let queued = rows.iter().find(|row| row.account == account);
        let queued = queued.map(|row| row.class).filter(|&class| class >= 0);
        queued.or_else(|| self.classes.wire(self.active_class(session)?))
    }

    /// `session`'s player, just joined to `world`, takes its seat when `world` is a delve's
    /// (module docs).
    pub(in crate::world::host) fn delve_seat_record(
        &mut self,
        store: &mut Store,
        session: SessionId,
        world: WorldId,
    ) {
        let Some(kind) = self.registry.delve(world).map(|delve| delve.order().mode) else {
            return;
        };
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let (account, entity, karma) = (member.account, member.entity, member.karma.clone());
        let record = DelveRecord::load(store, account).unwrap_or_else(|error| {
            warn!(%error, "a delve record did not read; a seat takes the defaults");
            DelveRecord::default()
        });
        let class = self.delve_class(session, world).unwrap_or(-1);
        let power_rank = (self.classes.class(class))
            .and_then(|class| self.registry.class_power_rank(session, class))
            .or_else(|| self.registry.power_rank(session))
            .unwrap_or(0);
        let seed = Seed::of(kind, &record, karma.as_ref(), class, power_rank);
        if let Some(delve) = self.registry.delve_mut(world) {
            dpd::seat(delve, entity, &seed);
        }
    }

    /// `session`'s player's rating pair is `pair` after a tier of a delve of `kind`: kept in its
    /// record.
    pub(in crate::world::host) fn delve_rated(
        &mut self,
        store: &mut Store,
        session: SessionId,
        kind: DelveKind,
        pair: Pair,
    ) {
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return;
        };
        let Some(world) = self.registry.world_of(session) else {
            return;
        };
        let class = self.delve_class(session, world).unwrap_or(-1);
        let mut record = match DelveRecord::load(store, account) {
            Ok(record) => record,
            Err(error) => {
                warn!(%error, "a delve record did not read; its rating is not kept");
                return;
            }
        };
        if record.set_pair(kind, class, pair)
            && let Err(error) = record.save(store, account)
        {
            warn!(%error, "a delve rating was not stored");
        }
    }

    /// The 0xCE of the tombstone `to`'s world's player `victim` left, killed by `killer`: its
    /// epitaph (`libretrv_world::delves::death::epitaph`); `None` outside a delve.
    pub(in crate::world::host) fn delve_epitaph(
        &self,
        to: SessionId,
        victim: EntityId,
        killer: EntityId,
    ) -> Option<(u64, Vec<u8>)> {
        let world = self.registry.world_of(to)?;
        let instance = self.registry.instance(world)?;
        let epitaph = libretrv_world::delves::death::epitaph(instance, victim, killer)?;
        let dead = self.by_entity.get(&victim).copied();
        let shown = dead.and_then(|dead| self.members.get(&dead)?.shown_name.clone());
        let view = dead.and_then(|dead| instance.player(dead));
        let name = shown.or_else(|| view?.name).unwrap_or_default();
        let format = |parts: [String; 2]| Val::List(parts.into_iter().map(Val::Str).collect());
        let mut delta = Delta::new(SIGN).ok()?;
        delta.set(0, format([epitaph.title, name])).ok()?;
        delta.set(1, format([epitaph.key, epitaph.arg])).ok()?;
        Some((delta.wire(), delta.encode()))
    }
}
