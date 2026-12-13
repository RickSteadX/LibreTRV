//! The module tools (G10a): the Vaca-matic, the Pathpainter, the Barrier Generator and the Climbing
//! Claw on the abilities engine in a cave, the Rocket Boots' companion values, the omni tool's hold.
//!
//! - **The engine.** The install's module tools (a 0x10E or a 0x27C under `abilities/discovery`)
//!   are in the ability table; in a world of a type tools.yaml's `engine.world_types` holds, a
//!   begin of one of `engine.tools` its user holds ([`holds`]; trvd lets it by its bar check) runs
//!   whatever its readiness. Its cost is the
//!   engine's (a 0x10E's at its begin, not below 0; a 0x27C's at its attach, above 0), which the
//!   energy engine routes to N-Charge in mode 3 (G2c); its cooldown is told with its 0x112, its f2
//!   goes on its user through the effects engine, whose tag gates read the bound upgrades'
//!   effects (G8a). What the effects engine holds without running it is run here: a crystal
//!   harvester (0x31A) harvests, a module modifier (0x38A) adds to its tool's values.
//! - **Values** (`asked`): each tool's bound upgrade values (G8a's grants: `useCost`,
//!   `cooldown`, `grapple_range`, `grapple_bullet_index`) and each held 0x38A naming it (the claw
//!   companions', `hookshot_effect_free`'s Set 0), over its prefab's 0x382 (FACT the names).
//! - **Answers** (`arrive`, [`tick`]): a begin of a tool of `answer_ms` waits that long on the
//!   cave's clock, an end of it behind it (OBSERVED the earliest answers); the claw answers at
//!   once, its hook's flight deciding its attach.
//! - **Harvest** ([`tick`]): while its user holds a 0x31A, each coin it may take within the
//!   widest radius held is claimed as a walk-over's (G5), its spawn at once (OBSERVED the crystals
//!   in the cost's frame; INFERRED the radius about the feet).
//! - **The claw's shot** ([`claw_shot`]): `SetProjectileOrigin` on 318 is the Shot of the
//!   claw's live or queued grapple.
//! - **The omni tool**: its hold slows its user by its 0x36A f17 from its begin (today's `Other`)
//!   to its end (which the engine never hears, as before), the item the source (FACT the row,
//!   OBSERVED ×0.5; ours at once, not +100 ms); its cooldown of `omni.cooldown_ms` starts untold at
//!   its begin, the completion told (OBSERVED once a use).
//! - **Boots** ([`held_modifiers`]): the companions' 0x38A on the jump thruster scale its rate with
//!   the upgrades' (`loadout::thrust_factor`).
//! - Each use the engine starts pushes [`CaveEvent::ToolUsed`], as does each omni tool begin.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use libretrv_content::binfab::{self, Object, Value};
use libretrv_content::tables::{Modifier, NamedModifier, prefab_key};
use serde::Deserialize;

use super::CaveEvent;
use crate::abilities::{AbilityInput, Queued, RunningKind};
use crate::events::{EntityId, Outgoing, SessionId, WorldEvent};
use crate::instance::{Instance, Player};
use crate::inventory::ContainerKind;
use crate::registry::Registry;
use crate::stats::Source;

/// data/geode/tools.yaml (module docs; each value's mark is the file's).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolsData {
    /// Where its values come from.
    pub src: String,
    /// The tools the engine runs, and where.
    pub engine: EngineData,
    /// Each tool's answer after its begin, in ms, by its path.
    pub answer_ms: BTreeMap<String, u64>,
    /// The omni tool's hold.
    pub omni: OmniData,
}

/// The tools the engine runs in a cave.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EngineData {
    /// The world types they run in.
    pub world_types: Vec<i64>,
    /// Their paths.
    pub tools: Vec<String>,
}

/// The omni tool's hold.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OmniData {
    /// Its path.
    pub prefab: String,
    /// The cooldown its begin starts, whose completion is told.
    pub cooldown_ms: u64,
}

fn data() -> &'static ToolsData {
    &super::GeodeData::builtin().tools
}

/// The module tools' install facts the engine does not read, from the install's discovery
/// prefabs at load.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ToolsContent {
    /// Each discovery grapple's hooks, its 0x27C f30, in order.
    pub hooks: BTreeMap<String, Vec<String>>,
    /// Each module modifier effect (0x38A): the tool it names and its values.
    pub modifiers: BTreeMap<String, (String, Vec<NamedModifier>)>,
    /// Each crystal harvester effect (0x31A): its sphere's radius.
    pub harvesters: BTreeMap<String, f32>,
    /// The omni tool's hold modifiers, its 0x36A f17.
    pub omni_slow: Vec<Modifier>,
    /// Each block finder effect (0x362, the Thumper's totem's; G10b `super::reveal`).
    pub finders: BTreeMap<String, super::reveal::Finder>,
}

impl ToolsContent {
    /// The hook `index` of the grapple at `path`, `None` past its list.
    #[must_use]
    pub fn hook(&self, path: &str, index: usize) -> Option<&str> {
        self.hooks.get(path)?.get(index).map(String::as_str)
    }
}

/// The install's discovery prefabs (FACT).
const DISCOVERY: &str = "prefabs/abilities/discovery/**.binfab";
/// The grapple, the module modifier, the crystal harvester and the omni tool's components.
const GRAPPLE: u64 = 0x27C;
const MODULE_MODIFIER: u64 = 0x38A;
const HARVESTER: u64 = 0x31A;
const OMNI: u64 = 0x36A;

/// [`ToolsContent`] from the install's discovery prefabs; empty without them.
pub(crate) fn read_tools(install: &libretrv_content::Install) -> ToolsContent {
    let mut tools = ToolsContent::default();
    let Ok(entries) = install.entries(DISCOVERY) else {
        return tools;
    };
    for (entry, bytes) in install.scan(entries) {
        let Ok(bytes) = bytes else {
            continue;
        };
        let path = prefab_key(entry.path());
        let Ok(entity) = binfab::parse_entity(&bytes) else {
            continue;
        };
        let own = |kind| {
            let doc = binfab::parse_sections(entity.component(kind)?);
            doc.sections.get(1).cloned()
        };
        if let Some(own) = own(GRAPPLE) {
            let hooks = own.items(30).map(strings).unwrap_or_default();
            tools
                .hooks
                .insert(path.clone(), hooks.iter().map(|h| prefab_key(h)).collect());
        }
        if let Some(own) = own(MODULE_MODIFIER) {
            let named = objects(own.items(0).unwrap_or_default()).map(|value| NamedModifier {
                name: value.str(0).unwrap_or_default().to_owned(),
                op: value.get(1).and_then(Value::as_zigzag).unwrap_or(-1),
                amount: value.get(2).and_then(Value::as_f32).unwrap_or_default(),
            });
            let tool = prefab_key(own.str(1).unwrap_or_default());
            tools
                .modifiers
                .insert(path.clone(), (tool, named.collect()));
        }
        if let Some(own) = own(HARVESTER) {
            let shape = own.get(1).and_then(Value::as_object);
            let radius = shape.and_then(|shape| shape.get(1)?.as_f32());
            tools
                .harvesters
                .insert(path.clone(), radius.unwrap_or_default());
        }
        let finder = entity.component(super::reveal::BLOCK_FINDER);
        if let Some(finder) = finder.and_then(super::reveal::read_finder) {
            tools.finders.insert(path.clone(), finder);
        }
        if let Some(own) = own(OMNI) {
            let held = own.get(17).and_then(Value::as_object);
            let rows = held.and_then(|held| held.items(0)).unwrap_or_default();
            tools.omni_slow = objects(rows).map(Modifier::read).collect();
        }
    }
    tools
}

fn strings(list: &[Value<'_>]) -> Vec<String> {
    list.iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

fn objects<'a>(list: &'a [Value<'a>]) -> impl Iterator<Item = &'a Object<'a>> {
    list.iter().filter_map(|item| item.as_sections()?.first())
}

/// What a cave keeps of its tools.
#[derive(Debug, Clone, Default)]
pub struct Tools {
    /// The begins waiting for their answer, and the ends behind them, in arrival order.
    waiting: Vec<(Instant, SessionId, AbilityInput)>,
    /// Whether a waiting input is being run, which nothing holds again.
    replaying: bool,
    /// Each player's last tool use told, by its counter.
    used: BTreeMap<SessionId, i64>,
    /// Each player's held omni tool, its item.
    omni: BTreeMap<SessionId, u64>,
}

/// Whether `instance` runs the module tools on its engine: a cave of a type `engine.world_types`
/// holds.
fn runs_tools(instance: &Instance) -> bool {
    instance.geode.is_some() && data().engine.world_types.contains(&instance.sim.world_type)
}

/// Whether `path` is a module tool the engine runs.
#[must_use]
pub fn engine_tool(path: &str) -> bool {
    data().engine.tools.contains(&prefab_key(path))
}

/// Whether `item` of `path` is a module tool the engine runs that `session`'s player holds in
/// its DiscoveryInventory, in a cave that runs them: trvd lets its begin by the bar's check.
#[must_use]
pub fn holds(instance: &Instance, session: SessionId, item: u64, path: &str) -> bool {
    let Some(player) = instance.sim.players.get(&session) else {
        return false;
    };
    let found = player.inventory.find(EntityId(item));
    let path = prefab_key(path);
    let module = found.filter(|(kind, ..)| *kind == ContainerKind::Discovery);
    runs_tools(instance)
        && data().engine.tools.contains(&path)
        && module.is_some_and(|(.., slot)| prefab_key(&slot.item.prefab) == path)
}

/// `player`'s module at `path`, in its DiscoveryInventory.
fn module<'a>(player: &'a Player, path: &str) -> Option<&'a crate::inventory::Slot> {
    let container = player.inventory.container(ContainerKind::Discovery)?;
    let mut slots = container.slots().flatten();
    slots.find(|slot| prefab_key(&slot.item.prefab) == path)
}

/// `holder`'s module tools in `instance`, each with what its suit and its held module modifiers
/// add to its 0x382 (module docs); none outside a cave that runs them, nor one it does not hold.
pub(crate) fn asked(instance: &Instance, holder: EntityId) -> BTreeMap<String, Vec<NamedModifier>> {
    if !runs_tools(instance) {
        return BTreeMap::new();
    }
    let players = instance.sim.players.values();
    let Some(player) = players.into_iter().find(|player| player.entity == holder) else {
        return BTreeMap::new();
    };
    let tools = data().engine.tools.iter();
    tools
        .filter_map(|path| {
            let mut mods = upgrade_values(instance, module(player, path)?);
            mods.extend(held(instance, holder, path));
            Some((path.clone(), mods))
        })
        .collect()
}

/// The upgrade values of the module in `slot` (G8a's grants of its nodes).
fn upgrade_values(instance: &Instance, slot: &crate::inventory::Slot) -> Vec<NamedModifier> {
    let content = instance.content();
    let nodes = slot.item.data.upgrades().iter();
    let grants = nodes.filter_map(|node| content.suit.grants.get(node));
    let values = grants.flat_map(|grant| &grant.values);
    values
        .map(|value| NamedModifier {
            name: value.name.clone(),
            op: value.op,
            amount: value.amount,
        })
        .collect()
}

/// The values of the module modifiers (0x38A) `holder` holds that name `path`.
fn held(instance: &Instance, holder: EntityId, path: &str) -> Vec<NamedModifier> {
    let modifiers = &instance.content().tools.modifiers;
    let effects = instance.sim.effects.on(holder);
    let named = effects.filter_map(|effect| modifiers.get(&effect.prefab));
    let named = named.filter(|(tool, _)| tool == path);
    named
        .flat_map(|(_, values)| values.iter().cloned())
        .collect()
}

/// The values of the module modifiers `session`'s player holds that name the tool `path` (the
/// boots' companions, `loadout::thrust_factor`).
#[must_use]
pub fn held_modifiers(instance: &Instance, session: SessionId, path: &str) -> Vec<NamedModifier> {
    let Some(player) = instance.sim.players.get(&session) else {
        return Vec::new();
    };
    held(instance, player.entity, &prefab_key(path))
}

/// `input` of `session` arriving at `now` (module docs): what goes on to the engine, if anything
/// does now, and what the omni tool's hold tells.
pub(crate) fn arrive(
    instance: &mut Instance,
    session: SessionId,
    input: AbilityInput,
    now: Instant,
) -> (Option<AbilityInput>, Vec<Outgoing>) {
    if instance
        .geode
        .as_ref()
        .is_none_or(|cave| cave.tools.replaying)
    {
        return (Some(input), Vec::new());
    }
    let data = data();
    match input {
        // The omni tool's begin is today's Other, which the engine takes as ever.
        AbilityInput::Other { ref path, .. } if prefab_key(path) == data.omni.prefab => {
            let player = instance.sim.players.get(&session);
            let item = player.and_then(|player| module(player, &data.omni.prefab));
            let item = item.map(|slot| slot.item.id.0);
            let events =
                item.map_or_else(Vec::new, |item| omni_hold(instance, session, Some(item)));
            (Some(input), events)
        }
        // Its end is the hold's alone, as today the engine hears none.
        AbilityInput::End { ref path, .. } if prefab_key(path) == data.omni.prefab => {
            (None, omni_hold(instance, session, None))
        }
        AbilityInput::Begin { ref path, .. } if runs_tools(instance) => {
            match data.answer_ms.get(&prefab_key(path)) {
                Some(&ms) => {
                    wait(instance, (now + Duration::from_millis(ms), session), input);
                    (None, Vec::new())
                }
                None => (Some(input), Vec::new()),
            }
        }
        AbilityInput::End { counter, .. } => {
            let Some(cave) = instance.geode.as_ref() else {
                return (Some(input), Vec::new());
            };
            let behind = cave.tools.waiting.iter().find(|(_, waiter, waiting)| {
                *waiter == session
                    && matches!(waiting, AbilityInput::Begin { counter: begun, .. } if *begun == counter)
            });
            match behind.map(|(due, ..)| *due) {
                Some(due) => {
                    wait(instance, (due, session), input);
                    (None, Vec::new())
                }
                None => (Some(input), Vec::new()),
            }
        }
        input => (Some(input), Vec::new()),
    }
}

fn wait(instance: &mut Instance, (due, session): (Instant, SessionId), input: AbilityInput) {
    if let Some(cave) = instance.geode.as_mut() {
        cave.tools.waiting.push((due, session, input));
    }
}

/// The omni tool's hold of `session`'s player on `item` from now, or its end with `None`: its
/// slow set or taken off, every player told; its cooldown started untold at the hold.
fn omni_hold(instance: &mut Instance, session: SessionId, item: Option<u64>) -> Vec<Outgoing> {
    let (slow, cooldown) = {
        let content = instance.content();
        let ms = data().omni.cooldown_ms;
        (content.tools.omni_slow.clone(), ms as f64 / 1000.0)
    };
    let Some(cave) = instance.geode.as_mut() else {
        return Vec::new();
    };
    let (source, modifiers) = match item {
        Some(item) => {
            cave.tools.omni.insert(session, item);
            let prefab = data().omni.prefab.clone();
            cave.tell(session, CaveEvent::ToolUsed { prefab });
            (item, slow)
        }
        None => match cave.tools.omni.remove(&session) {
            Some(item) => (item, Vec::new()),
            None => return Vec::new(),
        },
    };
    let sessions: Vec<SessionId> = instance.sessions().collect();
    let Some(player) = instance.player_mut(session) else {
        return Vec::new();
    };
    if item.is_some() {
        let path = &data().omni.prefab;
        let _ = player
            .cooldowns_mut()
            .start(path, cooldown, "", "", 1, false);
    }
    let change = player.stats.set(Source::Cast(source), modifiers);
    if change.is_empty() {
        return Vec::new();
    }
    let event = WorldEvent::StatsChanged {
        player: player.entity,
        change,
    };
    sessions
        .into_iter()
        .map(|to| Outgoing::new(to, event.clone()))
        .collect()
}

/// Whether `input` is a module tool's begin, in a cave that runs them.
pub(crate) fn begun(instance: &Instance, input: &AbilityInput) -> bool {
    matches!(input, AbilityInput::Begin { path, .. } if runs_tools(instance) && engine_tool(path))
}

/// After a module tool's begin of `session` at `now`: its use told if the engine started it, and
/// its harvest run.
pub(crate) fn used(instance: &mut Instance, session: SessionId, now: Instant) {
    notice(instance, session);
    harvest(instance, session, now);
}

/// `session`'s live module tool use, told once as [`CaveEvent::ToolUsed`].
fn notice(instance: &mut Instance, session: SessionId) {
    let live = instance.player_state(session).and_then(|player| {
        let running = player.interaction().live()?;
        Some((running.counter, running.path.clone()))
    });
    let Some((counter, path)) = live.filter(|(_, path)| engine_tool(path)) else {
        return;
    };
    let Some(cave) = instance.geode.as_mut() else {
        return;
    };
    if cave.tools.used.insert(session, counter) != Some(counter) {
        cave.tell(session, CaveEvent::ToolUsed { prefab: path });
    }
}

/// `session`'s held crystal harvesters at `now` (module docs): the coins within the widest.
fn harvest(instance: &mut Instance, session: SessionId, now: Instant) {
    let Some(player) = instance.sim.players.get(&session) else {
        return;
    };
    let (holder, feet) = (player.entity, player.position.to_array());
    let harvesters = &instance.content().tools.harvesters;
    let held = instance.sim.effects.on(holder);
    let radii = held.filter_map(|effect| harvesters.get(&effect.prefab).copied());
    let Some(radius) = radii.reduce(f32::max) else {
        return;
    };
    super::coins::harvest(instance, session, (feet, radius), now);
}

/// The cave's tools at `now`: the answers due run in arrival order, then each player's use told
/// and its harvest.
pub fn tick(instance: &mut Instance, now: Instant) -> Vec<Outgoing> {
    let mut events = Vec::new();
    loop {
        let Some(cave) = instance.geode.as_mut() else {
            return events;
        };
        let due = cave.tools.waiting.iter().position(|(at, ..)| *at <= now);
        let Some(at) = due else {
            break;
        };
        let (_, session, input) = cave.tools.waiting.remove(at);
        cave.tools.replaying = true;
        events.extend(instance.ability_input(session, input, now));
        if let Some(cave) = instance.geode.as_mut() {
            cave.tools.replaying = false;
        }
    }
    let sessions: Vec<SessionId> = instance.sessions().collect();
    for session in sessions {
        notice(instance, session);
        harvest(instance, session, now);
    }
    events
}

/// The Climbing Claw's `SetProjectileOrigin (origin, direction)` on `item` of `session`'s player at
/// `now`: the Shot of its live grapple of that item, or of its last queued claw begin; `None` in no
/// cave or with no such grapple.
pub fn claw_shot(
    registry: &mut Registry,
    session: SessionId,
    item: i64,
    (origin, direction): ([f32; 3], [f32; 3]),
    now: Instant,
) -> Option<Vec<Outgoing>> {
    let instance = registry.located_mut(session).ok()?;
    if !runs_tools(instance) {
        return None;
    }
    let item = item as u64;
    let interaction = instance.player_state(session)?.interaction();
    let live = interaction
        .live()
        .filter(|running| running.item == item && matches!(running.kind, RunningKind::Grapple(_)));
    let queued = interaction.queued().filter_map(|queued| match queued {
        Queued::Begin {
            item: begun,
            counter,
            path,
            ..
        } if *begun == item && engine_tool(path) => Some(*counter),
        _ => None,
    });
    let counter = live.map(|running| running.counter).or(queued.last())?;
    let shot = AbilityInput::Shot {
        counter,
        origin,
        direction,
    };
    Some(registry.ability_input(session, shot, now))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The install's tools (`TRV_INSTALL`; skipped when unset): the claw's four hooks, the free
    /// claw's Set 0, a companion's −5, the harvesters' radii and the omni's ×0.5.
    #[test]
    fn the_tools_content_reads_from_the_install() {
        let Ok(path) = std::env::var("TRV_INSTALL") else {
            eprintln!("skipped: TRV_INSTALL unset");
            return;
        };
        let install = libretrv_content::Install::open(&path).unwrap();
        let tools = read_tools(&install);
        let claw = "abilities/discovery/hookshot";
        assert_eq!(
            tools.hook(claw, 1),
            Some("abilities/discovery/hookshot/hookshot_projectile_with_stun_01")
        );
        assert_eq!(tools.hooks[claw].len(), 4);
        let free = &tools.modifiers["abilities/discovery/hookshot/hookshot_effect_free"];
        let named = |m: &NamedModifier| (m.name.clone(), m.op, m.amount);
        assert_eq!(
            (free.0.as_str(), named(&free.1[0])),
            (claw, ("grapple_use_cost".into(), 2, 0.0))
        );
        let cost = &tools.modifiers["abilities/discovery/companion/claw_cost_01_effect"];
        assert_eq!(named(&cost.1[0]), ("grapple_use_cost".into(), 1, -5.0));
        let radius = |name: &str| tools.harvesters[&format!("abilities/discovery/vacuum/{name}")];
        let radii = ["base", "radius_01", "radius_02"]
            .map(|name| radius(&format!("vacuum_crystal_harvester_{name}")));
        assert_eq!(radii, [10.0, 15.0, 20.0]);
        let slow = &tools.omni_slow;
        assert_eq!(
            (slow.len(), slow[0].stat, slow[0].op, slow[0].amount),
            (1, 8, 4, 0.5)
        );
    }
}
