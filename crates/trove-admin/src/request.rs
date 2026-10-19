//! Admin requests: one [`Request`] variant per method, with typed parameters.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::types::{
    Aabb, AccountRef, AreaId, DisplayName, GlyphAccountId, MergeMode, PendingToken, WorldKind,
    WorldName, WorldRef, check_free_text,
};
use crate::wire::AdminError;

/// Largest `n` accepted by `audit.tail`.
pub const AUDIT_TAIL_MAX: u32 = 10_000;

/// Every method name, as it appears on the wire.
pub const METHODS: [&str; 18] = [
    "status",
    "account.list",
    "account.allow",
    "account.deny",
    "account.pending",
    "account.allow_pending",
    "import.status",
    "import.arm",
    "import.cancel",
    "import.apply",
    "import.skip",
    "world.list",
    "world.create",
    "world.reset",
    "world.protect",
    "world.unprotect",
    "world.areas",
    "audit.tail",
];

/// Methods without parameters: `params` may be absent, `null` or `{}`.
const PARAMLESS: [&str; 4] = ["status", "account.list", "account.pending", "world.list"];

/// One admin request.
///
/// Serialized adjacently tagged, e.g. `{"method": "account.deny", "params": {"account": 3}}`;
/// methods without parameters omit `params`. Each variant names the result type the backend
/// returns (see [`crate::results`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params")]
pub enum Request {
    /// `status`: version, uptime, roles and connected players; returns
    /// [`ServerStatus`](crate::results::ServerStatus).
    #[serde(rename = "status")]
    Status,
    /// `account.list`: every known account; returns a list of
    /// [`AccountSummary`](crate::results::AccountSummary).
    #[serde(rename = "account.list")]
    AccountList,
    /// `account.allow`: allow a Glyph account to log in, creating its local account (import state
    /// `never`) when it is new; returns [`AccountSummary`](crate::results::AccountSummary).
    #[serde(rename = "account.allow")]
    AccountAllow(AccountAllowParams),
    /// `account.deny`: take an account off the allow-list, keeping its local data; returns
    /// [`AccountSummary`](crate::results::AccountSummary).
    #[serde(rename = "account.deny")]
    AccountDeny(AccountParams),
    /// `account.pending`: logins refused because the account is unknown (kept in troved's memory
    /// only); returns a list of [`PendingLogin`](crate::results::PendingLogin).
    #[serde(rename = "account.pending")]
    AccountPending,
    /// `account.allow_pending`: allow the account behind a pending login; returns
    /// [`AccountSummary`](crate::results::AccountSummary).
    #[serde(rename = "account.allow_pending")]
    AccountAllowPending(AllowPendingParams),
    /// `import.status`: an account's import state; returns
    /// [`ImportStatus`](crate::results::ImportStatus).
    #[serde(rename = "import.status")]
    ImportStatus(AccountParams),
    /// `import.arm`: relay the account's next login to the official servers and decode its
    /// profile into staging only; returns [`ImportStatus`](crate::results::ImportStatus).
    #[serde(rename = "import.arm")]
    ImportArm(AccountParams),
    /// `import.cancel`: disarm an armed re-import or discard staged rows; returns
    /// [`ImportStatus`](crate::results::ImportStatus).
    #[serde(rename = "import.cancel")]
    ImportCancel(AccountParams),
    /// `import.apply`: merge staged rows into the account's local data (with `dry_run`, only
    /// report what would change); returns [`ApplyReport`](crate::results::ApplyReport).
    #[serde(rename = "import.apply")]
    ImportApply(ImportApplyParams),
    /// `import.skip`: mark an account that was never imported as imported, with an empty
    /// profile, so that its next login is local without the first-entrance import (requires
    /// `confirm: true`). For test accounts and for reaching the local hub before the import
    /// relay exists; a real import can follow with `import.arm` and `import.apply`. Returns
    /// [`ImportStatus`](crate::results::ImportStatus).
    #[serde(rename = "import.skip")]
    ImportSkip(ImportSkipParams),
    /// `world.list`: every world; returns a list of
    /// [`WorldSummary`](crate::results::WorldSummary).
    #[serde(rename = "world.list")]
    WorldList,
    /// `world.create`: add a world; returns [`WorldSummary`](crate::results::WorldSummary).
    #[serde(rename = "world.create")]
    WorldCreate(WorldCreateParams),
    /// `world.reset`: discard every block edit of a world (requires `confirm: true`); returns
    /// [`WorldResetReport`](crate::results::WorldResetReport).
    #[serde(rename = "world.reset")]
    WorldReset(WorldResetParams),
    /// `world.protect`: add a protected, non-editable box to a world; returns
    /// [`ProtectedArea`](crate::results::ProtectedArea).
    #[serde(rename = "world.protect")]
    WorldProtect(WorldProtectParams),
    /// `world.unprotect`: remove a protected area; returns the removed
    /// [`ProtectedArea`](crate::results::ProtectedArea).
    #[serde(rename = "world.unprotect")]
    WorldUnprotect(WorldUnprotectParams),
    /// `world.areas`: a world's protected areas; returns a list of
    /// [`ProtectedArea`](crate::results::ProtectedArea).
    #[serde(rename = "world.areas")]
    WorldAreas(WorldParams),
    /// `audit.tail`: the last `n` audit rows, oldest first; returns a list of
    /// [`AuditEntry`](crate::results::AuditEntry).
    #[serde(rename = "audit.tail")]
    AuditTail(AuditTailParams),
}

/// Parameters of `account.allow`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountAllowParams {
    /// Glyph account id from the login ticket (masked in `Debug` and `Display`).
    pub glyph_account_id: GlyphAccountId,
    /// Name shown in tables and logs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<DisplayName>,
}

/// Parameters naming one account: `account.deny`, `import.status`, `import.arm`, `import.cancel`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountParams {
    /// The account.
    pub account: AccountRef,
}

/// Parameters of `account.allow_pending`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AllowPendingParams {
    /// Token from `account.pending`.
    pub token: PendingToken,
    /// Name shown in tables and logs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<DisplayName>,
}

/// Parameters of `import.apply`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportApplyParams {
    /// The account whose staged rows are applied.
    pub account: AccountRef,
    /// How staged rows meet local rows.
    pub mode: MergeMode,
    /// Whether staged cornerstones take part; without it they are never touched.
    pub include_cornerstone: bool,
    /// Report what would change without changing anything.
    pub dry_run: bool,
}

/// Parameters of `import.skip`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportSkipParams {
    /// The account, which must be in import state `never`.
    pub account: AccountRef,
    /// Must be `true`; a guard against skipping an account's real first import by accident.
    pub confirm: bool,
}

/// Parameters of `world.create`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldCreateParams {
    /// Unique world name.
    pub name: WorldName,
    /// Hub or adventure world.
    pub kind: WorldKind,
    /// Generation seed; troved picks one when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
}

/// Parameters of `world.reset`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldResetParams {
    /// The world.
    pub world: WorldRef,
    /// Must be `true`; a guard against accidental resets.
    pub confirm: bool,
}

/// Parameters of `world.protect`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldProtectParams {
    /// The world.
    pub world: WorldRef,
    /// The protected box.
    pub aabb: Aabb,
    /// Free-text label (1–64 characters, no control characters).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Parameters of `world.unprotect`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldUnprotectParams {
    /// The world the area belongs to.
    pub world: WorldRef,
    /// The area to remove.
    pub area_id: AreaId,
}

/// Parameters naming one world: `world.areas`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldParams {
    /// The world.
    pub world: WorldRef,
}

/// Parameters of `audit.tail`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditTailParams {
    /// Number of rows, 1 to [`AUDIT_TAIL_MAX`].
    pub n: u32,
    /// Only rows whose action starts with this prefix (e.g. `import.`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_prefix: Option<String>,
}

impl Request {
    /// The method name as it appears on the wire (one of [`METHODS`]).
    pub fn method(&self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::AccountList => "account.list",
            Self::AccountAllow(_) => "account.allow",
            Self::AccountDeny(_) => "account.deny",
            Self::AccountPending => "account.pending",
            Self::AccountAllowPending(_) => "account.allow_pending",
            Self::ImportStatus(_) => "import.status",
            Self::ImportArm(_) => "import.arm",
            Self::ImportCancel(_) => "import.cancel",
            Self::ImportApply(_) => "import.apply",
            Self::ImportSkip(_) => "import.skip",
            Self::WorldList => "world.list",
            Self::WorldCreate(_) => "world.create",
            Self::WorldReset(_) => "world.reset",
            Self::WorldProtect(_) => "world.protect",
            Self::WorldUnprotect(_) => "world.unprotect",
            Self::WorldAreas(_) => "world.areas",
            Self::AuditTail(_) => "audit.tail",
        }
    }

    /// Whether the request changes state and must therefore be audited. A dry-run
    /// `import.apply` does not.
    pub fn is_mutating(&self) -> bool {
        match self {
            Self::Status
            | Self::AccountList
            | Self::AccountPending
            | Self::ImportStatus(_)
            | Self::WorldList
            | Self::WorldAreas(_)
            | Self::AuditTail(_) => false,
            Self::ImportApply(params) => !params.dry_run,
            Self::AccountAllow(_)
            | Self::AccountDeny(_)
            | Self::AccountAllowPending(_)
            | Self::ImportArm(_)
            | Self::ImportCancel(_)
            | Self::ImportSkip(_)
            | Self::WorldCreate(_)
            | Self::WorldReset(_)
            | Self::WorldProtect(_)
            | Self::WorldUnprotect(_) => true,
        }
    }

    /// Checks the rules that the parameter types cannot express: `world.reset` and
    /// `import.skip` need `confirm: true`, labels and prefixes are short printable text,
    /// `audit.tail` takes 1 to [`AUDIT_TAIL_MAX`] rows.
    ///
    /// # Errors
    ///
    /// An [`AdminError::INVALID_PARAMS`] error naming the rule.
    pub fn validate(&self) -> Result<(), AdminError> {
        let checked = match self {
            Self::WorldReset(params) if !params.confirm => {
                return Err(AdminError::invalid_params(
                    "world.reset requires \"confirm\": true",
                ));
            }
            Self::ImportSkip(params) if !params.confirm => {
                return Err(AdminError::invalid_params(
                    "import.skip requires \"confirm\": true",
                ));
            }
            Self::WorldProtect(WorldProtectParams {
                label: Some(label), ..
            }) => check_free_text("label", label),
            Self::AuditTail(params) => {
                if !(1..=AUDIT_TAIL_MAX).contains(&params.n) {
                    return Err(AdminError::invalid_params(format!(
                        "n must be between 1 and {AUDIT_TAIL_MAX}"
                    )));
                }
                match &params.action_prefix {
                    Some(prefix) => check_free_text("action prefix", prefix),
                    None => Ok(()),
                }
            }
            _ => Ok(()),
        };
        checked.map_err(|invalid| AdminError::invalid_params(invalid.message()))
    }

    /// Builds a request from a method name and its raw `params`.
    ///
    /// For methods without parameters, `params` may be absent, `null` or an empty object.
    ///
    /// # Errors
    ///
    /// [`AdminError::UNKNOWN_METHOD`] for a method not in [`METHODS`], otherwise
    /// [`AdminError::INVALID_PARAMS`] when `params` do not fit the method. Does not run
    /// [`Request::validate`].
    pub fn from_method_params(method: &str, params: Option<Value>) -> Result<Self, AdminError> {
        if !METHODS.contains(&method) {
            return Err(AdminError::unknown_method(format!(
                "unknown method {}",
                quote_for_message(method)
            )));
        }
        let params = match params {
            Some(Value::Null) => None,
            Some(Value::Object(map)) if map.is_empty() && PARAMLESS.contains(&method) => None,
            other => other,
        };
        let mut object = Map::new();
        object.insert("method".to_owned(), Value::String(method.to_owned()));
        if let Some(params) = params {
            object.insert("params".to_owned(), params);
        }
        serde_json::from_value(Value::Object(object)).map_err(|error| {
            AdminError::invalid_params(format!(
                "invalid params for {method}: {}",
                redact_values(&error.to_string())
            ))
        })
    }
}

/// How a value that serde quotes in an error message ends.
#[derive(Clone, Copy)]
enum ValueEnd {
    /// At the next backtick: integers, floats, booleans.
    Backtick,
    /// After exactly one character and a backtick.
    OneChar,
    /// At the closing quote of a `Debug`-escaped string.
    DebugString,
    /// At the backtick before the list of expected variants.
    BeforeExpected,
}

/// Where serde repeats a caller-supplied value, as `(text before it, kind kept, end)`.
const ECHOED_VALUES: [(&str, &str, ValueEnd); 6] = [
    ("boolean `", "boolean", ValueEnd::Backtick),
    ("integer `", "integer", ValueEnd::Backtick),
    ("floating point `", "floating point", ValueEnd::Backtick),
    ("character `", "character", ValueEnd::OneChar),
    ("string \"", "string", ValueEnd::DebugString),
    (
        "unknown variant `",
        "unknown variant",
        ValueEnd::BeforeExpected,
    ),
];

/// Drops the values serde repeats in its messages ("invalid type: integer \`12345678\`, expected
/// a string") and keeps only their kind: the value may be a Glyph account id or an email sent
/// with the wrong JSON type, and error messages travel and get displayed.
fn redact_values(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut rest = message;
    while let Some((at, (marker, kind, end))) = ECHOED_VALUES
        .iter()
        .filter_map(|echo| rest.find(echo.0).map(|at| (at, *echo)))
        .min_by_key(|(at, _)| *at)
    {
        out.push_str(&rest[..at]);
        out.push_str(kind);
        let value = &rest[at + marker.len()..];
        // When the end cannot be found the remainder is dropped rather than shown.
        rest = match end {
            ValueEnd::Backtick => value.find('`').map_or("", |end| &value[end + 1..]),
            ValueEnd::OneChar => {
                let mut chars = value.chars();
                chars.next();
                chars.as_str().strip_prefix('`').unwrap_or("")
            }
            ValueEnd::DebugString => {
                let mut chars = value.chars();
                loop {
                    match chars.next() {
                        Some('\\') => {
                            chars.next();
                        }
                        Some('"') => break chars.as_str(),
                        Some(_) => {}
                        None => break "",
                    }
                }
            }
            // The variant is not escaped, but the expected list never contains this text.
            ValueEnd::BeforeExpected => value
                .rfind("`, expected ")
                .or_else(|| value.rfind("`, there are no variants"))
                .map_or("", |end| &value[end + 1..]),
        };
    }
    out.push_str(rest);
    out
}

/// Quotes caller-supplied text for an error message, cut to a short prefix.
pub(crate) fn quote_for_message(text: &str) -> String {
    const MAX: usize = 40;
    let mut quoted = String::from("\"");
    for c in text.chars().take(MAX) {
        quoted.extend(c.escape_debug());
    }
    if text.chars().nth(MAX).is_some() {
        quoted.push_str("...");
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use serde_json::json;

    use super::*;
    use crate::types::{AccountId, WorldId};
    use crate::wire::{decode_request, encode_request};

    fn account(id: u64) -> AccountParams {
        AccountParams {
            account: AccountRef(AccountId(id)),
        }
    }

    fn world_name(name: &str) -> WorldName {
        WorldName::new(name).unwrap()
    }

    /// Every variant with the exact JSON it must produce.
    fn samples() -> Vec<(Request, Value)> {
        vec![
            (Request::Status, json!({"method": "status"})),
            (Request::AccountList, json!({"method": "account.list"})),
            (
                Request::AccountAllow(AccountAllowParams {
                    glyph_account_id: GlyphAccountId::new("12345678").unwrap(),
                    display_name: Some(DisplayName::new("Rick").unwrap()),
                }),
                json!({"method": "account.allow",
                       "params": {"glyph_account_id": "12345678", "display_name": "Rick"}}),
            ),
            (
                Request::AccountDeny(account(3)),
                json!({"method": "account.deny", "params": {"account": 3}}),
            ),
            (
                Request::AccountPending,
                json!({"method": "account.pending"}),
            ),
            (
                Request::AccountAllowPending(AllowPendingParams {
                    token: PendingToken::new("p-1a2b").unwrap(),
                    display_name: None,
                }),
                json!({"method": "account.allow_pending", "params": {"token": "p-1a2b"}}),
            ),
            (
                Request::ImportStatus(account(3)),
                json!({"method": "import.status", "params": {"account": 3}}),
            ),
            (
                Request::ImportArm(account(3)),
                json!({"method": "import.arm", "params": {"account": 3}}),
            ),
            (
                Request::ImportCancel(account(3)),
                json!({"method": "import.cancel", "params": {"account": 3}}),
            ),
            (
                Request::ImportApply(ImportApplyParams {
                    account: AccountRef(AccountId(3)),
                    mode: MergeMode::RemoteWins,
                    include_cornerstone: true,
                    dry_run: false,
                }),
                json!({"method": "import.apply",
                       "params": {"account": 3, "mode": "remote_wins",
                                  "include_cornerstone": true, "dry_run": false}}),
            ),
            (
                Request::ImportSkip(ImportSkipParams {
                    account: AccountRef(AccountId(4)),
                    confirm: true,
                }),
                json!({"method": "import.skip", "params": {"account": 4, "confirm": true}}),
            ),
            (Request::WorldList, json!({"method": "world.list"})),
            (
                Request::WorldCreate(WorldCreateParams {
                    name: world_name("hub"),
                    kind: WorldKind::Hub,
                    seed: Some(42),
                }),
                json!({"method": "world.create",
                       "params": {"name": "hub", "kind": "hub", "seed": 42}}),
            ),
            (
                Request::WorldReset(WorldResetParams {
                    world: WorldRef::Id(WorldId(2)),
                    confirm: true,
                }),
                json!({"method": "world.reset", "params": {"world": 2, "confirm": true}}),
            ),
            (
                Request::WorldProtect(WorldProtectParams {
                    world: WorldRef::Name(world_name("hub")),
                    aabb: Aabb::new([-8, 0, -8], [8, 64, 8]).unwrap(),
                    label: Some("centre".to_owned()),
                }),
                json!({"method": "world.protect",
                       "params": {"world": "hub",
                                  "aabb": {"min": [-8, 0, -8], "max": [8, 64, 8]},
                                  "label": "centre"}}),
            ),
            (
                Request::WorldUnprotect(WorldUnprotectParams {
                    world: WorldRef::Name(world_name("hub")),
                    area_id: AreaId(5),
                }),
                json!({"method": "world.unprotect", "params": {"world": "hub", "area_id": 5}}),
            ),
            (
                Request::WorldAreas(WorldParams {
                    world: WorldRef::Id(WorldId(1)),
                }),
                json!({"method": "world.areas", "params": {"world": 1}}),
            ),
            (
                Request::AuditTail(AuditTailParams {
                    n: 20,
                    action_prefix: Some("import.".to_owned()),
                }),
                json!({"method": "audit.tail", "params": {"n": 20, "action_prefix": "import."}}),
            ),
        ]
    }

    #[test]
    fn every_variant_round_trips_with_its_exact_method_string() {
        let samples = samples();
        let mut seen = BTreeSet::new();
        for (request, expected) in &samples {
            let method = expected["method"].as_str().unwrap();
            assert_eq!(request.method(), method);
            assert_eq!(
                &serde_json::to_value(request).unwrap(),
                expected,
                "{method}"
            );
            assert_eq!(
                &serde_json::from_value::<Request>(expected.clone()).unwrap(),
                request,
                "{method}"
            );

            let line = encode_request(41, request).unwrap();
            assert!(line.ends_with(b"\n"));
            let mut on_wire: Value = serde_json::from_slice(&line).unwrap();
            assert_eq!(on_wire["id"], json!(41));
            on_wire.as_object_mut().unwrap().remove("id");
            assert_eq!(&on_wire, expected, "{method}");
            assert_eq!(decode_request(&line).unwrap(), (41, request.clone()));

            assert_eq!(
                expected.get("params").is_none(),
                PARAMLESS.contains(&method),
                "{method}: params presence"
            );
            assert!(seen.insert(method), "{method} sampled twice");
        }
        assert_eq!(
            seen,
            METHODS.into_iter().collect::<BTreeSet<_>>(),
            "samples must cover METHODS"
        );
        assert_eq!(samples.len(), METHODS.len());
    }

    #[test]
    fn mutating_methods_are_flagged() {
        let mutating: BTreeSet<&str> = samples()
            .iter()
            .filter(|(request, _)| request.is_mutating())
            .map(|(request, _)| request.method())
            .collect();
        let expected: BTreeSet<&str> = [
            "account.allow",
            "account.deny",
            "account.allow_pending",
            "import.arm",
            "import.cancel",
            "import.apply",
            "import.skip",
            "world.create",
            "world.reset",
            "world.protect",
            "world.unprotect",
        ]
        .into_iter()
        .collect();
        assert_eq!(mutating, expected);

        let dry_run = Request::ImportApply(ImportApplyParams {
            account: AccountRef(AccountId(1)),
            mode: MergeMode::Merge,
            include_cornerstone: false,
            dry_run: true,
        });
        assert!(!dry_run.is_mutating());
    }

    #[test]
    fn paramless_methods_accept_absent_null_or_empty_params() {
        for params in [None, Some(Value::Null), Some(json!({}))] {
            assert_eq!(
                Request::from_method_params("world.list", params).unwrap(),
                Request::WorldList
            );
        }
        let err =
            Request::from_method_params("status", Some(json!({"verbose": true}))).unwrap_err();
        assert_eq!(err.code, AdminError::INVALID_PARAMS);
    }

    #[test]
    fn methods_with_params_reject_missing_or_unknown_fields() {
        for params in [
            None,
            Some(Value::Null),
            Some(json!({})),
            Some(json!({"account": 3, "dry_run": true})),
            Some(json!({"account": "3"})),
        ] {
            let err = Request::from_method_params("account.deny", params.clone()).unwrap_err();
            assert_eq!(err.code, AdminError::INVALID_PARAMS, "{params:?}");
        }
        let err = Request::from_method_params(
            "import.apply",
            Some(json!({"account": 1, "mode": "merge", "include_cornerstone": false, "dryrun": true})),
        )
        .unwrap_err();
        assert_eq!(err.code, AdminError::INVALID_PARAMS);
    }

    #[test]
    fn unknown_methods_are_reported_with_a_short_quote() {
        let err = Request::from_method_params("world.nuke", None).unwrap_err();
        assert_eq!(err.code, AdminError::UNKNOWN_METHOD);
        assert!(err.message.contains("\"world.nuke\""));

        let long = "x".repeat(500);
        let err = Request::from_method_params(&long, None).unwrap_err();
        assert!(err.message.len() < 100, "{}", err.message);
    }

    #[test]
    fn validation_rules() {
        let reset = Request::WorldReset(WorldResetParams {
            world: WorldRef::Id(WorldId(1)),
            confirm: false,
        });
        assert_eq!(
            reset.validate().unwrap_err().code,
            AdminError::INVALID_PARAMS
        );
        let skip = |confirm| {
            Request::ImportSkip(ImportSkipParams {
                account: AccountRef(AccountId(1)),
                confirm,
            })
        };
        let refused = skip(false).validate().unwrap_err();
        assert_eq!(refused.code, AdminError::INVALID_PARAMS);
        assert!(refused.message.contains("confirm"), "{refused}");
        assert!(skip(true).validate().is_ok());
        assert_eq!(
            Request::from_method_params("import.skip", Some(json!({"account": 1})))
                .unwrap_err()
                .code,
            AdminError::INVALID_PARAMS,
            "confirm is required on the wire"
        );

        for n in [0, AUDIT_TAIL_MAX + 1] {
            let tail = Request::AuditTail(AuditTailParams {
                n,
                action_prefix: None,
            });
            assert!(tail.validate().is_err(), "n = {n}");
        }
        let tail = Request::AuditTail(AuditTailParams {
            n: AUDIT_TAIL_MAX,
            action_prefix: Some("world.".to_owned()),
        });
        assert!(tail.validate().is_ok());
        let tail = Request::AuditTail(AuditTailParams {
            n: 5,
            action_prefix: Some(String::new()),
        });
        assert!(tail.validate().is_err());

        let protect = |label: &str| {
            Request::WorldProtect(WorldProtectParams {
                world: WorldRef::Id(WorldId(1)),
                aabb: Aabb::new([0, 0, 0], [1, 1, 1]).unwrap(),
                label: Some(label.to_owned()),
            })
        };
        assert!(protect("centre").validate().is_ok());
        assert!(protect("bad\u{1b}[0m").validate().is_err());
        assert!(protect(&"l".repeat(65)).validate().is_err());
    }

    #[test]
    fn redaction_keeps_the_kind_and_drops_the_value() {
        for (message, expected) in [
            (
                "invalid type: integer `12345678`, expected a string",
                "invalid type: integer, expected a string",
            ),
            (
                "invalid value: integer `-5`, expected u64",
                "invalid value: integer, expected u64",
            ),
            (
                "invalid type: floating point `1.5`, expected u32",
                "invalid type: floating point, expected u32",
            ),
            (
                "invalid type: boolean `true`, expected a local id",
                "invalid type: boolean, expected a local id",
            ),
            (
                "invalid type: character ```, expected a string",
                "invalid type: character, expected a string",
            ),
            (
                r#"invalid type: string "a\"b`c, expected d", expected a boolean"#,
                "invalid type: string, expected a boolean",
            ),
            (
                "unknown variant `me@example.com`, expected `merge` or `remote_wins`",
                "unknown variant, expected `merge` or `remote_wins`",
            ),
            (
                "unknown variant `x`, expected y`, expected `hub` or `adventure`",
                "unknown variant, expected `hub` or `adventure`",
            ),
            // Nothing caller-supplied, or names rather than values: unchanged.
            ("missing field `account`", "missing field `account`"),
            (
                "unknown field `dryrun`, expected one of `account`, `mode`",
                "unknown field `dryrun`, expected one of `account`, `mode`",
            ),
            (
                "invalid length 2, expected an array of length 3",
                "invalid length 2, expected an array of length 3",
            ),
            // An unterminated value is dropped, not shown.
            ("invalid type: string \"12345678", "invalid type: string"),
        ] {
            assert_eq!(redact_values(message), expected, "{message}");
        }
    }

    #[test]
    fn invalid_params_never_echo_values() {
        for params in [
            json!({"glyph_account_id": 12_345_678}),
            json!({"glyph_account_id": "12345678", "display_name": 12_345_678}),
            json!({"glyph_account_id": "someone@example.com"}),
            json!({"glyph_account_id": "12345678", "display_name": "someone@example.com"}),
        ] {
            let error = Request::from_method_params("account.allow", Some(params)).unwrap_err();
            assert_eq!(error.code, AdminError::INVALID_PARAMS);
            for secret in ["12345678", "someone@example.com"] {
                assert!(!error.message.contains(secret), "{}", error.message);
                assert!(!error.to_string().contains(secret), "{error}");
            }
        }
        let error = Request::from_method_params(
            "import.apply",
            Some(json!({"account": 1, "mode": "someone@example.com",
                        "include_cornerstone": false, "dry_run": true})),
        )
        .unwrap_err();
        assert!(!error.message.contains("someone@example.com"), "{error}");
        assert!(error.message.contains("unknown variant"), "{error}");
    }

    #[test]
    fn quoting_escapes_and_truncates() {
        assert_eq!(quote_for_message("a\nb"), "\"a\\nb\"");
        assert_eq!(
            quote_for_message(&"y".repeat(41)),
            format!("\"{}...\"", "y".repeat(40))
        );
    }
}
