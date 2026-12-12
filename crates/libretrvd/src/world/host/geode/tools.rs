//! The dispatcher of a cave's held tools (G0, never edited later): a `BeginOrQueueInteraction` or
//! `EndOrQueueInteraction` of an `abilities/discovery/*` or `item/crafting/geode/*` prefab in a
//! cave goes to its owner by prefab: the omni tool to G5 ([`super::gather`]), the module tools
//! to G10a ([`super::module_tools`]), the Thumper and the thrown consumables to G10b
//! ([`super::throws`]). Anything else, or anywhere else, is not theirs.

use libretrv_store::WorldKind;

use super::{Route, gather, module_tools, throws};
use crate::world::actions::{Answer, Context};
use crate::world::net_event::Param;

/// Who serves a held prefab in a cave.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owner {
    /// The omni tool (G5).
    Omni,
    /// A module tool (G10a).
    Module,
    /// The Thumper or a thrown consumable (G10b).
    Throw,
}

/// The discovery abilities by folder (FACT the install's `prefabs/abilities/discovery`).
const DISCOVERY: &str = "abilities/discovery/";
/// The geode crafted items.
const GEODE_ITEMS: &str = "item/crafting/geode/";
/// The module tools' folders: Vaca-matic, Pathpainter, Climbing Claw, Barrier, Rocket Boots.
const MODULE_TOOLS: [&str; 5] = [
    "vacuum",
    "pathpainter",
    "hookshot",
    "barrier",
    "jump_thruster",
];
/// The Thumper's and the consumables' folders.
const THROWN: [&str; 2] = ["vision", "consumable"];

/// The owner of `path`, `None` for a prefab no cave owner serves.
fn owner(path: &[u8]) -> Option<Owner> {
    let path = std::str::from_utf8(path).ok()?;
    if path.starts_with(GEODE_ITEMS) {
        return Some(Owner::Throw);
    }
    let folder = path.strip_prefix(DISCOVERY)?.split('/').next()?;
    // The tool itself is `omni_tool` at the folder's root; its parts sit in `omnitool/`.
    if folder == "omni_tool" || folder == "omnitool" {
        Some(Owner::Omni)
    } else if MODULE_TOOLS.contains(&folder) {
        Some(Owner::Module)
    } else if THROWN.contains(&folder) {
        Some(Owner::Throw)
    } else {
        None
    }
}

/// `BeginOrQueueInteraction (i64 subject, i64 counter, string path)` in a cave, to its owner.
pub(in crate::world) fn begin(context: &Context<'_>, params: &[Param]) -> Route<Answer> {
    let path = params.get(2).and_then(Param::as_text);
    match path
        .filter(|_| context.kind == WorldKind::GeodeCave)
        .and_then(owner)
    {
        Some(Owner::Omni) => gather::omni_begin(context, params),
        Some(Owner::Module) => module_tools::begin(context, params),
        Some(Owner::Throw) => throws::begin(context, params),
        None => Route::NotHandled,
    }
}

/// `EndOrQueueInteraction (i64 counter, string path)` in a cave, to its owner.
pub(in crate::world) fn end(context: &Context<'_>, params: &[Param]) -> Route<Answer> {
    let path = params.get(1).and_then(Param::as_text);
    match path
        .filter(|_| context.kind == WorldKind::GeodeCave)
        .and_then(owner)
    {
        Some(Owner::Omni) => gather::omni_end(context, params),
        Some(Owner::Module) => module_tools::end(context, params),
        Some(Owner::Throw) => throws::end(context, params),
        None => Route::NotHandled,
    }
}

#[cfg(test)]
mod tests {
    use super::{Owner, owner};

    #[test]
    fn the_omni_tool_and_its_parts_go_to_gathering() {
        assert_eq!(owner(b"abilities/discovery/omni_tool"), Some(Owner::Omni));
        assert_eq!(
            owner(b"abilities/discovery/omnitool/mining_boost_spawner"),
            Some(Owner::Omni)
        );
        assert_eq!(
            owner(b"abilities/discovery/barrier/knockback_explosion"),
            Some(Owner::Module)
        );
    }
}
