//! The page's calls: `{"method": ..., "params": ..., "confirmed": ...}` made into a
//! [`libretrv_admin::Request`] with libretrv-admin's own decoding and checks, as trvctl's requests
//! are, and the lists the page's forms offer ([`meta`]).

use libretrv_admin::{
    AUDIT_TAIL_MAX, AdminError, CLASS_LEVEL_MAX, CollectionKindName, ContainerName, Emote,
    GEAR_LEVEL_MAX, GEM_LEVEL_MAX, GEM_TIER_MAX, GIVEN_STATS_MAX, GRANT_MAX, GearType, GemElement,
    GemSize, ITEM_SEARCH_MAX, MASTERY_GRANT_MAX, MASTERY_LEVEL_MAX, METHODS, MOB_SPAWN_MAX,
    PUPPET_ATTACK_MAX_SECONDS, PUPPET_ATTACK_MIN_SECONDS, PUPPET_SPAWN_MAX, PUPPET_WANDER_MAX,
    RARITY_MAX, RARITY_NAMES, Request, StatName, WORLD_TIER_MAX, XP_GRANT_MAX,
};
use serde::Deserialize;
use serde_json::{Value, json};

/// Methods that take something away for good or put many players out: the page asks before it
/// sends one, and this server refuses one that does not say `"confirmed": true`. `world.reset`,
/// `world.regen`, `account.reset_profile`, `account.restore`, `account.delete` and `import.skip`
/// also need their own `confirm` parameter, which libretrv-admin checks.
pub const DESTRUCTIVE: [&str; 22] = [
    "account.reset_profile",
    "account.restore",
    "account.delete",
    "account.deny",
    "account.ban",
    "session.kick",
    "server.shutdown",
    "import.skip",
    "import.apply",
    "world.reset",
    "world.regen",
    "world.unprotect",
    "inventory.remove",
    "collection.remove",
    "puppet.remove",
    "mob.despawn",
    "boards.clear",
    "club.disband",
    "club.purge",
    "gear.restat",
    "account.reclaim_names",
    "access.deny",
];

/// One call from the page.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Call {
    method: String,
    #[serde(default)]
    params: Option<Value>,
    /// The admin said yes to a [`DESTRUCTIVE`] method.
    #[serde(default)]
    confirmed: bool,
}

/// Makes the page's call `body` into a request: decoded by libretrv-admin
/// ([`Request::from_method_params`]) and checked ([`Request::validate`]) before it goes to
/// trvd, which checks it again.
///
/// # Errors
///
/// An [`AdminError`] of [`AdminError::INVALID_REQUEST`] for a body that is not a call or a
/// [`DESTRUCTIVE`] method without `"confirmed": true`; otherwise libretrv-admin's own error.
pub fn build_request(body: &[u8]) -> Result<Request, AdminError> {
    let call: Call = serde_json::from_slice(body).map_err(|_| {
        AdminError::invalid_request(
            "a call is {\"method\": ..., \"params\": {...}, \"confirmed\": bool}",
        )
    })?;
    let request = Request::from_method_params(&call.method, call.params)?;
    request.validate()?;
    if DESTRUCTIVE.contains(&request.method()) && !call.confirmed && !is_dry_run(&request) {
        return Err(AdminError::invalid_request(format!(
            "{} takes \"confirmed\": true",
            request.method()
        )));
    }
    Ok(request)
}

/// Whether the request changes nothing (an `import.apply` dry run, a `gear.restat` without
/// `apply`).
fn is_dry_run(request: &Request) -> bool {
    match request {
        Request::ImportApply(params) => params.dry_run,
        Request::GearRestat(params) => !params.apply,
        Request::AccountReclaimNames(params) => !params.apply,
        _ => false,
    }
}

/// An error as the page shows it.
pub fn error_json(error: &AdminError) -> Value {
    json!({
        "ok": false,
        "error": {
            "code": error.code,
            "category": error.category(),
            "message": error.message,
        },
    })
}

/// A result as the page shows it.
pub fn result_json(method: &str, result: Value) -> Value {
    json!({"ok": true, "method": method, "result": result})
}

fn names<T: serde::Serialize>(values: impl IntoIterator<Item = T>) -> Vec<Value> {
    values
        .into_iter()
        .map(|value| serde_json::to_value(value).unwrap_or(Value::Null))
        .collect()
}

/// The names and bounds the page's forms offer, from libretrv-admin's own lists, so that the page
/// and the protocol never drift apart.
pub fn meta() -> Value {
    json!({
        "methods": METHODS.as_slice(),
        "destructive": DESTRUCTIVE.as_slice(),
        "stats": names(StatName::ALL),
        "gear_types": names(GearType::ALL),
        "gem_elements": names([GemElement::Fire, GemElement::Water, GemElement::Air, GemElement::Cosmic]),
        "gem_sizes": names([GemSize::Small, GemSize::Big]),
        "rarities": RARITY_NAMES.as_slice(),
        "collection_kinds": names(CollectionKindName::ALL),
        "containers": names(ContainerName::ALL),
        "emotes": names(Emote::ALL),
        "chat_channels": ["say", "world"],
        "item_search_kinds": ["any", "gear", "gem", "equipment", "holdable"],
        "privileges": ["staff", "player", "developer"],
        "collections_modes": ["earned", "all"],
        "currencies": ["credits", "cubits"],
        "world_kinds": ["hub", "adventure"],
        "merge_modes": ["merge", "remote_wins"],
        "tower_difficulties": ["normal", "hard", "ultra"],
        "puppet_actions": [
            "goto", "teleport", "face", "stop", "attack", "ability", "shoot", "fight", "follow",
            "spawn", "despawn", "titan", "say", "jump", "emote", "class", "wander", "equip",
            "world", "style", "unstyle", "costume", "uncostume", "choose", "unchoose",
        ],
        "limits": {
            "grant_max": GRANT_MAX,
            "rarity_max": RARITY_MAX,
            "gear_level_max": GEAR_LEVEL_MAX,
            "gem_tier_max": GEM_TIER_MAX,
            "gem_level_max": GEM_LEVEL_MAX,
            "given_stats_max": GIVEN_STATS_MAX,
            "xp_grant_max": XP_GRANT_MAX,
            "class_level_max": CLASS_LEVEL_MAX,
            "mastery_grant_max": MASTERY_GRANT_MAX,
            "mastery_level_max": MASTERY_LEVEL_MAX,
            "world_tier_max": WORLD_TIER_MAX,
            "puppet_spawn_max": PUPPET_SPAWN_MAX,
            "mob_spawn_max": MOB_SPAWN_MAX,
            "item_search_max": ITEM_SEARCH_MAX,
            "audit_tail_max": AUDIT_TAIL_MAX,
            "puppet_wander_max": PUPPET_WANDER_MAX,
            "puppet_attack_min_seconds": PUPPET_ATTACK_MIN_SECONDS,
            "puppet_attack_max_seconds": PUPPET_ATTACK_MAX_SECONDS,
        },
    })
}

#[cfg(test)]
mod tests {
    use libretrv_admin::{
        AccountId, AccountRef, GearGrantParams, PrefabPath, PuppetAction, StatGiven, WorldRef,
    };

    use super::*;

    fn build(value: Value) -> Result<Request, AdminError> {
        build_request(value.to_string().as_bytes())
    }

    #[test]
    fn a_call_becomes_the_request_trvctl_would_send() {
        let request = build(json!({
            "method": "inventory.grant",
            "params": {"account": "3", "prefab": "placeable/block/primal/yellow", "count": 5},
        }))
        .unwrap();
        assert_eq!(
            request,
            Request::InventoryGrant(libretrv_admin::InventoryGrantParams {
                account: AccountRef::Id(AccountId(3)),
                prefab: PrefabPath::new("placeable/block/primal/yellow").unwrap(),
                count: 5,
            })
        );
        // A gear piece with every value left out but a stat, and --force.
        let request = build(json!({
            "method": "gear.grant",
            "params": {"account": "Rick", "item_type": "melee",
                       "stats": [{"stat": "critical_damage"}], "unchecked": true},
        }))
        .unwrap();
        let Request::GearGrant(GearGrantParams {
            account,
            prefab: None,
            item_type: Some(GearType::Melee),
            rarity: None,
            level: None,
            stats,
            style: None,
            unchecked: true,
        }) = request
        else {
            panic!("{request:?}");
        };
        assert_eq!(account, AccountRef::Name("Rick".parse().unwrap()));
        assert_eq!(
            stats,
            [StatGiven {
                stat: StatName::CriticalDamage,
                amount: None
            }]
        );
        // A world by id, a teleport to a point; the paramless methods with and without params.
        let request = build(json!({
            "method": "world.tp",
            "params": {"account": 3, "world": 2, "position": [1.5, 80.0, -3.0]},
        }))
        .unwrap();
        assert!(matches!(
            request,
            Request::WorldTp(libretrv_admin::WorldTpParams {
                world: WorldRef::Id(_),
                position: Some(_),
                ..
            })
        ));
        assert_eq!(
            build(json!({"method": "world.list"})).unwrap(),
            Request::WorldList
        );
        assert_eq!(
            build(json!({"method": "status", "params": {}})).unwrap(),
            Request::Status
        );
        let request = build(json!({
            "method": "puppet.act",
            "params": {"puppet": 1, "action": {"kind": "spawn", "mob": "spider", "count": 2}},
        }))
        .unwrap();
        assert!(matches!(
            request,
            Request::PuppetAct(libretrv_admin::PuppetActParams {
                action: PuppetAction::Spawn { count: 2, .. },
                ..
            })
        ));
    }

    #[test]
    fn trv_admins_checks_hold_before_anything_is_sent() {
        let invalid = |value: Value| build(value).unwrap_err();
        assert_eq!(
            invalid(json!({"method": "nope"})).code,
            AdminError::UNKNOWN_METHOD
        );
        assert_eq!(
            invalid(json!({"method": "inventory.grant",
                           "params": {"account": 3, "prefab": "a", "count": 0}}))
            .code,
            AdminError::INVALID_PARAMS
        );
        assert_eq!(
            invalid(json!({"method": "inventory.grant",
                           "params": {"account": 3, "prefab": "../x", "count": 1}}))
            .code,
            AdminError::INVALID_PARAMS
        );
        assert_eq!(
            invalid(json!({"method": "world.list", "params": {"extra": 1}})).code,
            AdminError::INVALID_PARAMS
        );
        assert_eq!(
            invalid(json!({"method": "mob.spawn",
                           "params": {"account": 3, "mob": "spider", "count": 9}}))
            .code,
            AdminError::INVALID_PARAMS
        );
        // Not a call at all.
        assert_eq!(
            build_request(b"method=status").unwrap_err().code,
            AdminError::INVALID_REQUEST
        );
        assert_eq!(
            invalid(json!({"method": "status", "token": "x"})).code,
            AdminError::INVALID_REQUEST
        );
    }

    #[test]
    fn a_destructive_call_needs_the_admins_yes_and_its_own_confirm() {
        let regen = |confirm: bool, confirmed: bool| {
            build(json!({"method": "world.regen",
                         "params": {"world": "novice", "confirm": confirm},
                         "confirmed": confirmed}))
        };
        assert_eq!(
            regen(true, false).unwrap_err().code,
            AdminError::INVALID_REQUEST
        );
        assert_eq!(
            regen(false, true).unwrap_err().code,
            AdminError::INVALID_PARAMS
        );
        assert!(matches!(regen(true, true), Ok(Request::WorldRegen(_))));
        let remove = |confirmed: bool| {
            build(json!({"method": "collection.remove",
                         "params": {"account": 3, "kind": "mount"},
                         "confirmed": confirmed}))
        };
        assert!(remove(false).is_err());
        assert!(remove(true).is_ok());
        // A dry run changes nothing and needs no yes.
        let apply = |dry_run: bool| {
            build(json!({"method": "import.apply",
                         "params": {"account": 3, "mode": "merge",
                                    "include_cornerstone": false, "dry_run": dry_run}}))
        };
        assert!(apply(true).is_ok());
        assert!(apply(false).is_err());
        for method in DESTRUCTIVE {
            assert!(METHODS.contains(&method), "{method}");
        }
    }

    #[test]
    fn the_lists_are_trv_admins_names() {
        let meta = meta();
        assert_eq!(meta["methods"].as_array().unwrap().len(), METHODS.len());
        assert!(
            meta["stats"]
                .as_array()
                .unwrap()
                .contains(&json!("critical_damage"))
        );
        assert!(
            meta["gear_types"]
                .as_array()
                .unwrap()
                .contains(&json!("melee"))
        );
        assert!(
            meta["gem_sizes"]
                .as_array()
                .unwrap()
                .contains(&json!("big"))
        );
        let kinds = meta["collection_kinds"].as_array().unwrap();
        for kind in ["fishing_pole", "style", "costume", "secondary_skin"] {
            assert!(kinds.contains(&json!(kind)), "{kind}");
        }
        assert_eq!(meta["rarities"][0], json!("Common"));
        // Every puppet action the page offers is one libretrv-admin takes.
        for kind in meta["puppet_actions"].as_array().unwrap() {
            let wire = json!({"kind": kind});
            let error = serde_json::from_value::<PuppetAction>(wire).err();
            let unknown = error.is_some_and(|error| error.to_string().contains("unknown variant"));
            assert!(!unknown, "{kind}");
        }
        // Every list is of strings the protocol reads back.
        for name in meta["containers"].as_array().unwrap() {
            serde_json::from_value::<ContainerName>(name.clone()).unwrap();
        }
        for name in meta["item_search_kinds"].as_array().unwrap() {
            serde_json::from_value::<libretrv_admin::ItemSearchKind>(name.clone()).unwrap();
        }
        for name in meta["world_kinds"].as_array().unwrap() {
            serde_json::from_value::<libretrv_admin::WorldKind>(name.clone()).unwrap();
        }
        for name in meta["merge_modes"].as_array().unwrap() {
            serde_json::from_value::<libretrv_admin::MergeMode>(name.clone()).unwrap();
        }
        for name in meta["tower_difficulties"].as_array().unwrap() {
            serde_json::from_value::<libretrv_admin::TowerDifficulty>(name.clone()).unwrap();
        }
        for name in meta["privileges"].as_array().unwrap() {
            serde_json::from_value::<libretrv_admin::PrivilegeName>(name.clone()).unwrap();
        }
        for name in meta["collections_modes"].as_array().unwrap() {
            serde_json::from_value::<libretrv_admin::CollectionsMode>(name.clone()).unwrap();
        }
        for name in meta["currencies"].as_array().unwrap() {
            serde_json::from_value::<libretrv_admin::CurrencyName>(name.clone()).unwrap();
        }
        for name in meta["chat_channels"].as_array().unwrap() {
            serde_json::from_value::<libretrv_admin::ChatChannel>(name.clone()).unwrap();
        }
    }
}
