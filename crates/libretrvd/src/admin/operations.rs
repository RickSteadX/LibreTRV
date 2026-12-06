//! The admin methods of operations (ours): `server.reload` (`crate::reload`), an account's
//! snapshots, restore, export and erasure (`libretrv_store::operations`), its economy flow
//! (`libretrv_store::Ledger`), the finished trades and the gift to every account.

use libretrv_admin::operations::{
    DeleteParams, DeleteResult, EconomyFlow, FLOW_LIMIT_DEFAULT, FlowParams, GIFT_DAYS_DEFAULT,
    GrantAllParams, GrantedAll, ItemFlowRow, RestoreParams, RestoreResult, SnapshotInfo,
    TradeHistoryParams, TradeHistoryRow, TradedStack, WalletFlowRow,
};
use libretrv_admin::{AccountRef, AdminError, Timestamp, to_result};
use libretrv_store::{AccountId, Actor};
use serde_json::Value;
use tracing::info;

use super::{Backend, JobError, audit, existing, label, timestamp};
use crate::world::host::{AdHoc, GiftRefusal};

impl Backend {
    /// Refused while `id` has a session (a login, a player in a world or a puppet), whose state
    /// in memory would be written back over the change.
    fn offline(&self, id: AccountId, what: &str) -> Result<(), AdminError> {
        let online = self
            .shared
            .registry
            .summaries()
            .iter()
            .any(|session| session.account.id == id);
        if online {
            return Err(Self::online(id, what));
        }
        Ok(())
    }

    fn online(id: AccountId, what: &str) -> AdminError {
        AdminError::invalid_state(format!(
            "account #{id} is online; {what} once it has logged out (or `trvctl account deny` \
             it first)"
        ))
    }

    /// `server.reload` ([`crate::reload::reload`]), audited.
    pub(super) async fn server_reload(&self, actor: Actor) -> Result<Value, AdminError> {
        let report = crate::reload::reload(&self.shared)
            .await
            .map_err(AdminError::invalid_state)?;
        let note = format!(
            "applied {:?}; data files {:?}; build {}",
            report.applied,
            report.data_files,
            if report.build_changed {
                "let in"
            } else {
                "as it was"
            }
        );
        self.store(move |store| Ok(audit(store, actor, "server.reload", "server", &note)?))
            .await?;
        to_result(&report)
    }

    /// `account.snapshots`.
    pub(super) async fn snapshots(&self, account: AccountRef) -> Result<Value, AdminError> {
        let id = self.account_id(account).await?;
        let snapshots = self
            .store(move |store| {
                existing(store, id)?;
                Ok(store.profile().snapshots(id)?)
            })
            .await?;
        let listed: Vec<SnapshotInfo> = snapshots
            .into_iter()
            .map(|snapshot| SnapshotInfo {
                id: snapshot.id,
                taken_at: timestamp(snapshot.taken_at),
                reason: snapshot.reason,
                bytes: snapshot.snapshot_json.len() as u64,
            })
            .collect();
        to_result(&listed)
    }

    /// `account.restore`: offline only, like `account.reset_profile`; the host's check and the
    /// restore run in one job where the account's joins run.
    pub(super) async fn restore(
        &self,
        actor: Actor,
        params: RestoreParams,
    ) -> Result<Value, AdminError> {
        let id = self.account_id(params.account).await?;
        let what = "restore its profile";
        self.offline(id, what)?;
        let snapshot = params.snapshot;
        let restored = self
            .for_account(id, move |store, host| {
                if host.session_of_account(id).is_some() {
                    return Ok(None);
                }
                let account = existing(store, id)?;
                let belongs = store.profile().snapshots(id)?;
                if !belongs.iter().any(|row| row.id == snapshot) {
                    return Err(JobError::Refused(format!(
                        "account #{id} has no snapshot {snapshot} (`trvctl account snapshots`)"
                    )));
                }
                host.discard_unsaved(id);
                let report = store.profile().restore(actor, id, snapshot)?;
                Ok(Some((account, report)))
            })
            .await?;
        let (account, report) = restored.ok_or_else(|| Self::online(id, what))?;
        info!(account = %id, snapshot, "profile restored by an admin");
        to_result(&RestoreResult {
            account: label(&account),
            snapshot: report.snapshot,
            replaced: report.replaced,
        })
    }

    /// `account.export`: every row the store holds of the account but its login secrets,
    /// audited.
    pub(super) async fn export(
        &self,
        actor: Actor,
        account: AccountRef,
    ) -> Result<Value, AdminError> {
        let id = self.account_id(account).await?;
        self.store(move |store| {
            existing(store, id)?;
            let export = store.export_account(id)?;
            audit(store, actor, "account.export", &id.to_string(), "exported")?;
            Ok(export)
        })
        .await
    }

    /// `account.delete`: offline only; the account's rows go, its ledgers and club records stay
    /// under its id, nameless.
    pub(super) async fn delete(
        &self,
        actor: Actor,
        params: DeleteParams,
    ) -> Result<Value, AdminError> {
        let id = self.account_id(params.account).await?;
        let what = "delete it";
        self.offline(id, what)?;
        let erased = self
            .for_account(id, move |store, host| {
                if host.session_of_account(id).is_some() {
                    return Ok(None);
                }
                existing(store, id)?;
                host.discard_unsaved(id);
                Ok(Some(store.erase_account(actor, id)?))
            })
            .await?
            .ok_or_else(|| Self::online(id, what))?;
        info!(account = %id, deleted = erased.deleted, "account erased by an admin");
        to_result(&DeleteResult {
            account: super::admin_account(id),
            deleted: erased.deleted,
            emptied: erased.emptied,
            kept: erased.kept,
        })
    }

    /// `economy.flow`: the item and currency ledgers' newest rows of the account. A world writes
    /// its players' items at its saves, so a move shows once saved.
    pub(super) async fn economy_flow(&self, params: FlowParams) -> Result<Value, AdminError> {
        let id = self.account_id(params.account).await?;
        let limit = params.limit.unwrap_or(FLOW_LIMIT_DEFAULT) as usize;
        let item = params.item.map(|item| item.as_str().to_owned());
        let (account, flows) = self
            .store(move |store| {
                let account = existing(store, id)?;
                Ok((account, store.ledger().flows(id, item.as_deref(), limit)?))
            })
            .await?;
        let ms = |at| timestamp(at);
        to_result(&EconomyFlow {
            account: label(&account),
            items: (flows.items.into_iter())
                .map(|flow| ItemFlowRow {
                    at: ms(flow.at),
                    prefab: flow.prefab,
                    delta: flow.delta,
                    source: flow.source,
                })
                .collect(),
            wallet: (flows.wallet.into_iter())
                .map(|flow| WalletFlowRow {
                    at: ms(flow.at),
                    currency: flow.currency,
                    delta: flow.delta,
                    reason: flow.reason,
                    product: flow.product,
                })
                .collect(),
        })
    }

    /// `trade.history`: the newest finished trades, of one account or all.
    pub(super) async fn trade_history(
        &self,
        params: TradeHistoryParams,
    ) -> Result<Value, AdminError> {
        let id = match params.account {
            Some(account) => Some(self.account_id(account).await?),
            None => None,
        };
        let limit = params.limit.unwrap_or(FLOW_LIMIT_DEFAULT) as usize;
        let rows = self
            .store(move |store| {
                if let Some(id) = id {
                    existing(store, id)?;
                }
                let trades = store.trades().recent(id, limit)?;
                let mut rows = Vec::with_capacity(trades.len());
                for trade in trades {
                    let mut between = Vec::with_capacity(2);
                    for side in trade.between {
                        between.push(match store.accounts().get(side)? {
                            Some(account) => label(&account),
                            None => libretrv_admin::results::AccountLabel {
                                id: super::admin_account(side),
                                label: None,
                            },
                        });
                    }
                    let stacks = |gave: Vec<libretrv_store::MovedStack>| {
                        gave.into_iter()
                            .map(|stack| TradedStack {
                                prefab: stack.prefab,
                                count: stack.count,
                            })
                            .collect()
                    };
                    let [a, b] = trade.gave;
                    let [first, second]: [_; 2] = between
                        .try_into()
                        .map_err(|_| JobError::Refused("a trade of other than two".into()))?;
                    rows.push(TradeHistoryRow {
                        id: trade.id,
                        at: timestamp(trade.at),
                        between: [first, second],
                        gave: [stacks(a), stacks(b)],
                    });
                }
                Ok(rows)
            })
            .await?;
        to_result(&rows)
    }

    /// `claims.grant_all`: one ad-hoc claim of the stacks for every allowed account, expiring
    /// after the days, stored in one transaction and audited once; the players in a world see it
    /// at once, the others at their next login until it expires.
    pub(super) async fn grant_all(
        &self,
        actor: Actor,
        params: GrantAllParams,
    ) -> Result<Value, AdminError> {
        let text = params.text.as_deref().unwrap_or("GiftFromOperationsTeam");
        if !crate::protocol::GIFT_TEXTS.contains(&text) {
            let texts = crate::protocol::GIFT_TEXTS.join(", ");
            return Err(AdminError::invalid_params(format!(
                "text must be one of {texts}"
            )));
        }
        let days = params.days.unwrap_or(GIFT_DAYS_DEFAULT);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| {
                i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
            });
        let expires = now + i64::from(days) * 86_400_000;
        let adhoc = AdHoc {
            items: (params.items.iter())
                .map(|stack| (stack.item.as_str().to_owned(), stack.count))
                .collect(),
            text: format!("$AdHocClaim_{text}"),
        };
        let note = format!("{} stack(s), {text}, {days} day(s)", adhoc.items.len());
        let gifts = self
            .world(move |store, host| {
                let row = host
                    .gift_row(&adhoc, expires)
                    .map_err(|refusal| match refusal {
                        GiftRefusal::Store(error) => JobError::Store(error),
                        GiftRefusal::NoItem => JobError::Items(
                            libretrv_world::inventory::InventoryRefusal::UnknownItem,
                        ),
                        refusal => JobError::Refused(refusal.to_string()),
                    })?;
                let accounts = store.accounts().list()?;
                let mut gifts: Vec<(AccountId, libretrv_store::ClaimRow)> = (accounts.iter())
                    .filter(|account| account.allowed)
                    .map(|account| {
                        let id = crate::protocol::claim_id(row.given_at);
                        (account.id, libretrv_store::ClaimRow { id, ..row.clone() })
                    })
                    .collect();
                let seqs = store.claims().add_to_many(actor, &gifts, &note)?;
                for ((_, gift), seq) in gifts.iter_mut().zip(seqs) {
                    gift.seq = seq;
                }
                Ok(gifts)
            })
            .await?;
        let accounts = gifts.len() as u64;
        let gifts = std::sync::Arc::new(gifts);
        let mut online = 0;
        for host in self.all_hosts() {
            let gifts = std::sync::Arc::clone(&gifts);
            online += Self::run_on(host, move |_, host| {
                let told = gifts
                    .iter()
                    .filter(|(account, row)| host.tell_new_claim(*account, row));
                Ok(told.count() as u64)
            })
            .await
            .unwrap_or_default();
        }
        info!(
            accounts,
            online, "a gift to every account granted by an admin"
        );
        to_result(&GrantedAll {
            accounts,
            online,
            expires: Timestamp::from_unix_seconds(expires / 1000).unwrap_or_else(Timestamp::now),
        })
    }
}
