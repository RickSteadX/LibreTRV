//! A run's records on the world host (D6c; plan D6c): the facts a delve's world tells each player
//! (`libretrv_world::delves::records`), kept in its account and shown on its own entity, in the
//! frame of the event (the engine pass).
//!
//! - A tier's end: the Star Bar's `delve_tier` row (data/rewards.yaml) with a quest chest's
//!   counts (`QuestsCompleted`, `DungeonsRank3Completed`), karma `DelveCompletionMinor` and
//!   `DelveCompletionMajor` +1 (0x2A4 whole, as a lockbox open sends it), `Act::DelveCleared`,
//!   and the account's `DelveRecord`: completions +1 each, the deepest, and for a cleared tier the
//!   week's DelveDepth best (2014 private, 2024 public, [`Source::DelveDepth`]) and the own 0x272
//!   f4, f3 on a vault tier and f5 in a public delve (`protocol::delves::records`).
//! - The heavy chest's vault entries (0x272 f2) and the key's open (f2 f3).
//! - The own 0x2D4's trackers are not sent: trvd's own entity holds none (its f0 empty,
//!   `protocol::boards`), and a patch of a tracker the client lacks makes one with no class
//!   (notes/missing/build-u20.md, no rig to check). The boards' standings answer the window.

use std::collections::BTreeSet;
use std::time::Instant;

use libretrv_entity::UpdateBuilder;
use libretrv_store::{AccountId, Store};
use libretrv_world::delves::events::{DelveEvent, Part};
use libretrv_world::delves::rating::RatingData;
use libretrv_world::delves::records::{RecordsData, RecordsPart, TierEnd};
use libretrv_world::delves::store::{self as kept, Best, DELVES_KEY, DelveRecord, VaultEntry};
use libretrv_world::dungeon_runs::ChestRole;
use libretrv_world::lootbox::Karma;
use libretrv_world::tower::week_end;
use libretrv_world::{Act, DelveKind, Outgoing, SessionId, WorldEvent};
use tracing::warn;

use super::super::boards::Source;
use super::super::lootbox::KARMA_KEY;
use super::super::{Delivery, WorldHost};
use crate::protocol;
use crate::protocol::delves::records::{Shown, records_delta};

/// The delve boards' kind of `kind` (FACT, their f0: 0 public, 1 private, 2 challenge).
pub(crate) const fn board_kind(kind: DelveKind) -> i64 {
    match kind {
        DelveKind::Public => 0,
        DelveKind::Private => 1,
        DelveKind::Challenge => 2,
    }
}

/// The records facts among `events`, each with its player's session.
pub(in crate::world::host) fn facts(events: &[Outgoing]) -> Vec<(SessionId, RecordsPart)> {
    let facts = events.iter().flat_map(|out| {
        let parts = match &out.event {
            WorldEvent::Delve(DelveEvent::OwnUpdate { parts, .. }) => parts.as_slice(),
            _ => &[],
        };
        parts.iter().filter_map(move |part| match part {
            Part::Records(fact) => Some((out.to, fact.clone())),
            _ => None,
        })
    });
    facts.collect()
}

impl WorldHost {
    /// Keeps and tells each of `facts` (module docs).
    pub(in crate::world::host) fn keep_delve_records(
        &mut self,
        store: &mut Store,
        facts: Vec<(SessionId, RecordsPart)>,
    ) {
        for (session, fact) in facts {
            match fact {
                RecordsPart::Tier(end) => self.delve_tier_end(store, session, &end),
                RecordsPart::Vault { kind, at_ms } => self.delve_vault(store, session, kind, at_ms),
                RecordsPart::Opened => self.delve_vault_opened(store, session),
                RecordsPart::Rated { kind, pair } => self.delve_rated(store, session, kind, pair),
            }
        }
    }

    /// What `account`'s own 0x272 shows of its delves at its entry.
    pub(in crate::world::host) fn delve_records_shown(
        &self,
        store: &mut Store,
        account: AccountId,
    ) -> Shown {
        let now = self.registry.wall_ms(Instant::now());
        match DelveRecord::load(store, account) {
            Ok(record) => Shown::of(&record, now),
            Err(error) => {
                warn!(%error, "a delve record did not read; its 0x272 shows none");
                Shown::default()
            }
        }
    }

    /// `session`'s player's tier `end` (module docs).
    fn delve_tier_end(&mut self, store: &mut Store, session: SessionId, end: &TierEnd) {
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return;
        };
        // The Star Bar's frame first, after the boss death's experience (plan D3b's order).
        self.chest_reward(store, session, ChestRole::DelveTier);
        let (kind, depth) = (end.kind, end.depth);
        self.registry
            .note_act(session, Act::DelveCleared { kind, depth });
        let Some(mut record) = read(store, account) else {
            return;
        };
        let before = Shown::kept(&record);
        let now = end.at_ms;
        record.completions.minor += 1;
        record.completions.major += 1;
        record.reach(kind, depth);
        let data = RecordsData::builtin();
        if end.cleared {
            let ends = week_end(now);
            let board = data.board(kind);
            let value = RatingData::builtin().board_value(depth, end.seconds);
            record.post(board, value, ends);
            if let Some(best) = record.best(board, now) {
                self.score(session, Source::DelveDepth(board_kind(kind)), best);
            }
            let classes = self.class_keys(session, data.r272.class_stride);
            keep_records(&mut record, end, ends, &classes);
        }
        let karma = self
            .members
            .get_mut(&session)
            .and_then(|m| m.karma.as_mut());
        let karma = karma.map(|karma| {
            for key in [&data.karma.minor, &data.karma.major] {
                *karma.entry(key.clone()).or_default() += 1;
            }
            karma.clone()
        });
        if save(store, account, &record, karma.as_ref()) {
            self.tell_records(session, &before, &Shown::of(&record, now), karma.as_ref());
        }
    }

    /// `session`'s player's heavy chest of a delve of `kind` at Unix ms `at_ms`: the week's next
    /// index, an entry of it per kind the data gives (module docs).
    fn delve_vault(&mut self, store: &mut Store, session: SessionId, kind: DelveKind, at_ms: i64) {
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return;
        };
        let Some(mut record) = read(store, account) else {
            return;
        };
        let before = Shown::kept(&record);
        let ends = week_end(at_ms);
        let last = record.vault.entries(at_ms).last();
        let index = last.map_or(0, |entry| entry.index + 1);
        for &f1 in RecordsData::builtin().r272.vault_kinds.of(kind) {
            let entry = VaultEntry {
                index,
                kind: f1,
                at_ms,
                opened: false,
            };
            record.vault.push(entry, at_ms, ends);
        }
        if save(store, account, &record, None) {
            self.tell_records(session, &before, &Shown::of(&record, at_ms), None);
        }
    }

    /// `session`'s player's key opened the vault: the week's latest index opened.
    fn delve_vault_opened(&mut self, store: &mut Store, session: SessionId) {
        let Some(account) = self.members.get(&session).map(|member| member.account) else {
            return;
        };
        let Some(mut record) = read(store, account) else {
            return;
        };
        let now = self.registry.wall_ms(Instant::now());
        let before = Shown::kept(&record);
        let Some(index) = record.vault.entries(now).last().map(|entry| entry.index) else {
            return;
        };
        if record.vault.open(index, now) && save(store, account, &record, None) {
            self.tell_records(session, &before, &Shown::of(&record, now), None);
        }
    }

    /// The f5 keys of `session`'s player's public tier: stride·class + the representations it
    /// meets (`KLeaderboardDelveClassRepresentation`): 0 its own class, 1 each class of the world's
    /// players, 2 its own when every player's is it (INFERRED, a lone class 4 wrote 16 to 18).
    fn class_keys(&self, session: SessionId, stride: i64) -> Vec<u64> {
        let Some(world) = self.registry.world_of(session) else {
            return Vec::new();
        };
        let Some(instance) = self.registry.instance(world) else {
            return Vec::new();
        };
        let class_of = |session| {
            let view = instance.player(session)?;
            self.classes.wire(view.class)
        };
        let Some(own) = class_of(session) else {
            return Vec::new();
        };
        let here = self.members.keys().copied();
        let here = here.filter(|&other| self.registry.world_of(other) == Some(world));
        let present: BTreeSet<i64> = here.filter_map(class_of).collect();
        let mut keys = vec![(own, 0)];
        keys.extend(present.iter().map(|&class| (class, 1)));
        if present.iter().all(|&class| class == own) {
            keys.push((own, 2));
        }
        let key = |(class, representation)| u64::try_from(stride * class + representation).ok();
        keys.into_iter().filter_map(key).collect()
    }

    /// Tells `session`'s player its own 0x272 from `before` to `after`, then its `karma` whole,
    /// in one update in the frame under way.
    fn tell_records(
        &mut self,
        session: SessionId,
        before: &Shown,
        after: &Shown,
        karma: Option<&Karma>,
    ) {
        let Some(own) = self.members.get(&session).map(|member| member.entity.0) else {
            return;
        };
        let mut run = UpdateBuilder::new();
        match records_delta(before, after) {
            Ok(Some(delta)) => {
                run.push_delta(&delta);
            }
            Ok(None) => {}
            Err(error) => warn!(%error, "a delve record's 0x272 could not be told"),
        }
        if let Some(karma) = karma {
            match protocol::karma_body(karma) {
                Ok(body) => {
                    run.push(&body);
                }
                Err(error) => warn!(%error, "a delve tier's karma could not be told"),
            }
        }
        if run.wires().next().is_some() {
            let update = protocol::entity_update(own, &[run.bytes()]);
            self.deliver_frame(session, vec![update], Delivery::Reliable);
        }
    }
}

/// `account`'s delve record; `None`, warned, when it does not read (never written over).
fn read(store: &mut Store, account: AccountId) -> Option<DelveRecord> {
    DelveRecord::load(store, account)
        .inspect_err(
            |error| warn!(%error, "a delve record did not read; the run's records are not kept"),
        )
        .ok()
}

/// Writes `record`, and `karma` when given, in one commit; whether it was.
fn save(
    store: &mut Store,
    account: AccountId,
    record: &DelveRecord,
    karma: Option<&Karma>,
) -> bool {
    let written = record.value().and_then(|value| {
        let karma = karma.map(serde_json::to_value).transpose();
        let karma =
            karma.map_err(|error| libretrv_store::StoreError::Corrupt(error.to_string()))?;
        let mut extras = vec![(DELVES_KEY, &value)];
        extras.extend(karma.as_ref().map(|karma| (KARMA_KEY, karma)));
        store.profile().set_extras(account, &extras)
    });
    written
        .inspect_err(|error| warn!(%error, "a delve record was not stored"))
        .is_ok()
}

/// The week's 0x272 records of a cleared tier `end`, its week ending at `ends` (module docs):
/// f4 the kind's deepest, f3 on a vault tier the three tiers' fastest (key + 0) and deepest
/// (key + 1), f5 a public tier's deepest under each of `classes`.
fn keep_records(record: &mut DelveRecord, end: &TierEnd, ends: i64, classes: &[u64]) {
    let keys = &RecordsData::builtin().r272;
    let records = &mut record.records;
    records.begin(end.at_ms, ends);
    let best = Best {
        seconds: end.seconds,
        depth: end.depth,
        at_ms: end.at_ms,
    };
    if let Some(key) = keys.depth.of(end.kind) {
        kept::keep(&mut records.depth, key, best, Best::deeper);
    }
    if let (Some(key), Some(seconds)) = (keys.three.of(end.kind), end.three) {
        let three = Best { seconds, ..best };
        kept::keep(&mut records.three, key, three, Best::quicker);
        kept::keep(&mut records.three, key + 1, three, Best::deeper);
    }
    if end.kind == DelveKind::Public {
        for &key in classes {
            kept::keep(&mut records.class, key, best, Best::deeper);
        }
    }
}
