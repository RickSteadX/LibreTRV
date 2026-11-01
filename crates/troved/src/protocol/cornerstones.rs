//! Cornerstones on the wire: the plots troved shows (`trove_world::cornerstone`), a claim's reply
//! and a pick-up. A plot is an entity of the client's `cornerstone` prefab whose component 0x92
//! holds its `CornerstoneInfo` and its state (FACT, docs/research/wire-decode-server-features.md
//! section 2); the owner's 0x96 holds the cornerstones it has placed in the world and, for its
//! owner alone, its slots ([`cornerstones_body`]), which answer its slot events ([`slot_answer`]).

use std::collections::BTreeMap;
use std::f32::consts::FRAC_PI_2;

use trove_codec::RawMessage;
use trove_entity::{Body, BuildError, Delta, Obj, UpdateBuilder, Val, wires};
use trove_world::{CornerstoneSettings, PlotSpec, PlotState, SLOTS};

use super::entities::{entity_update, object_spawn, transform};
use super::events::net_event_message;
use crate::world::net_event::{self, Param};

/// The plot's prefab, `prefabs/cornerstone.binfab`, the one holder of 0x92 in the install
/// (OBSERVED).
pub const PLOT_PREFAB: &str = "cornerstone";

/// The plot's component: section 1 f0 its `CornerstoneInfo`, f1 its state (FACT).
pub const PLOT_COMPONENT: u64 = 0x92;

/// The blueprint model a plot shows, its sign: f0 the blueprint's path, f1 its scale.
pub const SIGN_COMPONENT: u64 = 0x4A;

/// A player's cornerstones: f0 the `CornerstoneInfo` of each it has placed in the world, by plot
/// (FACT).
pub const CORNERSTONES_COMPONENT: u64 = 0x96;

/// The scale of a plot's sign, a twelfth (OBSERVED in every plot spawn, the prefab's own).
const SIGN_SCALE: f32 = 1.0 / 12.0;

/// Why a body here is never refused.
const IN_SCHEMA: &str = "the body's fields are in the component schema, of their types";

/// A plot as its 0x92 shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlotInfo<'a> {
    /// Its entity id.
    pub id: u64,
    /// Where it stands.
    pub spec: PlotSpec,
    /// Its state.
    pub state: PlotState,
    /// The cornerstone's owner on it, its player's entity and name.
    pub owner: Option<(u64, &'a str)>,
    /// Whether that cornerstone is damageable.
    pub damageable: bool,
}

impl PlotInfo<'_> {
    /// `CornerstoneInfo` f9: true on a free plot, the damage setting under a cornerstone.
    fn f9(&self) -> Val {
        Val::Bool(self.owner.is_none() || self.damageable)
    }
}

/// `KCornerstoneState` (FACT): 0 free, 2 under construction, 1 ready.
fn state_number(state: PlotState) -> i64 {
    match state {
        PlotState::Free => 0,
        PlotState::Building => 2,
        PlotState::Ready => 1,
    }
}

/// The plot's 0x92: its `CornerstoneInfo` whole (f0 its id, f1 its lot's origin `(x, 0, z)`, f2
/// its floor, f3 its facing, f4 1, f5 to f7 the owner, f7 empty on a free plot, f8 0, f9 the
/// damage setting), then its state, as the official plot spawns hold it (OBSERVED). f9 is true on
/// a free plot and false under a cornerstone (OBSERVED: the claims' updates); under one it is the
/// owner's setting, which the client's policy reads (INFERRED mirror of 0x96 f5).
fn plot_body(plot: &PlotInfo<'_>) -> Body {
    let [x, z] = plot.spec.origin.map(i64::from);
    // The id's eight bytes as they are.
    let entity = |id: u64| Val::I64(id as i64);
    let (owner, name) = plot.owner.unwrap_or((0, ""));
    let owners = plot.owner.map(|(owner, _)| entity(owner));
    let info = Obj::new()
        .with(0, entity(plot.id))
        .with(1, Val::Ints(vec![x, 0, z]))
        .with(2, Val::Int(i64::from(plot.spec.floor)))
        .with(3, Val::Int(i64::from(plot.spec.facing)))
        .with(4, Val::Int(1))
        .with(5, entity(owner))
        .with(6, Val::Str(name.to_owned()))
        .with(7, Val::List(owners.into_iter().collect()))
        .with(8, Val::I64(0))
        .with(9, plot.f9());
    let mut body = Body::new(PLOT_COMPONENT).expect(IN_SCHEMA);
    body.set(0, Val::Obj(info))
        .and_then(|body| body.set(1, Val::Int(state_number(plot.state))))
        .expect(IN_SCHEMA);
    body
}

/// `WORLD_SPAWN_ENTITY` of the plot `plot` over [`PLOT_PREFAB`] in form A: its transform where it
/// stands ([`PlotSpec::stand`]) turned a quarter turn per facing (OBSERVED: 90° at facing 1, 270°
/// at 3), its 0x92 and, with `sign`, the sign's path at a twelfth's scale. The official server
/// spawned plots as whole entities, form B, with these components (OBSERVED, 103-459); form A over
/// the prefab is ours, as for placed objects, until the real client shows it.
#[must_use]
pub fn plot_spawn(plot: &PlotInfo<'_>, sign: Option<&str>) -> RawMessage {
    let position = plot.spec.stand();
    let yaw = f32::from(plot.spec.facing) * FRAC_PI_2;
    let mut run = UpdateBuilder::new();
    run.push(&transform(position, None, Some(yaw)))
        .push(&plot_body(plot));
    if let Some(path) = sign {
        let mut model = Body::new(SIGN_COMPONENT).expect(IN_SCHEMA);
        model
            .set(0, Val::Str(path.to_owned()))
            .and_then(|model| model.set(1, Val::F32(SIGN_SCALE)))
            .expect(IN_SCHEMA);
        run.push(&model);
    }
    object_spawn(plot.id, PLOT_PREFAB, run.bytes(), position)
}

/// A plot event's true and false, its `uint` 2 and 0 (OBSERVED: `SetLightingEnabled` and
/// `UpdateLighting` in every claim of the goldens, as `SetClientMounted` has them).
const fn flag(on: bool) -> Param {
    Param::Uint(if on { 2 } else { 0 })
}

/// The plot's net event `name`, on its 0x92.
fn plot_event(plot: u64, name: &str, params: &[Param]) -> RawMessage {
    net_event_message(plot, name, params, net_event::PLOT_COMPONENT_ID)
}

/// `SetLightingEnabled (on)` on the plot `plot`.
fn lighting_enabled(plot: u64, on: bool) -> RawMessage {
    plot_event(plot, net_event::SET_LIGHTING_ENABLED, &[flag(on)])
}

/// A claim's effects on the plot `plot`: `PlayClaimEffect ()`, then `SetLightingEnabled` true,
/// false and false (OBSERVED, every claim of the goldens).
#[must_use]
pub fn claim_effects(plot: u64) -> Vec<RawMessage> {
    vec![
        plot_event(plot, net_event::PLAY_CLAIM_EFFECT, &[]),
        lighting_enabled(plot, true),
        lighting_enabled(plot, false),
        lighting_enabled(plot, false),
    ]
}

/// The plot `plot` turning ready: `UpdateLighting (true, 0)`, then `SetLightingEnabled (true)`
/// (OBSERVED, about 6 s after each claim).
#[must_use]
pub fn ready_lights(plot: u64) -> Vec<RawMessage> {
    let params = [flag(true), Param::Int(0)];
    vec![
        plot_event(plot, net_event::UPDATE_LIGHTING, &params),
        lighting_enabled(plot, true),
    ]
}

/// `UpdateLighting (false, chunk)`: the chunk `chunk` of the ready plot `plot`'s lot relit
/// (OBSERVED: chunks 0 to 15, one about every 0.12 s).
#[must_use]
pub fn chunk_lit(plot: u64, chunk: u32) -> RawMessage {
    let params = [flag(false), Param::Int(chunk.into())];
    plot_event(plot, net_event::UPDATE_LIGHTING, &params)
}

/// `WORLD_ENTITY_UPDATE` of the plot `plot` in its new state: 0x92 with the owner's fields where
/// a claim or a pick-up changes them (f5 to f7 and f9, as [`plot_spawn`] writes them, f7 written
/// empty on a free plot; nothing at ready) and the state, then 0x4A with `sign` where given. The
/// official claim's and ready's forms (OBSERVED, the two claims of the chloromancer capture), the
/// sign the path as spawned (INFERRED: masked in the goldens); a pick-up's INFERRED.
#[must_use]
pub fn plot_update(plot: &PlotInfo<'_>, sign: Option<&str>) -> RawMessage {
    let mut cornerstone = Delta::new(PLOT_COMPONENT).expect(IN_SCHEMA);
    if plot.state != PlotState::Ready {
        let (owner, name) = plot.owner.unwrap_or((0, ""));
        let owners = plot.owner.map(|(owner, _)| Val::I64(owner as i64));
        let info = Obj::new()
            .with(5, Val::I64(owner as i64))
            .with(6, Val::Str(name.to_owned()))
            .with(7, Val::List(owners.into_iter().collect()))
            .with(9, plot.f9());
        cornerstone.set(0, Val::Obj(info)).expect(IN_SCHEMA);
    }
    cornerstone
        .set(1, Val::Int(state_number(plot.state)))
        .expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    run.push_delta(&cornerstone);
    if let Some(path) = sign {
        let mut model = Delta::new(SIGN_COMPONENT).expect(IN_SCHEMA);
        model.set(0, Val::Str(path.to_owned())).expect(IN_SCHEMA);
        run.push_delta(&model);
    }
    entity_update(plot.id, &[run.bytes()])
}

/// `WORLD_ENTITY_UPDATE` of the plot `plot` whose cornerstone's owner made it damageable or not:
/// 0x92 f9 (INFERRED, as [`plot_spawn`] writes it).
#[must_use]
pub fn plot_damage(plot: u64, damageable: bool) -> RawMessage {
    let mut cornerstone = Delta::new(PLOT_COMPONENT).expect(IN_SCHEMA);
    let info = Obj::new().with(9, Val::Bool(damageable));
    cornerstone.set(0, Val::Obj(info)).expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    run.push_delta(&cornerstone);
    entity_update(plot, &[run.bytes()])
}

/// `WORLD_ENTITY_UPDATE` of the player `owner` whose cornerstone on the plot `plot` it made
/// damageable or not, to every player in the world: its 0x96 f0 entry's f9 (op 2; INFERRED, as
/// [`owner_update`] writes it).
#[must_use]
pub fn owner_damage(owner: u64, plot: u64, damageable: bool) -> RawMessage {
    let mut held = Delta::new(CORNERSTONES_COMPONENT).expect(IN_SCHEMA);
    let info = Obj::new().with(9, Val::Bool(damageable));
    held.patch_entry(0, plot, Val::Obj(info)).expect(IN_SCHEMA);
    let mut run = UpdateBuilder::new();
    run.push_delta(&held);
    entity_update(owner, &[run.bytes()])
}

/// The `CornerstoneInfo` in 0x96 f0 of the cornerstone of `owner`, its player's entity and name,
/// on the plot `plot` standing at `spec` (OBSERVED, the claims' updates): f0 the plot, f1 its
/// lot's origin, f2 its floor, f3 its facing left out at 0, f5 to f7 the owner, f9 `damageable`
/// (false at both claims of the goldens, the setting off).
fn placed_info(plot: u64, spec: PlotSpec, (owner, name): (u64, &str), damageable: bool) -> Obj {
    let [x, z] = spec.origin.map(i64::from);
    let mut info = Obj::new()
        .with(0, Val::I64(plot as i64))
        .with(1, Val::Ints(vec![x, 0, z]))
        .with(2, Val::Int(i64::from(spec.floor)))
        .with(5, Val::I64(owner as i64))
        .with(6, Val::Str(name.to_owned()))
        .with(7, Val::List(vec![Val::I64(owner as i64)]))
        .with(9, Val::Bool(damageable));
    if spec.facing != 0 {
        info.put(0, 3, Val::Int(i64::from(spec.facing)));
    }
    info
}

/// A player's cornerstones as its 0x96 shows them whole ([`cornerstones_body`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeldCornerstones {
    /// The plots its cornerstones stand on in its world, by entity id, and whether each is
    /// damageable.
    pub placed: Vec<(u64, PlotSpec, bool)>,
    /// Its slots' names, by slot; a slot without one shows the client's default name.
    pub names: BTreeMap<u8, String>,
    /// Its selected slot and its damage setting.
    pub settings: CornerstoneSettings,
}

/// The player's 0x96 whole, as its entity carries it at entry: f0 the `CornerstoneInfo` of each
/// cornerstone in `held` standing in its world, the player `owner` named `name`; then, which only
/// its owner gets (FACT, the schema's owner-only flag), f1 its [`SLOTS`] slots, each with its
/// name in f5 (an empty element for the client's default name), f2 the selected slot, f3 every
/// slot enabled (the owner's decision of 2026-10-31), f4 true (it may switch) and f5 its damage
/// setting. The slots' form is FACT, their values ours.
///
/// # Errors
///
/// [`BuildError`] when the body does not fit the client's class, a bug here.
pub fn cornerstones_body(
    owner: u64,
    name: &str,
    held: &HeldCornerstones,
) -> Result<Body, BuildError> {
    let placed = held.placed.iter().map(|&(plot, spec, damageable)| {
        let info = placed_info(plot, spec, (owner, name), damageable);
        (plot, Val::Obj(info))
    });
    let slots = (0..SLOTS as u8).map(|slot| {
        let storage = held
            .names
            .get(&slot)
            .map_or_else(Obj::new, |name| Obj::new().with(5, Val::Str(name.clone())));
        (u64::from(slot), Val::Obj(storage))
    });
    let mut body = Body::new(CORNERSTONES_COMPONENT)?;
    body.set(0, Val::Map(placed.collect()))?
        .set(1, Val::Map(slots.collect()))?
        .set(2, Val::Int(i64::from(held.settings.slot)))?
        .set(3, Val::List(vec![Val::Int(1); SLOTS]))?
        .set(4, Val::Bool(true))?
        .set(5, Val::Bool(held.settings.damageable))?;
    Ok(body)
}

/// `WORLD_ENTITY_UPDATE` of the player `owner` whose cornerstone went from the plot `gone` to
/// `placed` (either may be `None`), to every player in the world (OBSERVED, 2 claims and 2 other
/// players' in the chloromancer capture; a pick-up's INFERRED):
/// - at a claim its own fields' f0 the lot's centre `(x + 8, floor, z + 8)` and f1 true (the
///   meaning of both UNKNOWN)
/// - 0x96 f0 op 3 for `gone`, op 1 for `placed` with its `CornerstoneInfo` (as
///   [`cornerstones_body`] holds it), counting the cornerstones it then holds.
#[must_use]
pub fn owner_update(owner: u64, placed: Option<&PlotInfo<'_>>, gone: Option<u64>) -> RawMessage {
    let mut run = UpdateBuilder::new();
    let mut held = Delta::new(CORNERSTONES_COMPONENT).expect(IN_SCHEMA);
    if let Some(gone) = gone {
        held.remove_entry(0, gone).expect(IN_SCHEMA);
    }
    if let Some(plot) = placed {
        let [x, z] = plot.spec.origin.map(i64::from);
        let floor = i64::from(plot.spec.floor);
        let mut own = Body::new(wires::ENTITY).expect(IN_SCHEMA);
        own.set_in(1, 0, Val::Ints(vec![x + 8, floor, z + 8]))
            .and_then(|own| own.set_in(1, 1, Val::Bool(true)))
            .expect(IN_SCHEMA);
        run.push(&own);
        let shown = plot.owner.unwrap_or((owner, ""));
        let info = placed_info(plot.id, plot.spec, shown, plot.damageable);
        held.insert_entry(0, plot.id, Val::Obj(info))
            .expect(IN_SCHEMA);
    }
    held.map_count(0, u64::from(placed.is_some()))
        .expect(IN_SCHEMA);
    run.push_delta(&held);
    entity_update(owner, &[run.bytes()])
}

/// What the server answers a slot event with, on the player's own 0x96.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotAnswer<'a> {
    /// The slot's name, `None` for the client's default.
    Named(u8, Option<&'a str>),
    /// The selected slot.
    Selected(u8),
    /// The damage setting.
    Damageable(bool),
}

/// `WORLD_ENTITY_UPDATE` of the player `owner`'s 0x96 with `answer`, to it alone (the fields are
/// owner-only): a name into the slot's f1 entry (op 2), or the entry back at the client's
/// defaults (op 1, empty); the selected slot in f2 with f4 true, which the client cleared before
/// it asked; or the damage setting in f5. The fields are FACT, the answers INFERRED: no golden
/// holds one.
#[must_use]
pub fn slot_answer(owner: u64, answer: SlotAnswer<'_>) -> RawMessage {
    let mut held = Delta::new(CORNERSTONES_COMPONENT).expect(IN_SCHEMA);
    match answer {
        SlotAnswer::Named(slot, Some(name)) => held.patch_entry(
            1,
            slot.into(),
            Val::Obj(Obj::new().with(5, Val::Str(name.to_owned()))),
        ),
        SlotAnswer::Named(slot, None) => held.insert_entry(1, slot.into(), Val::Obj(Obj::new())),
        SlotAnswer::Selected(slot) => held
            .set(2, Val::Int(slot.into()))
            .and_then(|held| held.set(4, Val::Bool(true))),
        SlotAnswer::Damageable(on) => held.set(5, Val::Bool(on)),
    }
    .expect(IN_SCHEMA);
    if let SlotAnswer::Named(..) = answer {
        held.map_count(1, SLOTS as u64).expect(IN_SCHEMA);
    }
    let mut run = UpdateBuilder::new();
    run.push_delta(&held);
    entity_update(owner, &[run.bytes()])
}
