//! The client's rules for an own player, checked on an encoded entity.
//!
//! Each rule names the client code it comes from. The stats follow the client's recompute
//! (`FUN_1408f35b0`, docs/research/protocol-map/alive-and-stats.md section 3), so the maximum health
//! checked here is the one the client will compute, not the one trvd meant to send.
//!
//! | Rule | What the client does | Source |
//! |---|---|---|
//! | `alive` | acts only while current health (0x02 f22) is above 0; every frame clamps it into `[1, MaxHealth]` and stops once it is 0 or less, so MaxHealth (stat 2, truncated) must be at least 1 and f22, when sent, finite in `(0, MaxHealth]` | `FUN_1408cfd90`, `FUN_1408c2810`, `FUN_1408c0ff0` |
//! | `energy` | caps current energy (0x02 f5) at MaxEnergy (stat 3) every frame | alive-and-stats.md section 2 |
//! | `stats` | resizes the base array (0x0E f0) to 47; a body without it leaves every stat 0 | `FUN_1408f5c90` |
//! | `providers` | lets the server's stat providers (0x0E f3) rewrite stats; trvd sends none | `FUN_1408f35b0` |
//! | `level` | shows the active class's level from 0x14 f0 and marks it owned when f4 is 1 | `FUN_140645690`, `FUN_1406462e0` |
//! | `body` | loads the skeleton 0x50 f0 and hangs the parts of f1 on it; without them nothing is drawn | `FUN_14027bd30` |
//! | `animation` | loads the animation set 0x52 f0 | `FUN_1405fb140` |
//! | `bindings` | on a key press reads equipment 0x84 f0 at the key's slot type (53 entries, no bounds check) and uses the item in that global inventory slot; the jump needs slot type 40 bound, the left mouse button slot type 17; 400 + i is ability bar 0x194 slot i | `FUN_1401ff8c0`, `FUN_1407c1c80`, `FUN_1408d5060`, player-build.md section 2 |

use libretrv_content::binfab::{self, Value};

/// Stat 2, MaxHealth.
const MAX_HEALTH: usize = 2;
/// Stat 3, MaxEnergy.
const MAX_ENERGY: usize = 3;
/// Entries of the base array after the client's resize.
const STATS: usize = 47;
/// The context bit every world but Discovery gives a player (alive-and-stats.md section 3.3).
const HUB_CONTEXT: u32 = 1;
/// The stats a modifier changes whatever the context (`FUN_140873970`, account-wide stats).
const ACCOUNT_WIDE: [i64; 14] = [17, 21, 23, 25, 28, 29, 30, 32, 33, 34, 35, 36, 38, 41];
const CLAMP: f32 = 1e9;
/// Entries of 0x14's per-class vectors.
const CLASS_COUNT: usize = 18;
/// Equipment slot types (the table at `0x141351520`).
const SLOT_TYPES: usize = 53;
/// The slot types a player needs bound: 17 the basic ability (left mouse), 40 the jump.
const NEEDED_BINDINGS: [(usize, &str); 2] = [(17, "basic ability"), (40, "jump")];
/// The ability bar's range of global inventory slots.
const BAR_GLOBAL: std::ops::Range<i64> = 400..700;

/// A rule the entity breaks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    /// The rule's name, as in the module docs' table.
    pub rule: &'static str,
    /// What is wrong, in counts and signs; never a value of the entity.
    pub detail: String,
}

/// The stats the client computes from a 0x0E body for world context `world_bits` (1 in the hub)
/// at the Delve depth `depth` (`None` outside a Delve world): all 47, or `None` when the body does
/// not parse or has no base array.
fn computed_stats(body: &[u8], world_bits: u32, depth: Option<i64>) -> Option<[f32; STATS]> {
    let doc = binfab::parse_sections(body);
    if !doc.is_complete() {
        return None;
    }
    let root = doc.root()?;
    let mut base = [0.0f32; STATS];
    let items = root.items(0)?;
    for (slot, item) in base.iter_mut().zip(items) {
        let Value::Fixed32(bits) = item else {
            return None;
        };
        *slot = f32::from_bits(*bits);
    }
    // The context: the body's f5 (default 0x33) with the world's bits in (FUN_1408f5890).
    let sent = root.get(5).and_then(Value::as_zigzag).unwrap_or(0x33);
    let context = (u32::try_from(sent).unwrap_or(0x33) & !0x33) | world_bits;
    let modifiers: Vec<Modifier> = match root.get(1) {
        Some(Value::Map { entries, .. } | Value::IntMap { entries, .. }) => entries
            .iter()
            .filter_map(|(_, v)| Modifier::read(v))
            .collect(),
        _ => Vec::new(),
    };
    let live: Vec<&Modifier> = modifiers.iter().filter(|m| m.applies(context)).collect();
    let nullified: Vec<(i64, &[u8])> = live
        .iter()
        .filter(|m| m.op == 3)
        .map(|m| (m.stat, m.label))
        .collect();
    let mut out = [0.0f32; STATS];
    for (stat, value) in out.iter_mut().enumerate() {
        let mine = live.iter().filter(|m| {
            usize::try_from(m.stat).ok() == Some(stat)
                && m.op != 3
                && !nullified.contains(&(m.stat, m.label))
        });
        let mut a = Stage::default();
        let mut b = Stage::default();
        let (mut floor, mut ceiling, mut set) = (f32::MIN, f32::MAX, None::<f32>);
        for m in mine {
            let stage = if m.flags & 0x40 == 0 { &mut a } else { &mut b };
            let amount = m.amount(depth);
            match m.op {
                0 => stage.sum += amount,
                1 => stage.add += amount,
                2 => set = Some(set.map_or(amount, |s: f32| s.min(amount))),
                4 => stage.mul *= amount,
                5 => floor = floor.max(amount),
                6 => ceiling = ceiling.min(amount),
                _ => {}
            }
        }
        let mut v = a.apply(base[stat]).max(floor).min(ceiling);
        if let Some(set) = set {
            v = set;
        }
        *value = b.apply(v).max(floor).min(ceiling);
    }
    Some(out)
}

/// One stage of the recompute: adds, a product and a sum of factors.
struct Stage {
    add: f32,
    mul: f32,
    sum: f32,
}

impl Default for Stage {
    fn default() -> Self {
        Self {
            add: 0.0,
            mul: 1.0,
            sum: 1.0,
        }
    }
}

impl Stage {
    fn apply(&self, value: f32) -> f32 {
        ((value + self.add) * self.mul * self.sum).clamp(-CLAMP, CLAMP)
    }
}

/// A `ModData` (f0 stat, f1 operation, f2 amount, f3 label, f5 flags default 3, f6 the depth
/// factor, f7 1 to scale by depth, f8 an added amount).
struct Modifier<'a> {
    stat: i64,
    op: i64,
    amount: f32,
    label: &'a [u8],
    flags: u32,
    depth_factor: f32,
    depth_mode: i64,
    added: f32,
}

impl<'a> Modifier<'a> {
    fn read(value: &Value<'a>) -> Option<Self> {
        let object = match value {
            Value::Object(object) => object,
            Value::Sections(sections) => sections.first()?,
            _ => return None,
        };
        let float = |num| match object.get(num) {
            Some(Value::Fixed32(bits)) => f32::from_bits(*bits),
            _ => 0.0,
        };
        Some(Self {
            stat: object.get(0).and_then(Value::as_zigzag).unwrap_or(0),
            op: object.get(1).and_then(Value::as_zigzag).unwrap_or(0),
            amount: float(2),
            label: object.get(3).and_then(Value::as_bytes).unwrap_or_default(),
            flags: object
                .get(5)
                .and_then(Value::as_zigzag)
                .and_then(|f| u32::try_from(f).ok())
                .unwrap_or(3),
            depth_factor: float(6),
            depth_mode: object.get(7).and_then(Value::as_zigzag).unwrap_or(0),
            added: float(8),
        })
    }

    /// What it counts at the Delve depth `depth`: f2 × the depth scale + f8, the scale 1 outside
    /// a Delve world and for an f7 other than 1, else `(depth × f6)²` within 1e9 (`FUN_1408f27f0`;
    /// a creature's larger bound for stat 2 is not an own player's).
    fn amount(&self, depth: Option<i64>) -> f32 {
        let scale = match depth.filter(|_| self.depth_mode == 1) {
            Some(depth) => {
                let scale = depth as f32 * self.depth_factor;
                (scale * scale).min(CLAMP)
            }
            None => 1.0,
        };
        self.amount * scale + self.added
    }

    /// Whether the modifier counts in this context (alive-and-stats.md section 3.2, step 3).
    fn applies(&self, context: u32) -> bool {
        if self.flags & 0x8 != 0 && context & 0x8 == 0 {
            return false;
        }
        if self.flags & 0x80 != 0 && context & 0x2 != 0 {
            return false;
        }
        context & self.flags & !0x8 != 0 || ACCOUNT_WIDE.contains(&self.stat)
    }
}

/// Every rule an own player's entity breaks, in the hub; empty when it keeps them.
pub fn check_own_player(entity: &[u8]) -> Vec<Violation> {
    let mut out = Vec::new();
    let mut fail = |rule, detail: String| out.push(Violation { rule, detail });
    let Ok(entity) = binfab::parse_entity(entity) else {
        fail("entity", "the entity framing does not parse".into());
        return out;
    };
    let doc = |wire| {
        entity
            .component(wire)
            .map(binfab::parse_sections)
            .filter(binfab::Document::is_complete)
    };
    // Stats and health.
    let stats = entity
        .component(0x0e)
        .and_then(|body| computed_stats(body, HUB_CONTEXT, None));
    let Some(stats) = stats else {
        fail(
            "stats",
            "0x0E is missing, does not parse or has no base array: every stat is 0".into(),
        );
        return out;
    };
    if doc(0x0e).is_some_and(|d| {
        d.root()
            .and_then(|r| r.get(3))
            .is_some_and(|v| !matches!(v, Value::Map { entries, .. } if entries.is_empty()))
    }) {
        fail("providers", "0x0E f3 holds stat providers".into());
    }
    let max_health = stats[MAX_HEALTH].trunc() as i64;
    if max_health < 1 {
        fail(
            "alive",
            format!(
                "the client computes MaxHealth below 1 (sign {})",
                sign(stats[MAX_HEALTH])
            ),
        );
    }
    let health = doc(0x02);
    let root = health.as_ref().and_then(binfab::Document::root);
    match root.and_then(|r| r.get(22)) {
        None => {}
        Some(Value::Fixed64(bits)) => {
            let current = f64::from_bits(*bits);
            let fits = current.is_finite() && current > 0.0 && current <= max_health as f64;
            if !fits {
                fail(
                    "alive",
                    "0x02 f22 is not finite in (0, MaxHealth]: the player is dead".into(),
                );
            }
        }
        Some(_) => fail(
            "alive",
            "0x02 f22 is not eight bytes: the client does not read it".into(),
        ),
    }
    if let Some(Value::Fixed32(bits)) = root.and_then(|r| r.get(5))
        && f32::from_bits(*bits) > stats[MAX_ENERGY]
    {
        fail("energy", "0x02 f5 is above MaxEnergy".into());
    }
    if stats[MAX_ENERGY] <= 0.0 {
        fail(
            "energy",
            "the client computes MaxEnergy at 0 or below".into(),
        );
    }
    // The class shown on the HUD.
    match doc(0x14).as_ref().and_then(binfab::Document::root) {
        None => fail("level", "0x14 is missing or does not parse".into()),
        Some(class) => {
            let active = class
                .get(2)
                .and_then(Value::as_zigzag)
                .and_then(|a| usize::try_from(a).ok())
                .filter(|a| *a < CLASS_COUNT);
            let entry = |num| active.and_then(|a| class.items(num)?.get(a)?.as_zigzag());
            if entry(0).is_none_or(|level| level < 1) {
                fail(
                    "level",
                    "the active class's level (0x14 f0) is below 1".into(),
                );
            }
            if entry(4) != Some(1) {
                fail(
                    "level",
                    "the active class is not marked owned (0x14 f4)".into(),
                );
            }
        }
    }
    // The body.
    match doc(0x50).as_ref().and_then(binfab::Document::root) {
        Some(rig) => {
            if rig.str(0).is_none_or(str::is_empty) {
                fail("body", "0x50 has no skeleton".into());
            }
            if !matches!(rig.get(1), Some(Value::Map { entries, .. }) if !entries.is_empty()) {
                fail("body", "0x50 has no parts".into());
            }
        }
        None => fail("body", "0x50 is missing or does not parse".into()),
    }
    // The key bindings.
    let bindings: Option<Vec<i64>> = doc(0x84).as_ref().and_then(|d| {
        d.root()?
            .items(0)?
            .iter()
            .map(Value::as_zigzag)
            .collect::<Option<Vec<_>>>()
    });
    let bar_doc = doc(0x194);
    let bar = bar_doc
        .as_ref()
        .and_then(binfab::Document::root)
        .and_then(|r| r.items(0));
    match bindings {
        Some(bindings) if bindings.len() == SLOT_TYPES => {
            for (slot_type, what) in NEEDED_BINDINGS {
                let global = bindings[slot_type];
                let filled = BAR_GLOBAL.contains(&global)
                    && usize::try_from(global - BAR_GLOBAL.start)
                        .ok()
                        .and_then(|i| bar?.get(i))
                        .is_some_and(slot_is_filled);
                if !filled {
                    fail(
                        "bindings",
                        format!("slot type {slot_type} ({what}) is not bound to a filled bar slot"),
                    );
                }
            }
        }
        Some(bindings) => fail(
            "bindings",
            format!("0x84 f0 has {} entries, not {SLOT_TYPES}", bindings.len()),
        ),
        None => fail("bindings", "0x84 f0 is missing or does not parse".into()),
    }
    let animation = doc(0x52);
    if animation
        .as_ref()
        .and_then(binfab::Document::root)
        .and_then(|r| r.str(0))
        .is_none_or(str::is_empty)
    {
        fail("animation", "0x52 has no animation set".into());
    }
    out
}

/// Whether an inventory slot object holds an item: its field 0 a pointer that is not null.
fn slot_is_filled(slot: &Value<'_>) -> bool {
    let object = match slot {
        Value::Object(object) => Some(object),
        Value::Sections(sections) => sections.first(),
        _ => None,
    };
    matches!(
        object.and_then(|object| object.get(0)),
        Some(Value::Pointer(
            binfab::Pointer::Entity(_) | binfab::Pointer::Other(_)
        ))
    )
}

fn sign(value: f32) -> &'static str {
    if value.is_nan() {
        "NaN"
    } else if value > 0.0 {
        "+"
    } else if value == 0.0 {
        "0"
    } else {
        "-"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Body, EntityBuilder, Obj, Val};

    fn stats(base_health: f32, modifiers: Vec<(u64, Obj)>) -> Body {
        let mut base = vec![Val::F32(0.0); STATS];
        base[MAX_HEALTH] = Val::F32(base_health);
        base[MAX_ENERGY] = Val::F32(100.0);
        let mut body = Body::new(0x0e).unwrap();
        body.set(0, Val::List(base)).unwrap();
        if !modifiers.is_empty() {
            body.set(
                1,
                Val::Map(
                    modifiers
                        .into_iter()
                        .map(|(k, o)| (k, Val::Obj(o)))
                        .collect(),
                ),
            )
            .unwrap();
        }
        body
    }

    fn modifier(stat: i64, op: i64, amount: f32) -> Obj {
        Obj::new()
            .with(0, Val::Int(stat))
            .with(1, Val::Int(op))
            .with(2, Val::F32(amount))
    }

    #[test]
    fn the_recompute_follows_the_client() {
        let max =
            |body: &Body| computed_stats(&body.encode(), HUB_CONTEXT, None).unwrap()[MAX_HEALTH];
        assert_eq!(max(&stats(1000.0, Vec::new())), 1000.0);
        // (base + Add) × Multiply × (1 + ΣMultiplySum)
        let mods = vec![
            (0, modifier(2, 1, 500.0)),
            (1, modifier(2, 4, 2.0)),
            (2, modifier(2, 0, 0.5)),
        ];
        assert_eq!(max(&stats(1000.0, mods)), 4500.0);
        // A Set wins after the floor and ceiling; a Maximum caps.
        assert_eq!(max(&stats(1000.0, vec![(0, modifier(2, 2, 10.0))])), 10.0);
        assert_eq!(max(&stats(1000.0, vec![(0, modifier(2, 6, 300.0))])), 300.0);
        // A modifier whose flags miss the hub's bit does not count.
        let off = modifier(2, 1, 500.0).with(5, Val::Int(2));
        assert_eq!(max(&stats(1000.0, vec![(0, off)])), 1000.0);
        // Nullify drops the others with its stat and label.
        let labelled = |op, amount| modifier(2, op, amount).with(3, Val::Str("zq".into()));
        assert_eq!(
            max(&stats(
                1000.0,
                vec![(0, labelled(1, 500.0)), (1, labelled(3, 0.0))]
            )),
            1000.0
        );
        // Under Pressure's HealthRegen, f2 −1 × (depth × 4)² + 404,500 at f7 1, in a Delve world:
        // 244,500 at depth 100, −5,100 at 160; outside one, f2 + f8.
        let pressure = modifier(4, 1, -1.0)
            .with(6, Val::F32(4.0))
            .with(7, Val::Int(1))
            .with(8, Val::F32(404_500.0));
        let regen = |depth| {
            let body = stats(1000.0, vec![(0, pressure.clone())]).encode();
            computed_stats(&body, HUB_CONTEXT, depth).unwrap()[4]
        };
        assert_eq!(
            [regen(Some(100)), regen(Some(160)), regen(None)],
            [244_500.0, -5_100.0, 404_499.0]
        );
    }

    fn player(health: Option<f64>, stats_body: &Body) -> Vec<u8> {
        let mut hp = Body::new(0x02).unwrap();
        if let Some(h) = health {
            hp.set(22, Val::F64(h)).unwrap();
        }
        let mut class = Body::new(0x14).unwrap();
        let mut levels = vec![Val::Int(0); CLASS_COUNT];
        levels[3] = Val::Int(1);
        class.set(0, Val::List(levels.clone())).unwrap();
        class.set(2, Val::Int(3)).unwrap();
        class.set(4, Val::List(levels)).unwrap();
        let mut rig = Body::new(0x50).unwrap();
        rig.set(0, Val::Str("zq.skeleton.gr2".into())).unwrap();
        rig.set(
            1,
            Val::Map(vec![(
                0,
                Val::Obj(Obj::new().with(0, Val::Str("zq".into()))),
            )]),
        )
        .unwrap();
        let mut anim = Body::new(0x52).unwrap();
        anim.set(0, Val::Str("zq.gsf".into())).unwrap();
        let mut bar = Body::new(0x194).unwrap();
        let ability = |path: &str, id| {
            Val::Obj(
                Obj::new()
                    .with(0, Val::prefab(path, id))
                    .with(1, Val::Int(1)),
            )
        };
        bar.set(
            0,
            Val::List(vec![
                ability("abilities/zq/basic", 5),
                ability("abilities/jump/multi", 6),
            ]),
        )
        .unwrap();
        let mut bindings = vec![Val::Int(-1); SLOT_TYPES];
        bindings[17] = Val::Int(400);
        bindings[40] = Val::Int(401);
        let mut equipment = Body::new(0x84).unwrap();
        equipment.set(0, Val::List(bindings)).unwrap();
        let mut entity = EntityBuilder::new(0, 1);
        entity
            .push(&hp)
            .push(stats_body)
            .push(&class)
            .push(&rig)
            .push(&anim)
            .push(&bar)
            .push(&equipment);
        entity.assemble()
    }

    #[test]
    fn a_live_player_keeps_every_rule() {
        let good = player(Some(1000.0), &stats(1000.0, Vec::new()));
        assert_eq!(check_own_player(&good), []);
        // Left out, f22 becomes MaxHealth at entry.
        assert_eq!(
            check_own_player(&player(None, &stats(1000.0, Vec::new()))),
            []
        );
    }

    #[test]
    fn a_dead_player_is_caught() {
        let rules = |entity: &[u8]| -> Vec<&str> {
            check_own_player(entity).iter().map(|v| v.rule).collect()
        };
        // The scrubbed template's case: no base, so MaxHealth 0.
        let mut empty = Body::new(0x0e).unwrap();
        empty.set(0, Val::List(Vec::new())).unwrap();
        assert!(rules(&player(Some(500.0), &empty)).contains(&"alive"));
        // Health 0, above the maximum, or NaN.
        let ok = stats(1000.0, Vec::new());
        for bad in [0.0, 2000.0, f64::NAN] {
            assert_eq!(rules(&player(Some(bad), &ok)), ["alive"], "{bad}");
        }
        // The generic profile's binding table: the jump pointing past the bar's filled slots.
        let entity = player(Some(1000.0), &ok);
        let parsed = binfab::parse_entity(&entity).unwrap();
        let mut bindings = vec![Val::Int(-1); SLOT_TYPES];
        bindings[17] = Val::Int(400);
        bindings[40] = Val::Int(417);
        let mut equipment = Body::new(0x84).unwrap();
        equipment.set(0, Val::List(bindings)).unwrap();
        let mut rebuilt = EntityBuilder::new(0, 1);
        for (wire, body) in &parsed.components {
            if *wire == 0x84 {
                rebuilt.push(&equipment);
            } else {
                rebuilt.push_raw(*wire, body.to_vec());
            }
        }
        assert_eq!(rules(&rebuilt.assemble()), ["bindings"]);
        // A Maximum of 0.5 on MaxHealth.
        let capped = stats(1000.0, vec![(0, modifier(2, 6, 0.5))]);
        assert!(rules(&player(None, &capped)).contains(&"alive"));
    }
}
