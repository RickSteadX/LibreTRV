//! Moderation in chat: the `!` commands of the moderators (`admin.moderators`) and the admins
//! (`admin.chat_accounts`). Each is an admin method run as trvd's own through the admin backend
//! ([`crate::admin::Backend::dispatch`]), so it does what `trvctl mod` does, its rows audited as
//! the server, and one more row, `chat.command`, names the account that typed it. A moderator has
//! the moderator socket's methods alone ([`Role::Moderator`]); `!say` is an admin's.
//!
//! | Command | Method |
//! |---|---|
//! | `!kick <name> [hub]` | `session.kick`, off or to the hub |
//! | `!mute <name> <minutes, 0 for good> <reason>` | `account.mute`, every channel |
//! | `!unmute <name>` | `account.unmute` |
//! | `!ban <name> <minutes, 0 for good> <reason>` | `account.ban` |
//! | `!unban <name>` | `account.unban` |
//! | `!tradeblock <name> <minutes, 0 for good> <reason>` | `account.trade_block` |
//! | `!tradeunblock <name>` | `account.trade_unblock` |
//! | `!note <name> <text>` | `account.note` |
//! | `!record <name>` | `account.record`, in one line |
//! | `!reports` | `reports.list`, the open ones |
//! | `!say <text>` | `server.say`, to everyone |
//!
//! A name is an account's display name, its case ignored as the store's lookup does. A
//! moderator's `!help`, or a `!` line that is none of these, gets the list; an admin's other
//! lines go on to `crate::chat`, whose `!help` names these too.

use std::sync::Arc;

use libretrv_admin::results::{
    AccountRecord, Announced, Kicked, Lifted, NoteInfo, ReportInfo, Sanctioned,
};
use libretrv_admin::{
    AccountParams, AccountRef, BanParams, ChatText, DisplayName, KickParams, KickTo, MuteParams,
    NoteParams, ReportsListParams, Request, Role, ServerSayParams,
};
use libretrv_store::{AccountId, Actor};
use serde::de::DeserializeOwned;
use serde_json::Value;
use tracing::warn;

use crate::server::Shared;

/// The commands' usage, for `!help` and a bad line.
pub(crate) const USAGE: &str = "!kick <name> [hub], !mute <name> <minutes, 0 for good> <reason>, \
     !unmute <name>, !ban <name> <minutes, 0 for good> <reason>, !unban <name>, \
     !tradeblock <name> <minutes, 0 for good> <reason>, !tradeunblock <name>, \
     !note <name> <text>, !record <name>, !reports";

/// `!say`'s usage: an admin's alone.
pub(crate) const SAY_USAGE: &str = "!say <text>";

/// Most open reports `!reports` names; ours.
const REPORTS_SHOWN: usize = 5;

/// The admin request a moderation line `name args` stands for: `None` when `name` is no
/// moderation command, else the request or the command's usage.
pub(crate) fn parse(name: &str, args: &str) -> Option<Result<Request, &'static str>> {
    let name = name.to_ascii_lowercase();
    let words: Vec<&str> = args.split_whitespace().collect();
    let account = |word: &str| {
        DisplayName::new(word)
            .map(AccountRef::Name)
            .map_err(|_| USAGE)
    };
    // `<name> <minutes, 0 for good> <reason>`.
    let timed = || -> Result<(AccountRef, Option<u32>, String), &'static str> {
        let [who, minutes, reason @ ..] = words.as_slice() else {
            return Err(USAGE);
        };
        let minutes: u32 = minutes.parse().map_err(|_| USAGE)?;
        if reason.is_empty() {
            return Err(USAGE);
        }
        Ok((
            account(who)?,
            (minutes > 0).then_some(minutes),
            reason.join(" "),
        ))
    };
    let named = || match words.as_slice() {
        [who] => account(who).map(|account| AccountParams { account }),
        _ => Err(USAGE),
    };
    let request = match name.as_str() {
        "kick" => match words.as_slice() {
            [who] => account(who).map(|account| (account, KickTo::Off)),
            [who, hub] if hub.eq_ignore_ascii_case("hub") => {
                account(who).map(|account| (account, KickTo::Hub))
            }
            _ => Err(USAGE),
        }
        .map(|(account, to)| {
            Request::SessionKick(KickParams {
                account,
                to,
                line: None,
            })
        }),
        "mute" => timed().map(|(account, minutes, reason)| {
            Request::AccountMute(MuteParams {
                account,
                reason,
                minutes,
                channel: None,
            })
        }),
        "ban" | "tradeblock" => timed().map(|(account, minutes, reason)| {
            let params = BanParams {
                account,
                reason,
                minutes,
            };
            if name == "ban" {
                Request::AccountBan(params)
            } else {
                Request::AccountTradeBlock(params)
            }
        }),
        "unmute" => named().map(Request::AccountUnmute),
        "unban" => named().map(Request::AccountUnban),
        "tradeunblock" => named().map(Request::AccountTradeUnblock),
        "record" => named().map(Request::AccountRecord),
        "note" => match words.as_slice() {
            [who, text @ ..] if !text.is_empty() => account(who).map(|account| {
                Request::AccountNote(NoteParams {
                    account,
                    text: text.join(" "),
                })
            }),
            _ => Err(USAGE),
        },
        "reports" if words.is_empty() => Ok(Request::ReportsList(ReportsListParams::default())),
        "reports" => Err(USAGE),
        "say" => ChatText::new(args)
            .map(|text| Request::ServerSay(ServerSayParams { text, world: None }))
            .map_err(|_| SAY_USAGE),
        _ => return None,
    };
    Some(request.and_then(|request| match request.validate() {
        Ok(()) => Ok(request),
        Err(_) if name == "say" => Err(SAY_USAGE),
        Err(_) => Err(USAGE),
    }))
}

/// Whether `role` may give the command `request` stands for.
pub(crate) fn allowed(role: Role, request: &Request) -> bool {
    role.allows(request.method())
}

/// The role of `account` in chat: an admin's (`admin.chat_accounts`), a moderator's
/// (`admin.moderators`) or none.
fn role_of(shared: &Shared, account: AccountId) -> Option<Role> {
    if shared.chat_accounts.contains(account) {
        Some(Role::Admin)
    } else if shared.chat_moderators.contains(&account) {
        Some(Role::Moderator)
    } else {
        None
    }
}

/// The answer to `text`, a chat line of `account`'s player, when it is a moderation command
/// of an account that may give one; `None` for any other line.
pub(crate) async fn answer_line(
    shared: &Arc<Shared>,
    account: AccountId,
    text: &str,
) -> Option<String> {
    let role = role_of(shared, account)?;
    let line = text.trim().strip_prefix('!')?;
    let (name, args) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let parsed = parse(name, args.trim());
    let request = match (parsed, role) {
        (Some(Ok(request)), _) => request,
        (Some(Err(usage)), _) => return Some(format!("Usage: {usage}")),
        (None, Role::Admin) => return None,
        (None, Role::Moderator) => return Some(format!("Moderator commands: {USAGE}.")),
    };
    if !allowed(role, &request) {
        return Some(format!("{} is for admins.", request.method()));
    }
    tracing::info!(%account, method = request.method(), "moderation chat command");
    Some(run(shared, account, request).await)
}

/// A GM's `/lobby <command> <rest>`, which the client sends on the AS as `EXE_0F4E5584 {0: the
/// first word, 1: the rest}` (FACT `FUN_14048a210`, the type `FUN_1409b02b0`): for a moderator or
/// a chat admin, the `!` line `!<command> <rest>`, a moderation command or (an admin's) any chat
/// command; refused for anyone else (ours: the official AS's lobby commands are unknown).
pub(crate) async fn lobby_line(
    shared: &Arc<Shared>,
    session: &crate::sessions::Session,
    command: &str,
    rest: &str,
) -> String {
    let account = session.account.id;
    let line = format!("!{} {}", command.trim(), rest.trim());
    if let Some(reply) = answer_line(shared, account, &line).await {
        return reply;
    }
    if shared.chat_accounts.contains(account) {
        return crate::chat::run_line(shared, account, &line).await;
    }
    "Only an admin may do that.".to_owned()
}

/// Runs `request`, typed by `account`'s player, and returns the line that answers it: the
/// method's outcome, or why it was refused.
pub(crate) async fn run(shared: &Arc<Shared>, account: AccountId, request: Request) -> String {
    let method = request.method();
    let mutating = request.is_mutating();
    let backend = crate::admin::Backend::for_chat(Arc::clone(shared), account);
    let outcome = backend.dispatch(Actor::server(), request).await;
    let value = match outcome {
        Ok(value) => value,
        Err(error) => return format!("Refused: {}", error.message),
    };
    if mutating {
        let target = format!("account:{}", account.0);
        let audited = shared
            .store
            .call(move |store| {
                crate::admin::audit(store, Actor::server(), "chat.command", &target, method)
            })
            .await;
        if !matches!(audited, Ok(Ok(()))) {
            warn!(method, "a chat command's audit row was not written");
        }
    }
    answer(method, value)
}

/// The line that tells the command's outcome, from the method's result.
fn answer(method: &str, value: Value) -> String {
    fn read<T: DeserializeOwned>(value: Value) -> Option<T> {
        serde_json::from_value(value).ok()
    }
    let line = match method {
        "session.kick" => read::<Kicked>(value).map(|kicked| match kicked.to {
            KickTo::Off => format!("Kicked {}.", kicked.account),
            KickTo::Hub => format!("Sent {} to the hub.", kicked.account),
        }),
        "account.mute" | "account.ban" | "account.trade_block" => {
            read::<Sanctioned>(value).map(|made| {
                let sanction = made.sanction;
                let until = sanction
                    .ends_at
                    .map_or_else(|| "for good".to_owned(), |end| format!("until {end}"));
                format!(
                    "{} {} {until} (sanction {}).",
                    done_word(method),
                    sanction.account,
                    sanction.id
                )
            })
        }
        "account.unmute" | "account.unban" | "account.trade_unblock" => read::<Lifted>(value)
            .map(|lifted| format!("{}: {} lifted ({method}).", lifted.account, lifted.lifted)),
        "account.note" => read::<NoteInfo>(value).map(|note| format!("Noted (note {}).", note.id)),
        "account.record" => read::<AccountRecord>(value).map(|record| record_line(&record)),
        "reports.list" => read::<Vec<ReportInfo>>(value).map(|reports| reports_line(&reports)),
        "server.say" => {
            read::<Announced>(value).map(|told| format!("Told {} players.", told.players))
        }
        _ => None,
    };
    line.unwrap_or_else(|| "Done.".to_owned())
}

fn done_word(method: &str) -> &'static str {
    match method {
        "account.mute" => "Muted",
        "account.ban" => "Banned",
        _ => "Blocked from trading:",
    }
}

/// `!record`'s line: the account's standing in a few words.
fn record_line(record: &AccountRecord) -> String {
    let held: Vec<String> = record
        .sanctions
        .iter()
        .filter(|sanction| sanction.in_force)
        .map(|sanction| format!("{:?}", sanction.kind).to_ascii_lowercase())
        .collect();
    let held = if held.is_empty() {
        "none".to_owned()
    } else {
        held.join(", ")
    };
    let alts: Vec<String> = record
        .alts
        .iter()
        .map(|alt| alt.account.to_string())
        .collect();
    let alts = if alts.is_empty() {
        "none".to_owned()
    } else {
        alts.join(", ")
    };
    let seen = record
        .last_login
        .as_ref()
        .map_or_else(|| "never".to_owned(), ToString::to_string);
    format!(
        "{}: last login {seen}; in force {held}; reports {} open of {}; {} notes; alts {alts}.",
        record.account,
        record.reports_open,
        record.reports_all,
        record.notes.len()
    )
}

/// `!reports`' line: how many are open, and the newest few.
fn reports_line(reports: &[ReportInfo]) -> String {
    if reports.is_empty() {
        return "No open spam reports.".to_owned();
    }
    let shown: Vec<String> = reports
        .iter()
        .take(REPORTS_SHOWN)
        .map(|report| format!("#{} {} by {}", report.id, report.reported, report.reporter))
        .collect();
    format!("{} open: {}.", reports.len(), shown.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each line stands for its method; a bad one gets the usage, and a moderator may not
    /// announce.
    #[test]
    fn moderation_lines_stand_for_admin_methods() {
        let method = |line: &str| {
            let (name, args) = line.split_once(' ').unwrap_or((line, ""));
            parse(name, args).map(|parsed| parsed.map(|request| request.method()))
        };
        assert_eq!(method("kick Bob hub"), Some(Ok("session.kick")));
        assert_eq!(
            method("MUTE Bob 30 spam in global"),
            Some(Ok("account.mute"))
        );
        assert_eq!(
            method("ban Bob 0 alt of a banned player"),
            Some(Ok("account.ban"))
        );
        assert_eq!(
            method("tradeblock Bob 0 scam"),
            Some(Ok("account.trade_block"))
        );
        assert_eq!(method("record Bob"), Some(Ok("account.record")));
        assert_eq!(method("reports"), Some(Ok("reports.list")));
        assert_eq!(method("mute Bob 30"), Some(Err(USAGE)));
        assert_eq!(method("ban Bob soon spam"), Some(Err(USAGE)));
        assert_eq!(method("kick Bob nowhere"), Some(Err(USAGE)));
        assert_eq!(method("spawn trex"), None);
        let Some(Ok(say)) = parse("say", "Restart in five") else {
            panic!("say parses");
        };
        assert!(!allowed(Role::Moderator, &say) && allowed(Role::Admin, &say));
        let Some(Ok(mute)) = parse("mute", "Bob 0 spam") else {
            panic!("mute parses");
        };
        assert!(allowed(Role::Moderator, &mute));
    }
}
