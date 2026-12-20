//! The Name Change Card and the Club Rename Tag in a player's bag (`crate::renames`): each taken
//! in the same commit as the rename it pays for, and the client's answers on the item's component.

use libretrv_store::{AccountId, Actor, ClubChange, ItemRow, NameRefusal, Store, StoreError};
use libretrv_world::{ContainerKind, EntityId, GrantError, SessionId, WorldError};
use tracing::{debug, warn};

use super::{Delivery, WorldHost};
use crate::protocol;
use crate::world::net_event::{
    self, CLUB_RENAMER_COMPONENT, NAME_CHANGER_COMPONENT, ON_CONSUMED_ITEM,
    ON_NAME_CHANGE_RESPONSE, Param,
};

/// How a rename paid with an item went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ItemRename {
    /// Stored, the item taken.
    Done,
    /// The player holds no such item there.
    NoItem,
    /// A name rule refuses the name (a player's rename); nothing changed.
    Refused(NameRefusal),
    /// A live club holds the name (a club's rename); nothing changed.
    NameTaken,
    /// The store failed; nothing changed.
    Failed,
}

impl WorldHost {
    /// `item` of `account`'s player, when it holds it where it can use it and it carries the
    /// component `component`: its session and place.
    fn rename_item(
        &self,
        account: AccountId,
        item: i64,
        component: u64,
    ) -> Option<(SessionId, ContainerKind, usize)> {
        let session = self.session_of_account(account)?;
        let id = EntityId(u64::try_from(item).ok()?);
        let (kind, at, slot) = self.registry.inventory(session)?.usable(id)?;
        let def = self.registry.content().items.get(&slot.item.prefab)?;
        def.components
            .contains(&component)
            .then_some((session, kind, at))
    }

    /// `rpc (params)` on the component `component` of `item`, in `kind`, to `session`'s player.
    fn item_answer(
        &mut self,
        session: SessionId,
        (kind, item): (ContainerKind, i64),
        (rpc, component): (&str, u64),
        params: &[Param],
    ) {
        let Some(own) = self.members.get(&session).map(|member| member.entity.0) else {
            return;
        };
        let index = i64::try_from(component / 2).unwrap_or_default();
        let answer = protocol::item_rpc_reply(own, kind.index(), item, rpc, index, params);
        self.deliver_frame(session, vec![answer], Delivery::Reliable);
    }

    /// `OnNameChangeReponse (params)` on `item`'s `component` to `account`'s player, an answer to
    /// its `ResetName` that left the item in its bag ([`net_event::ON_NAME_CHANGE_RESPONSE`]).
    pub(crate) fn rename_answer(
        &mut self,
        account: AccountId,
        item: i64,
        component: u64,
        params: &[Param],
    ) {
        let Some((session, kind, _)) = self.rename_item(account, item, component) else {
            return debug!("a rename's answer for an item the player holds no more");
        };
        let rpc = (ON_NAME_CHANGE_RESPONSE, component);
        self.item_answer(session, (kind, item), rpc, params);
    }

    /// Renames `account` to `name` with its player's Name Change Card `item`: the name and the
    /// card's take in one commit. Then `OnConsumedItem ()` goes on the card, after which the
    /// client leaves to log in again under the new name ([`net_event::ON_CONSUMED_ITEM`]).
    pub(crate) fn rename_with_card(
        &mut self,
        store: &mut Store,
        account: AccountId,
        item: i64,
        name: &str,
    ) -> ItemRename {
        let Some((session, kind, at)) = self.rename_item(account, item, NAME_CHANGER_COMPONENT)
        else {
            return ItemRename::NoItem;
        };
        let starter = self.entry.starter_items();
        let mut refused = None;
        let commit = |store: &mut Store, filled: &[ItemRow], emptied: &[(u32, u32)]| {
            let renamed = store.accounts().rename_with_items(
                Actor::server(),
                account,
                name,
                (filled, emptied),
            );
            match renamed {
                Ok(Ok(())) => Ok(()),
                Ok(Err(refusal)) => {
                    refused = Some(refusal);
                    Err(GrantError::World(WorldError::InvalidName))
                }
                Err(error) => Err(GrantError::World(error.into())),
            }
        };
        let taken =
            (self.registry).take_items_with(store, account, (kind, at, 1), &starter, commit);
        match taken {
            Ok((change, ())) => {
                let rpc = (ON_CONSUMED_ITEM, NAME_CHANGER_COMPONENT);
                self.item_answer(session, (kind, item), rpc, &[]);
                self.route(change.events, None);
                ItemRename::Done
            }
            Err(_) if refused.is_some() => refused.map_or(ItemRename::Failed, ItemRename::Refused),
            Err(GrantError::Refused(_)) => ItemRename::NoItem,
            Err(error) => {
                warn!(%error, "a rename and its Name Change Card could not be stored");
                ItemRename::Failed
            }
        }
    }

    /// Stores `changes`, a club's rename planned for `by` (`crate::clubs::rename_with_tag`), with
    /// the take of `account`'s player's Club Rename Tag `item` in one commit, then answers the
    /// tag's success, `OnNameChangeReponse (0x1D)`.
    pub(crate) fn rename_club_with_tag(
        &mut self,
        store: &mut Store,
        account: AccountId,
        item: i64,
        by: Option<AccountId>,
        changes: &[ClubChange],
    ) -> ItemRename {
        let Some((session, kind, at)) = self.rename_item(account, item, CLUB_RENAMER_COMPONENT)
        else {
            return ItemRename::NoItem;
        };
        let starter = self.entry.starter_items();
        let commit = |store: &mut Store, filled: &[ItemRow], emptied: &[(u32, u32)]| {
            let written =
                (store.clubs()).write_with_items(Actor::server(), by, changes, (filled, emptied));
            written.map_err(|error| GrantError::World(error.into()))
        };
        let taken =
            (self.registry).take_items_with(store, account, (kind, at, 1), &starter, commit);
        match taken {
            Ok((change, ())) => {
                let rpc = (ON_NAME_CHANGE_RESPONSE, CLUB_RENAMER_COMPONENT);
                let done = [Param::Int(net_event::CLUB_RENAMED.into())];
                self.item_answer(session, (kind, item), rpc, &done);
                self.route(change.events, None);
                ItemRename::Done
            }
            Err(GrantError::World(WorldError::Store(StoreError::ClubNameTaken))) => {
                ItemRename::NameTaken
            }
            Err(GrantError::Refused(_)) => ItemRename::NoItem,
            Err(error) => {
                warn!(%error, "a club's rename and its Club Rename Tag could not be stored");
                ItemRename::Failed
            }
        }
    }
}
