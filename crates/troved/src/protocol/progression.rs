//! The progression systems on the wire (the subclass and star chart design, section 2.3): the own
//! entity's 0x7E8, f1 a string map of each system's `ProgressionStatus` by name, owner only
//! (FACT form, `protocol/components/p1-103-457.yaml`; the order of its four lists INFERRED from
//! the authority's offsets: f0 the upgrades held, f1 the open nodes, f2 and f3 the (upgrade,
//! claim) and (node, claim) pairs paid), and the window's one event, `ClientRefreshProgressionUI
//! ()` (FACT, `FUN_1405e29b0`; the client's handler redraws the window).

use trove_codec::RawMessage;
use trove_entity::{Body, BuildError, Delta, Obj, Val};

use super::events::action_event;
use crate::world::net_event::{CLIENT_REFRESH_PROGRESSION_UI, PROGRESSION_COMPONENT_ID};

/// The own entity's progression systems (FACT, component 0x7E8, index 1012).
pub const PROGRESSION_COMPONENT: u64 = 0x7E8;

/// A player's status in one system as 0x7E8 shows it (module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProgressionShown {
    /// f0: the upgrades held, in the order taken.
    pub upgrades: Vec<String>,
    /// f1: the open nodes, unlocked and derived.
    pub open: Vec<String>,
    /// f2: the (upgrade, claim) pairs paid.
    pub upgrade_claims: Vec<(String, String)>,
    /// f3: the (node, claim) pairs paid.
    pub unlock_claims: Vec<(String, String)>,
}

impl ProgressionShown {
    fn element(&self) -> Val {
        let strings = |list: &[String]| Val::List(list.iter().cloned().map(Val::Str).collect());
        let pairs = |list: &[(String, String)]| {
            let pair = |(a, b): &(String, String)| {
                Val::Obj(
                    Obj::new()
                        .with(0, Val::Str(a.clone()))
                        .with(1, Val::Str(b.clone())),
                )
            };
            Val::List(list.iter().map(pair).collect())
        };
        Val::Obj(
            Obj::new()
                .with(0, strings(&self.upgrades))
                .with(1, strings(&self.open))
                .with(2, pairs(&self.upgrade_claims))
                .with(3, pairs(&self.unlock_claims)),
        )
    }
}

/// f1's map of `systems`, each by name.
fn systems_map(systems: &[(String, ProgressionShown)]) -> Val {
    let entries = systems
        .iter()
        .map(|(name, shown)| (name.clone(), shown.element()));
    Val::StrMap(entries.collect())
}

/// The own entity's 0x7E8 at its entry, with `systems`.
///
/// # Errors
///
/// [`BuildError`] when a field does not fit the client's class, a bug here.
pub fn progression_body(systems: &[(String, ProgressionShown)]) -> Result<Body, BuildError> {
    let mut body = Body::new(PROGRESSION_COMPONENT)?;
    body.set(1, systems_map(systems))?;
    Ok(body)
}

/// The own entity's 0x7E8 delta that shows `systems`: f1 whole.
///
/// # Errors
///
/// [`BuildError`] when a field does not fit the client's class, a bug here.
pub fn progression_delta(systems: &[(String, ProgressionShown)]) -> Result<Delta, BuildError> {
    let mut delta = Delta::new(PROGRESSION_COMPONENT)?;
    delta.set(1, systems_map(systems))?;
    Ok(delta)
}

/// `ClientRefreshProgressionUI {0: own, 1: (), 4: 1012}`: the window redraws from 0x7E8 and shows
/// its action button again (module docs).
#[must_use]
pub fn refresh_progression(own: u64) -> RawMessage {
    action_event(
        own,
        CLIENT_REFRESH_PROGRESSION_UI,
        &[],
        PROGRESSION_COMPONENT_ID,
    )
}
