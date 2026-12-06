//! Renames: a player's with a Name Change Card, a club's with a Club Rename Tag, an admin's, and
//! the reclaim of names left unused.
//!
//! - **Name Change Card** (`item/namechanger_notrade`, component 0xFA). Its window sends
//!   `ResetName (string name)` (FACT `FUN_1406fc7e0`). trvd judges the name by the rules of a name
//!   chosen at login (`libretrv_store::NameRefusal`, the built-in word list), then stores it with
//!   the card's take in one commit. A refusal is `OnNameChangeReponse (string)`, the refusal's
//!   language key, which the client shows over the window it keeps open, the card kept (FACT
//!   `FUN_1406fc650`, `FUN_140261260`). Success is `OnConsumedItem ()`: the client closes the
//!   window and logs off with reason 205 to reconnect (FACT `FUN_140261160`,
//!   `$NameChangeInstructions`), and its next login carries the new name to everyone. The club
//!   books take the name at once; the friends lists and boards read it from the store.
//! - **Club Rename Tag** (`item/clubrenamer`, 0x2EC): `crate::clubs::rename_with_tag`.
//! - **Admin** (`account.rename`, `account.reclaim_names`): the same rules but the word list's
//!   (an admin may pick any name the form allows), or the name freed for the player to choose at
//!   its next login. A player online is logged off to come back under its new name (ours).
//! - **Reclaim** (`account.reclaim_names`): the names of accounts not seen for `days` (365 by
//!   default, WIKI "Name Reclaim" 2018-01) freed, run by an admin when they choose (ours: never on
//!   its own); a dry run unless asked to apply.

use std::sync::Arc;

use libretrv_store::{AccountId, NameRefusal};
use tracing::{debug, info, warn};

use crate::server::Shared;
use crate::sessions::Session;
use crate::world::host::ItemRename;
use crate::world::net_event::{self, Param};

/// A rename an item asked for (`ResetName`).
#[derive(Debug)]
pub(crate) enum RenameUse {
    /// The Name Change Card's: the player's new name.
    Player(String),
    /// The Club Rename Tag's: the club and its new name.
    Club(i64, String),
}

/// The reason trvd ends a renamed player's session.
const RENAMED: &str = "renamed";

/// `session`'s player used `item` to rename (module docs).
pub(crate) async fn item_used(
    shared: &Arc<Shared>,
    session: &Arc<Session>,
    item: i64,
    rename: RenameUse,
) {
    match rename {
        RenameUse::Player(name) => with_card(shared, session, item, name).await,
        RenameUse::Club(club, name) => {
            crate::clubs::rename_with_tag(shared, session, item, club, &name).await;
        }
    }
}

/// The Name Change Card's rename (module docs).
async fn with_card(shared: &Arc<Shared>, session: &Arc<Session>, item: i64, name: String) {
    let account = session.account.id;
    let host = shared.host_of(account);
    let done = match crate::auth::inappropriate(&name) {
        Some(refusal) => ItemRename::Refused(refusal),
        None => {
            let wanted = name.clone();
            let renamed = host.call_world(move |store, world| {
                world.rename_with_card(store, account, item, &wanted)
            });
            renamed.await.unwrap_or(ItemRename::Failed)
        }
    };
    let refusal = match done {
        ItemRename::Done => {
            // The name is personal: it is never logged.
            info!(account = %account, "a player renamed itself with a Name Change Card");
            crate::clubs::member_renamed(shared, account, Some(&name));
            return;
        }
        ItemRename::NoItem => {
            return debug!("a Name Change Card's rename with no card in the bag; ignored");
        }
        ItemRename::Refused(refusal) => {
            shared.telemetry.refused(&refusal);
            refusal
        }
        ItemRename::NameTaken | ItemRename::Failed => NameRefusal::Named,
    };
    let text = [Param::text(crate::auth::name_refusal_text(refusal))];
    let component = net_event::NAME_CHANGER_COMPONENT;
    let posted =
        host.post_world(move |_, world| world.rename_answer(account, item, component, &text));
    if !posted {
        debug!("a Name Change Card's answer found no world thread");
    }
}

/// Notes `account`'s login now (`libretrv_store::Account::last_login`), which the reclaim reads.
pub(crate) async fn logged_in(shared: &Shared, account: AccountId) {
    let seen = shared
        .store
        .call(move |store| store.accounts().seen(account));
    match seen.await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => warn!(%error, "the login could not be noted"),
        Err(gone) => debug!(%gone, "the login could not be noted"),
    }
}

/// After an admin's rename of `account` (`crate::admin`): its club places under `name` (`None`
/// while it chooses one at its next login), and any session of its ended for its player to come
/// back under it. The sessions ended.
pub(crate) fn renamed_by_admin(shared: &Shared, account: AccountId, name: Option<&str>) -> usize {
    crate::clubs::member_renamed(shared, account, name);
    shared.registry.end_account(account, RENAMED)
}

#[cfg(test)]
mod tests {
    use libretrv_content::Install;
    use libretrv_content::tables::ItemCatalog;

    use crate::world::net_event::{CLUB_RENAMER_COMPONENT, NAME_CHANGER_COMPONENT};

    /// The store's Name Change Card and Club Rename Tag (data/store.yaml) carry the components
    /// trvd renames with, in the install `TRV_INSTALL` names.
    #[test]
    fn the_stores_card_and_tag_carry_the_rename_components() {
        let Some(root) = std::env::var_os("TRV_INSTALL") else {
            return eprintln!("TRV_INSTALL is not set: skipped");
        };
        let root = std::path::PathBuf::from(root);
        if !root.join("manifest.txt").is_file() {
            return eprintln!("no TRV install at {}: skipped", root.display());
        }
        let install = Install::open(root).expect("the install opens");
        let catalog = ItemCatalog::load(&install).expect("the item catalog");
        for (prefab, component) in [
            ("item/namechanger_notrade", NAME_CHANGER_COMPONENT),
            ("item/clubrenamer", CLUB_RENAMER_COMPONENT),
        ] {
            let item = catalog.get(prefab).unwrap_or_else(|| panic!("{prefab}"));
            assert!(item.components.contains(&component), "{prefab}");
        }
    }
}
