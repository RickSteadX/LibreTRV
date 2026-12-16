//! A player's containers on the wire: their bodies in the own entity and the deltas of their
//! changes (docs/research/gear-inventory.md sections 2 and 3.1).
//!
//! | What | Form | Basis |
//! |---|---|---|
//! | a container in the own entity | field 0 a vector of as many slots as the container has, each `{f0: the item, f1: its count}`, an empty one `{f0: 00, f1: 0}`; field 1, the owner's access, only when the container is closed to it | OBSERVED forms and sizes (section 2.1); FACT that the client resizes a container to the vector's count, so one sent empty has no slot |
//! | an item in a slot | the pointer form the client builds from its own prefab, `00 path id` ([`Val::prefab_with`]), with the item's own values as overrides: every item's Loot Collector lock (0x62 field 22, its player's choice, else its default, `libretrv_world::deconstruct::lock_default`), field 14 where trvd's trade rule differs from the prefab's (`libretrv_world::trade::flag_override`: true for the materials tab and the chance boxes, false for equippable gear), a rolled piece's rarity (0x62 field 9), trvd's tag of an Uncommon or better piece (0xD4 field 1, `libretrv_world::gear::server_tag`), secondary stats, level and rolls (0x100 fields 3, 6 at 5, 7 and 8, each roll's stat, operation, boosts, 0-star and 5-star values and field 4 on the leading ones; fields 1, 9 and 10 when the piece has its own), stats (0x82 field 1) and look (0x1BA field 0's blueprint, name, description and type, 0x4A field 0, 0x62 fields 1 and 5); a gem's tier, level and rolls (0x2D2 fields 0, 4 and 5, each roll's stat, amount, operation, low and high, fractions and steps, and fractions' count), stats, once a level-up failed, karma (0x2A4), and once it went up a tier, its rarity (0x62 field 9); a caught fish's weight, size class and version (0x26E fields 0, 1 and 2); a module's or geode companion's unlocked upgrades (0x370 field 1, the whole list) | FACT the pointer reader `FUN_140762660`, 0x26E's visitor `0x1408f0d70`; the official server sent whole entities (OBSERVED, with field 22 on every own bag item and the tag on 10 of 10 Uncommon and Legendary pieces), and trvd's prefab form OBSERVED to work on the real client for the bar, the weapon and the blocks |
//! | an adventure crystal's offer | 0x336 s1.0 the adventure its use gives (`libretrv_world::adventures::item_offer`), which the client's prompt needs | FACT `FUN_1405f5da0`; the form ours |
//! | a decaying item's statuses | 0x3B0 field 6 over the prefab's, one `ItemDecayStatus {f0: elapsed, f1: stamp in Unix ms, f2: kind}` per rule, from which the client's tooltip counts the time left | FACT |
//! | an item no install prefab holds ([`ItemDef::whole`], a generated ring), and a piece with its own look (a dropped, crafted or vault piece, which trvd rolls over a loot prefab of its type) | the whole entity, kind 0x36 ([`whole_item`]): 0x00 an empty path, 0x4A its look's blueprint (a style's over a class piece), 0x62 its names, category, stacking, rarity (fields 9 and 17), item type, lock and trade flag (field 14), 0x82 its slot type and stats, 0x100 its level offset, secondaries, 6 at 5, level, rolls, effects and aura, 0xD4 trvd's tag, 0x1BA a held piece's look it was made with (`{0: blueprint, 1: name, 2: description, 3: appearance type}`), else empty, every other field at the client's default; so the client draws, lists and collects the look and never the prefab | OBSERVED (S1: 12 of 12 official rings, whose other fields held the defaults, 0x1BA empty; aw and na: 163 of 163 dropped pieces' cubes whole with an empty path, in this order of components, 0x1BA empty on the 148 that were no piñata's; na: the bag's updates of looted pieces carried the look again in 0x1BA, 58 times) |
//! | the gem inventory | field 0 a map from each of the 18 class numbers to `{f0: its 12 slots}` | OBSERVED (the s1b own entity's 0x2D8) |
//! | the Deleted list | section 0 its slots; section 1 a timepoint and a `DeletedMetaData` (when, and why: reason 2 for a trash, 1 for a Loot Collector's collect) for each slot, in a change those of the changed slots | the schema's classes; OBSERVED that the official list carried the second section |
//! | a gem slot's change | a delta of field 0's map: each changed class's entry patched in place (op 2), its `{f0}` the 12 slots' sparse form with the changed slots alone (`Val::Elements`), the map's count 18 | OBSERVED that an upgrade patched one class's entry in place (gear-items.md section 5.3); FACT the sparse form, which keeps the other slots' entities (encoding.md section 3.1) |
//! | the Loot Collector's records (0x214 field 0) | a map by key of `DeconstructRecord {0: the item, 1: count, 2: timepoint in Unix ms, 3: [{0: material, 1: count per unit}], 4: [] and 5: false whole only, 6: station kind}`; a change inserts (op 1) and removes (op 3) entries, the map's count the records held after it, last in the update | OBSERVED forms, 22 of 22 adds; the removal INFERRED from 0x1BC's |
//! | the quick slots in the own entity | 0x5E fields 2, 3 and 7, each mode's global slots (−1 for none); the PvP mode, which has none, left out | OBSERVED: fields 2 and 3 in the s1b own entity; FACT the sizes 2, 8, 0 and 3 (inventory section 2.6) |
//! | a change | a delta of field 0 with the container's size and only the changed slots: a slot that kept its entity `{f1: count}`, one whose item's values changed in place (an upgrade) `{f0: 01 00 [the item's own values]}` with no count, one that holds another entity `{f0: the item, f1: count}`, an emptied one `{f0: 00, f1: 0}`; a quick slot that followed a moved stack as a delta of its element of 0x5E | OBSERVED (sections 2.6 and 3.1; the in-place form S1's gem upgrade, gear-items.md section 5.3, INFERRED the same for gear); FACT that a delta element is read into the element the client holds, so the entity of a slot left out of it stays |

use std::collections::BTreeMap;

use libretrv_content::tables::{
    Appearance, DECAY_COMPONENT, FISH_CATCH_COMPONENT, ItemCatalog, ItemDef, RELIQUARY_COMPONENT,
    UPGRADABLE_COMPONENT,
};
use libretrv_entity::{Body, BuildError, Delta, EmbeddedEntity, Obj, UpdateBuilder, Val};
use libretrv_store::Wallet;
use libretrv_world::EntityId;
use libretrv_world::deconstruct::{DeconstructRecord, RecordChange};
use libretrv_world::inventory::{
    CLASS_COUNT, Container, ContainerKind, DecayStatus, GEM_SLOTS, GearData, GemData,
    InventoryChange, InventoryUpdate, Item, ItemData, QuickSlotChange, QuickSlotMode, QuickSlots,
    Slot, gem_slot,
};
use libretrv_world::item_limits::Expansions;
use libretrv_world::lootbox::Karma;

use super::entities::entity_update;
use super::store::wallet_body;
use libretrv_codec::{Message, RawMessage};

/// The component wire id of a container: twice its registry index (FACT, the component
/// registry; docs/research/gear-inventory.md section 2.1).
#[must_use]
pub fn container_wire(kind: ContainerKind) -> u64 {
    u64::from(kind.index()) * 2
}

/// The quick slots' component, 0x5E, and the field of each mode's array (FACT, component 0x5E:
/// mode 0 field 2, 1 field 3, 2 field 5, 3 field 7).
const QUICK_SLOTS: u64 = 0x5e;

fn quick_slot_field(mode: QuickSlotMode) -> u64 {
    match mode {
        QuickSlotMode::Adventure => 2,
        QuickSlotMode::Build => 3,
        QuickSlotMode::Pvp => 5,
        QuickSlotMode::Discovery => 7,
    }
}

/// An empty slot, `{f0: 00, f1: 0}` (OBSERVED).
#[must_use]
pub fn empty_slot() -> Val {
    Val::Obj(Obj::new().with(0, Val::Null).with(1, Val::Int(0)))
}

/// A filled slot: `{f0: the item, f1: count}`, the item's prefab read in `items` and `extra`, a
/// style its class put over it (`crate::world::content` gives them), shown over its own look.
fn slot_value_with(
    slot: &Slot,
    extra: Option<&Restyle>,
    items: &ItemCatalog,
) -> Result<Val, BuildError> {
    Ok(Val::Obj(
        Obj::new()
            .with(0, item_pointer(&slot.item, extra, items)?)
            .with(1, Val::Int(i64::from(slot.count))),
    ))
}

/// The item, whole or as the client builds it from its prefab with the item's own values over it
/// (module docs), showing `extra` over its own look; a timed-loot slot's too (`host::timed_loot`).
pub(crate) fn item_pointer(
    item: &Item,
    extra: Option<&Restyle>,
    items: &ItemCatalog,
) -> Result<Val, BuildError> {
    let id = i64::try_from(item.id.0).unwrap_or(i64::MAX);
    if let Some(def) = items
        .get(&item.prefab)
        .filter(|def| goes_whole(def, &item.data))
    {
        // Held, a piece carries the look it was made with in 0x1BA (module docs).
        let made_with = item.data.look().filter(|_| !def.whole);
        let whole = whole_item(id, &item.data, item.locked, def, (extra, made_with))?;
        return Ok(Val::Entity(whole));
    }
    let mut overrides = item_overrides(&item.data, item.locked, items.get(&item.prefab))?;
    if !item.decay.is_empty() {
        let status = |status: &DecayStatus| {
            Val::Obj(
                Obj::new()
                    .with(0, Val::F32(status.elapsed))
                    .with(1, Val::I64(status.stamp))
                    .with(2, Val::Int(status.kind)),
            )
        };
        let mut decay = Delta::new(DECAY_COMPONENT)?;
        decay.set(6, Val::List(item.decay.iter().map(status).collect()))?;
        overrides.push((DECAY_COMPONENT, decay.encode()));
    }
    // An adventure crystal shows its offer, which the client's use asks for (FACT
    // `FUN_1405f5da0`: no prompt while 0x336 s1.0 is empty).
    let def = items.get(&item.prefab);
    let offer =
        def.and_then(|def| libretrv_world::adventures::item_offer(def.adventure.as_ref()?, id));
    if let Some(offer) = offer {
        overrides.push((super::objectives::SOURCE_COMPONENT, offer_body(offer)?));
    }
    if let Some(extra) = extra {
        overrides.extend(extra.components()?);
    }
    Ok(Val::prefab_with(&item.prefab, id, overrides))
}

/// Whether the item of `def` holding `data` goes whole rather than over its prefab (module docs):
/// one no install prefab holds, or a piece with its own look, which is the item to its player.
#[must_use]
pub(crate) fn goes_whole(def: &ItemDef, data: &ItemData) -> bool {
    def.whole || data.look().is_some()
}

/// 0x336 over an item's prefab with s1.0 its `offer`.
fn offer_body(offer: &str) -> Result<Vec<u8>, BuildError> {
    let mut source = Delta::new(super::objectives::SOURCE_COMPONENT)?;
    source.set_in(1, 0, Val::Str(offer.to_owned()))?;
    Ok(source.encode())
}

/// The components of `data` the client reads over the prefab `def` (module docs): every item's
/// lock, its player's choice or its default, then a piece's or a gem's own values.
///
/// # Errors
///
/// [`BuildError`] when an override does not fit its component, a bug here.
pub(crate) fn item_overrides(
    data: &ItemData,
    locked: Option<bool>,
    def: Option<&ItemDef>,
) -> Result<Vec<(u64, Vec<u8>)>, BuildError> {
    let mut identity = Delta::new(0x62)?;
    let locked = locked.unwrap_or_else(|| libretrv_world::deconstruct::lock_default(def, data));
    identity.set(DECONSTRUCT_LOCK, Val::Int(i64::from(locked)))?;
    if let Some(flag) = def.and_then(libretrv_world::trade::flag_override) {
        identity.set(TRADABLE, Val::Bool(flag))?;
    }
    match data {
        ItemData::Plain => Ok(vec![(0x62, identity.encode())]),
        ItemData::Gear(gear) => {
            let tag = def.and_then(|def| libretrv_world::gear::server_tag(def, data));
            gear_overrides(gear, identity, tag)
        }
        ItemData::Gem(gem) => {
            if let Some(rarity) = gem.rarity {
                identity.set(9, Val::Int(rarity))?;
            }
            let mut out = vec![(0x62, identity.encode())];
            out.extend(gem_overrides(gem)?);
            Ok(out)
        }
        ItemData::Fish(fish) => {
            let mut catch = Delta::new(FISH_CATCH_COMPONENT)?;
            catch
                .set(0, Val::Int(i64::from(fish.weight)))?
                .set(1, Val::Int(i64::from(fish.size)))?
                .set(2, Val::Int(i64::from(fish.version)))?;
            Ok(vec![
                (0x62, identity.encode()),
                (FISH_CATCH_COMPONENT, catch.encode()),
            ])
        }
        ItemData::Reliquary(reliquary) => {
            // Its charge, 0x386 section 1 field 1 (FACT; OBSERVED gap-1-10 §2).
            let mut charge = Delta::new(RELIQUARY_COMPONENT)?;
            charge.set_in(1, 1, Val::Int(i64::from(reliquary.charge)))?;
            Ok(vec![
                (0x62, identity.encode()),
                (RELIQUARY_COMPONENT, charge.encode()),
            ])
        }
        ItemData::Upgraded(upgrades) => {
            let mut unlocked = Delta::new(UPGRADABLE_COMPONENT)?;
            let nodes = upgrades.nodes.iter().map(|node| Val::Str(node.clone()));
            unlocked.set(1, Val::List(nodes.collect()))?;
            Ok(vec![
                (0x62, identity.encode()),
                (UPGRADABLE_COMPONENT, unlocked.encode()),
            ])
        }
    }
}

/// The item of `def` that goes whole ([`goes_whole`]) under `id` with `data` and its player's
/// lock `locked`, else its default, showing `shown`, else its own look, with `made_with` in 0x1BA
/// (module docs).
///
/// # Errors
///
/// [`BuildError`] when a value does not fit its component, a bug here.
pub(crate) fn whole_item(
    id: i64,
    data: &ItemData,
    locked: Option<bool>,
    def: &ItemDef,
    (shown, made_with): (Option<&Restyle>, Option<&Appearance>),
) -> Result<EmbeddedEntity, BuildError> {
    let gear = match data {
        ItemData::Gear(gear) => Some(gear),
        _ => None,
    };
    let look = data.look();
    let (name, description, blueprint) = match (shown, look) {
        (Some(shown), _) => (
            &shown.name_key[..],
            &shown.description_key[..],
            &shown.blueprint[..],
        ),
        (None, Some(look)) => (
            &look.name_key[..],
            &look.description_key[..],
            &look.blueprint[..],
        ),
        (None, None) => (&def.name_key[..], "", ""),
    };
    let rarity = data.rarity().unwrap_or(def.rarity);
    // Its rarity before Magic Find, else its own (OBSERVED DW, f17 below f9 on the 3 raised
    // pieces, equal on the 21 others; water/gap-2-9 §7).
    let drawn = data.base_rarity().unwrap_or(rarity);
    let locked =
        locked.unwrap_or_else(|| libretrv_world::deconstruct::lock_default(Some(def), data));
    let text = |text: &str| Val::Str(text.to_owned());
    let mut model = Body::new(0x4a)?;
    model.set(0, text(blueprint))?;
    let mut identity = Body::new(0x62)?;
    let fields = [
        (1, text(name)),
        (2, text(&def.category)),
        (5, text(description)),
        (8, Val::Bool(def.stackable)),
        (9, Val::Int(rarity)),
        (10, Val::Int(def.item_type)),
        (17, Val::Int(drawn)),
        (DECONSTRUCT_LOCK, Val::Int(i64::from(locked))),
        (TRADABLE, Val::Bool(libretrv_world::trade::trade_flag(def))),
    ];
    for (field, value) in fields {
        identity.set(field, value)?;
    }
    let mut equip = Body::new(0x82)?;
    let slot_type = def.equip.as_ref().map_or(-1, |equip| equip.slot_type);
    equip.set(0, Val::Int(slot_type))?;
    let mut rolls = Body::new(0x100)?;
    rolls.set(6, Val::Int(5))?;
    let mut bodies = vec![model, identity];
    if let Some(gear) = gear {
        equip.set(1, Val::List(gear.stats.iter().map(modifier).collect()))?;
        if let Some(offset) = gear.level_requirement {
            rolls.set(1, Val::Int(offset))?;
        }
        rolls.set(3, Val::Int(gear.secondaries))?;
        rolls
            .set(7, Val::Int(gear.level))?
            .set(8, rolls_list(gear))?;
        for (field, text) in [(9, &gear.effects), (10, &gear.aura)] {
            if let Some(text) = text {
                rolls.set(field, Val::Str(text.clone()))?;
            }
        }
    }
    bodies.extend([equip, rolls]);
    if let Some(tag) = libretrv_world::gear::server_tag(def, data) {
        let mut tags = Body::new(0xd4)?;
        tags.set(1, Val::List(vec![Val::Str(tag.to_owned())]))?;
        bodies.push(tags);
    }
    let mut appearance = Body::new(0x1ba)?;
    if let Some(look) = made_with {
        appearance.set(0, appearance_of(look))?;
    }
    bodies.push(appearance);
    let bodies = bodies.iter().map(|body| (body.wire(), body.encode()));
    let components = std::iter::once((0x00, super::loot::pathless_core())).chain(bodies);
    Ok(EmbeddedEntity {
        kind: def.kind,
        id,
        components: components.collect(),
    })
}

/// The `WORLD_LOCALIZED_NOTICE`s that give LibreTRV's own items their names and descriptions on
/// the client, one per locale and key of their prefabs' own keys in `items`
/// (`libretrv_world::custom_items`), sent at every world entry ahead of the own line. The client
/// takes those of its own locale into its string table (FACT `FUN_1407f74d0`) and ignores the
/// others.
#[must_use]
pub fn custom_item_notices(items: &ItemCatalog) -> Vec<RawMessage> {
    let custom = libretrv_world::custom_items::CustomItems::builtin();
    let notice = |(locale, key, text)| localized_notice(locale, key, text);
    custom.notices(items).map(notice).collect()
}

/// `WORLD_LOCALIZED_NOTICE {locale, key, text}`: the client takes `text` into its string table as
/// `key` when `locale` is its own (FACT `FUN_1407f74d0`), as [`custom_item_notices`]' and the
/// rested pool's texts (`libretrv_world::rested`).
#[must_use]
pub fn localized_notice(locale: &str, key: &str, text: &str) -> RawMessage {
    super::wire::WorldLocalizedNotice {
        locale: locale.to_owned(),
        key: key.to_owned(),
        text: text.to_owned(),
        unknown_fields: Vec::new(),
    }
    .to_raw()
}

/// The item's Loot Collector lock, 0x62 field 22 (FACT: the getter `FUN_140768f60`; a value the
/// client resolves itself it sends back as `SetDeconstructLocked`, `FUN_140769280`).
const DECONSTRUCT_LOCK: u64 = 22;

/// Whether the item may trade and list, 0x62 field 14, which the client's tests read from the item
/// (FACT `FUN_1407682e0` at +0x218): trvd's rule over the prefab's where they differ, and always in a
/// whole item, whose default is true (`libretrv_world::trade::trade_flag`).
const TRADABLE: u64 = 14;

/// The looks shown over some slots' items, by local slot: a style's over a class inventory piece
/// (`crate::world::content`'s look of gear).
pub type SlotOverrides = BTreeMap<usize, Restyle>;

/// An item's look as its components write it: 0x62 fields 1 and 5 and 0x4A field 0 (FACT,
/// `FUN_1406cca10` rewrites them for a style).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restyle {
    /// 0x4A field 0.
    pub blueprint: String,
    /// 0x62 field 1.
    pub name_key: String,
    /// 0x62 field 5.
    pub description_key: String,
}

impl Restyle {
    /// The item's components carrying it, as overrides or an in-place change: 0x4A, then 0x62
    /// (OBSERVED order in the official own update of a style).
    ///
    /// # Errors
    ///
    /// [`BuildError`] when a body does not fit its component, a bug here.
    pub fn components(&self) -> Result<Vec<(u64, Vec<u8>)>, BuildError> {
        let mut model = Body::new(0x4a)?;
        model.set(0, Val::Str(self.blueprint.clone()))?;
        let mut identity = Body::new(0x62)?;
        identity.set(1, Val::Str(self.name_key.clone()))?;
        identity.set(5, Val::Str(self.description_key.clone()))?;
        Ok(vec![(0x4a, model.encode()), (0x62, identity.encode())])
    }
}

/// A `ModData` object of `modifier` (its fields as the install's records hold them).
fn modifier(modifier: &libretrv_content::tables::Modifier) -> Val {
    Val::Obj(super::stats::modifier_obj(modifier))
}

/// The 0x82 override of an item's own stats.
fn stats_override(stats: &[libretrv_content::tables::Modifier]) -> Result<Delta, BuildError> {
    let mut equip = Delta::new(0x82)?;
    equip.set(1, Val::List(stats.iter().map(modifier).collect()))?;
    Ok(equip)
}

/// A rolled piece's rolls, 0x100 field 8: each roll's stat, operation, boosts, 0-star and 5-star
/// values, and field 4 on the leading ones (module docs).
fn rolls_list(gear: &GearData) -> Val {
    let leading = gear.leading();
    let roll = |(at, roll): (usize, &libretrv_content::tables::StatRoll)| {
        let info = Obj::new()
            .with(0, Val::Int(roll.stat))
            .with(3, Val::Int(roll.op))
            .with(7, Val::Int(roll.boosts))
            .with(8, Val::F32(roll.value))
            .with(9, Val::F32(roll.top));
        Val::Obj(if at < leading {
            info.with(4, Val::Bool(true))
        } else {
            info
        })
    };
    Val::List(gear.rolls.iter().enumerate().map(roll).collect())
}

/// A look as 0x1BA field 0 writes it, an `EquipmentAppearance`: its blueprint, name and
/// description keys and appearance type.
fn appearance_of(look: &Appearance) -> Val {
    Val::Obj(
        Obj::new()
            .with(0, Val::Str(look.blueprint.clone()))
            .with(1, Val::Str(look.name_key.clone()))
            .with(2, Val::Str(look.description_key.clone()))
            .with(3, Val::Int(look.appearance_type)),
    )
}

/// A rolled piece's overrides over `identity` (module docs), with `tag` in 0xD4 field 1. Its
/// look's tags are left as the prefab has them: `EquipmentAppearance` field 4 is an array of an
/// element type the schema does not yet name.
fn gear_overrides(
    gear: &GearData,
    mut identity: Delta,
    tag: Option<&str>,
) -> Result<Vec<(u64, Vec<u8>)>, BuildError> {
    identity.set(9, Val::Int(gear.rarity))?;
    // Its rarity before Magic Find, as a whole item's (`whole_item`).
    identity.set(17, Val::Int(gear.base_rarity.unwrap_or(gear.rarity)))?;
    let mut rolls = Delta::new(0x100)?;
    if let Some(offset) = gear.level_requirement {
        rolls.set(1, Val::Int(offset))?;
    }
    rolls.set(3, Val::Int(gear.secondaries))?;
    // OBSERVED 5 on 775 of 775 official pieces; what it means is UNKNOWN.
    rolls.set(6, Val::Int(5))?;
    rolls.set(7, Val::Int(gear.level))?;
    rolls.set(8, rolls_list(gear))?;
    for (field, text) in [(9, &gear.effects), (10, &gear.aura)] {
        if let Some(text) = text {
            rolls.set(field, Val::Str(text.clone()))?;
        }
    }
    let mut out = Vec::new();
    if let Some(look) = &gear.look {
        identity.set(1, Val::Str(look.name_key.clone()))?;
        identity.set(5, Val::Str(look.description_key.clone()))?;
        let mut model = Delta::new(0x4a)?;
        model.set(0, Val::Str(look.blueprint.clone()))?;
        let mut appearance = Delta::new(0x1ba)?;
        appearance.set(0, appearance_of(look))?;
        out.push((0x4a, model.encode()));
        out.push((0x1ba, appearance.encode()));
    }
    out.insert(0, (0x62, identity.encode()));
    out.push((0x82, stats_override(&gear.stats)?.encode()));
    out.push((0x100, rolls.encode()));
    if let Some(tag) = tag {
        let mut tags = Delta::new(0xd4)?;
        tags.set(1, Val::List(vec![Val::Str(tag.to_owned())]))?;
        out.push((0xd4, tags.encode()));
    }
    Ok(out)
}

/// A rolled gem's overrides (module docs): its tier, level and rolls (0x2D2 fields 0, 4 and 5)
/// and its stats (0x82 field 1). The rolls are what the item's details list (FACT,
/// `FUN_140327a50` reads field 5's entries), one per stat: its `StatRollInfo` with the stat, the
/// amount and the operation (fields 0, 2 and 3; OBSERVED on the real client: the details
/// showed field 2, not 1 or 8 or 9), and for a stat with a roll its low and high (fields 8 and 9),
/// its fractions and steps (the entry's field 1, which the gem's power rank reads,
/// `FUN_1407ddde0`) and its fractions' count (field 5), as on every official gem (OBSERVED); and
/// once it has karma, its 0x2A4 `{0: [{0: "success", 1: karma}]}`, an empty list at 0 (FACT, the
/// getter `FUN_1406ec090`; OBSERVED forms). Field 10 is its Gem
/// Gain, which only its power rank reads (FACT, `FUN_140682bd0`; the authority sets it,
/// `FUN_1406914d0`), always sent so that a patch back to 0 is read too (OBSERVED 0.0 on every
/// official gem; a gem with it set did not crash the client).
fn gem_overrides(gem: &GemData) -> Result<Vec<(u64, Vec<u8>)>, BuildError> {
    let mut data = Delta::new(0x2d2)?;
    data.set(0, Val::Int(gem.tier))?;
    data.set(4, Val::Int(gem.level))?;
    data.set(10, Val::F32(gem.gain))?;
    let rolls = gem
        .stats
        .iter()
        .map(|stat| {
            let roll = gem.roll(stat.stat, stat.op);
            let mut info = Obj::new()
                .with(0, Val::Int(stat.stat))
                .with(2, Val::F32(stat.amount))
                .with(3, Val::Int(stat.op));
            if let Some(roll) = roll {
                info = info
                    .with(8, Val::F32(roll.low))
                    .with(9, Val::F32(roll.high));
            }
            let ups = roll.map_or(&[][..], |roll| roll.ups.as_slice());
            let ups = Val::List(ups.iter().copied().map(Val::F32).collect());
            let mut entry = Obj::new().with(0, Val::Obj(info)).with(1, ups);
            if let Some(roll) = roll {
                entry = entry.with(5, Val::Int(i64::try_from(roll.fractions()).unwrap_or(0)));
            }
            Val::Obj(entry)
        })
        .collect();
    data.set(5, Val::Obj(Obj::new().with(0, Val::List(rolls))))?;
    let mut out = vec![
        (0x2d2, data.encode()),
        (0x82, stats_override(&gem.stats)?.encode()),
    ];
    if let Some(karma) = gem.karma {
        let entry = Obj::new()
            .with(0, Val::Str("success".into()))
            .with(1, Val::Int(karma));
        let mut bar = Delta::new(KARMA)?;
        bar.set(0, Val::List(vec![Val::Obj(entry); usize::from(karma > 0)]))?;
        out.push((KARMA, bar.encode()));
    }
    Ok(out)
}

/// The slots of `container`, each filled or empty, `extra` over the items it names.
fn slots(
    container: &Container,
    extra: &SlotOverrides,
    items: &ItemCatalog,
) -> Result<Vec<Val>, BuildError> {
    container
        .slots()
        .enumerate()
        .map(|(at, slot)| match slot {
            None => Ok(empty_slot()),
            Some(slot) => slot_value_with(slot, extra.get(&at), items),
        })
        .collect()
}

/// The body of `container` in the own entity (module docs), its items' prefabs read in `items`.
///
/// # Errors
///
/// [`BuildError`] when a body does not fit the client's class, a bug here.
pub fn container_body(container: &Container, items: &ItemCatalog) -> Result<Body, BuildError> {
    container_body_with(container, &SlotOverrides::new(), items)
}

/// The slots of `container` as a container's field 0 holds them, each filled or empty (module
/// docs): for a club service's storage, whose component no player holds
/// (`crate::protocol::clubs::club_storage_body`).
///
/// # Errors
///
/// [`BuildError`] when an item does not fit the client's class, a bug here.
pub fn slot_list(container: &Container, items: &ItemCatalog) -> Result<Val, BuildError> {
    Ok(Val::List(slots(container, &SlotOverrides::new(), items)?))
}

/// [`container_body`] with `extra` read over the items of the slots it names.
///
/// # Errors
///
/// [`BuildError`] when a body does not fit the client's class, a bug here.
pub fn container_body_with(
    container: &Container,
    extra: &SlotOverrides,
    items: &ItemCatalog,
) -> Result<Body, BuildError> {
    let kind = container.kind();
    let mut body = Body::new(container_wire(kind))?;
    match kind {
        ContainerKind::Gems => {
            let all = slots(container, extra, items)?;
            let entries = (0..CLASS_COUNT)
                .map(|class| {
                    let first = gem_slot(class, 0).unwrap_or(0);
                    let own: Vec<Val> = all
                        .get(first..first + GEM_SLOTS)
                        .map(<[Val]>::to_vec)
                        .unwrap_or_default();
                    (class as u64, Val::Obj(Obj::new().with(0, Val::List(own))))
                })
                .collect();
            body.set(0, Val::Map(entries))?;
        }
        ContainerKind::Deleted => {
            body.set_in(0, 0, Val::List(slots(container, extra, items)?))?;
            let notes: Vec<(u64, i64)> = (0..container.len())
                .map(|at| {
                    container
                        .trashed(at)
                        .map_or((0, 0), |note| (note.at, note.reason))
                })
                .collect();
            body.set_in(
                1,
                0,
                Val::List(notes.iter().map(|(at, _)| timepoint(*at)).collect()),
            )?;
            body.set_in(
                1,
                1,
                Val::List(
                    notes
                        .iter()
                        .map(|(at, reason)| deleted_note(*at, *reason))
                        .collect(),
                ),
            )?;
        }
        // The ServiceInventory (0x822, and the club chests' 0x1A6) and the Escrow (0xE2) have a
        // field 0 in sections 0 and 1: their slots are section 0's (FACT, their visitors and the
        // schema).
        ContainerKind::Service | ContainerKind::ClubService | ContainerKind::Escrow => {
            body.set_in(0, 0, Val::List(slots(container, extra, items)?))?;
        }
        _ => {
            body.set(0, Val::List(slots(container, extra, items)?))?;
        }
    }
    if !container.is_open() {
        body.set_in(0, 1, Val::Bool(false))?;
    }
    Ok(body)
}

/// A timepoint (`timepoint`, its field 0 seconds since the Unix epoch, or a record's milliseconds).
pub(crate) fn timepoint(at: u64) -> Val {
    Val::Obj(Obj::new().with(0, Val::I64(i64::try_from(at).unwrap_or(i64::MAX))))
}

/// A Deleted list's note (`DeletedMetaData`): when the item came, and why.
fn deleted_note(at: u64, reason: i64) -> Val {
    Val::Obj(Obj::new().with(0, timepoint(at)).with(1, Val::Int(reason)))
}

/// The delta of one container's change (module docs), its items' prefabs read in `items`; always
/// `Some`.
///
/// # Errors
///
/// [`BuildError`] when a delta does not fit the client's class, a bug here.
pub fn container_delta(
    change: &InventoryChange,
    items: &ItemCatalog,
) -> Result<Option<Delta>, BuildError> {
    container_delta_with(change, &SlotOverrides::new(), items)
}

/// [`container_delta`] with `extra` read over the items it places in the slots it names.
///
/// # Errors
///
/// [`BuildError`] when a delta does not fit the client's class, a bug here.
fn container_delta_with(
    change: &InventoryChange,
    extra: &SlotOverrides,
    items: &ItemCatalog,
) -> Result<Option<Delta>, BuildError> {
    let mut delta = Delta::new(container_wire(change.container))?;
    let value_of = |at: &usize, slot: &Option<Slot>| -> Result<Val, BuildError> {
        let extra = extra.get(at);
        Ok(match slot {
            None => empty_slot(),
            Some(slot) if change.patched.contains(at) => {
                let (item, def) = (&slot.item, items.get(&slot.item.prefab));
                let mut changes = item_overrides(&item.data, item.locked, def)?;
                if let Some(extra) = extra {
                    changes.extend(extra.components()?);
                }
                Val::Obj(Obj::new().with(0, Val::Patch { changes }))
            }
            Some(slot) if change.kept.contains(at) => {
                Val::Obj(Obj::new().with(1, Val::Int(i64::from(slot.count))))
            }
            Some(slot) => slot_value_with(slot, extra, items)?,
        })
    };
    if change.container == ContainerKind::Gems {
        // Each class's entry of the map patched in place, its changed slots alone.
        let mut classes: BTreeMap<usize, Vec<(u64, Val)>> = BTreeMap::new();
        for (at, slot) in &change.slots {
            classes
                .entry(at / GEM_SLOTS)
                .or_default()
                .push(((at % GEM_SLOTS) as u64, value_of(at, slot)?));
        }
        for (class, mut items) in classes {
            items.sort_by_key(|(index, _)| *index);
            let entry = Obj::new().with(
                0,
                Val::Elements {
                    count: GEM_SLOTS as u64,
                    items,
                },
            );
            delta.patch_entry(0, class as u64, Val::Obj(entry))?;
        }
        delta.map_count(0, CLASS_COUNT as u64)?;
        return Ok(Some(delta));
    }
    let count = change.size as u64;
    for (at, slot) in &change.slots {
        let value = value_of(at, slot)?;
        delta.set_index_in(0, 0, count, *at as u64, value)?;
        if change.container == ContainerKind::Deleted {
            let (when, reason) = change
                .trashed
                .iter()
                .find(|(noted, _)| noted == at)
                .map_or((0, 0), |(_, note)| (note.at, note.reason));
            delta.set_index_in(1, 0, count, *at as u64, timepoint(when))?;
            delta.set_index_in(1, 1, count, *at as u64, deleted_note(when, reason))?;
        }
    }
    Ok(Some(delta))
}

/// The quick slots' body (0x5E) of the own entity: each mode's global slots (module docs).
///
/// # Errors
///
/// [`BuildError`] when the body does not fit the client's class, a bug here.
pub fn quick_slots_body(quick_slots: &QuickSlots) -> Result<Body, BuildError> {
    let mut body = Body::new(QUICK_SLOTS)?;
    for mode in QuickSlotMode::ALL {
        let slots = quick_slots.of(mode);
        if !slots.is_empty() {
            body.set(
                quick_slot_field(mode),
                Val::List(slots.iter().map(|global| Val::Int(*global)).collect()),
            )?;
        }
    }
    Ok(body)
}

/// The delta of the quick slots that changed, each its mode's element of 0x5E.
fn quick_slots_delta(changes: &[QuickSlotChange]) -> Result<Delta, BuildError> {
    let mut delta = Delta::new(QUICK_SLOTS)?;
    for change in changes {
        delta.set_index(
            quick_slot_field(change.mode),
            change.mode.slot_count() as u64,
            change.index as u64,
            Val::Int(change.global),
        )?;
    }
    Ok(delta)
}

/// `WORLD_ENTITY_UPDATE` of the player `entity` with the deltas of `update`, in container order,
/// then the quick slots; `None` when nothing in it goes on the wire.
///
/// # Errors
///
/// [`BuildError`] when a delta does not fit the client's class, a bug here.
pub fn inventory_update(
    entity: u64,
    update: &InventoryUpdate,
    items: &ItemCatalog,
) -> Result<Option<RawMessage>, BuildError> {
    let mut run = UpdateBuilder::new();
    let any = push_inventory(&mut run, update, items)?;
    Ok(any.then(|| entity_update(entity, &[run.bytes()])))
}

/// `WORLD_ENTITY_UPDATE` of the player `entity` with the deltas of `update` as
/// [`inventory_update`] gives them, then `more` (a cave claim's tome bars and claims, G5); `None`
/// when nothing goes on the wire.
///
/// # Errors
///
/// [`BuildError`] when a delta does not fit the client's class, a bug here.
pub fn inventory_update_with(
    entity: u64,
    update: &InventoryUpdate,
    items: &ItemCatalog,
    more: &[Delta],
) -> Result<Option<RawMessage>, BuildError> {
    let mut run = UpdateBuilder::new();
    let any = push_inventory(&mut run, update, items)?;
    for delta in more {
        run.push_delta(delta);
    }
    Ok((any || !more.is_empty()).then(|| entity_update(entity, &[run.bytes()])))
}

/// `WORLD_ENTITY_UPDATE` of the player `entity` after a store purchase: the deltas of `update` as
/// [`inventory_update`] gives them, then 0xA6 ([`wallet_body`]) with its `pending` entitlements
/// when there are any (`super::store::set_pending`), and any `claims` delta.
///
/// # Errors
///
/// [`BuildError`] when a delta does not fit the client's class, a bug here.
pub fn bought_update(
    entity: u64,
    update: &InventoryUpdate,
    (wallet, pending): (&Wallet, &std::collections::BTreeSet<String>),
    items: &ItemCatalog,
    claims: Option<&Delta>,
) -> Result<RawMessage, BuildError> {
    let mut run = UpdateBuilder::new();
    push_inventory(&mut run, update, items)?;
    let mut store = wallet_body(wallet, &std::collections::BTreeSet::new())?;
    if !pending.is_empty() {
        super::store::set_pending(&mut store, pending)?;
    }
    run.push(&store);
    if let Some(claims) = claims {
        run.push_delta(claims);
    }
    Ok(entity_update(entity, &[run.bytes()]))
}

/// `WORLD_ENTITY_UPDATE` of the player `entity` with the deltas of `update` as
/// [`inventory_update`] gives them, then its Loot Collector records' `changes`, `held` after them
/// (module docs); `None` when nothing goes on the wire.
///
/// # Errors
///
/// [`BuildError`] when a delta does not fit the client's class, a bug here.
pub fn deconstructed_update(
    entity: u64,
    update: &InventoryUpdate,
    changes: &[RecordChange],
    held: usize,
    items: &ItemCatalog,
) -> Result<Option<RawMessage>, BuildError> {
    let mut run = UpdateBuilder::new();
    let any = push_inventory(&mut run, update, items)?;
    if !changes.is_empty() {
        let mut log = Delta::new(DECONSTRUCTED)?;
        for (key, record) in changes {
            match record {
                Some(record) => log.insert_entry(0, *key, record_value(record, false, items)?)?,
                None => log.remove_entry(0, *key)?,
            };
        }
        log.map_count(0, held as u64)?;
        run.push_delta(&log);
    }
    Ok((any || !changes.is_empty()).then(|| entity_update(entity, &[run.bytes()])))
}

/// The own entity's 0x214 holding `records` by key (module docs).
///
/// # Errors
///
/// [`BuildError`] when the body does not fit the client's class, a bug here.
pub fn deconstructed_body(
    records: &[(u64, DeconstructRecord)],
    items: &ItemCatalog,
) -> Result<Body, BuildError> {
    let entries = records
        .iter()
        .map(|(key, record)| Ok::<_, BuildError>((*key, record_value(record, true, items)?)));
    let mut body = Body::new(DECONSTRUCTED)?;
    body.set(0, Val::Map(entries.collect::<Result<_, _>>()?))?;
    Ok(body)
}

/// The own entity's Loot Collector records (FACT, component 0x214).
pub const DECONSTRUCTED: u64 = 0x214;

/// The own entity's karma (FACT, component 0x2A4): f0 `[{0: key, 1: count}]`, a lockbox's key its
/// path, whose count the LOOT BOX window draws (`FUN_1406ec090`; OBSERVED at every login).
pub const KARMA: u64 = 0x2a4;

/// The own entity's carry limit expansions (FACT, index 482): f0, an owner-only string map of
/// the element class 0xA6 f15 holds (FACT, the schema), each item path to `{0: amount}` (INFERRED,
/// that class's form at 0xA6 f15; `libretrv_world::item_limits`).
pub const ITEM_EXPANSIONS: u64 = 0x3c4;

/// 0x3C4 f0 of `expansions` ([`ITEM_EXPANSIONS`]).
fn expansion_entries(expansions: &Expansions) -> Val {
    let element = |amount: u32| Val::Obj(Obj::new().with(0, Val::Int(i64::from(amount))));
    let entries = expansions
        .iter()
        .map(|(path, amount)| (path.clone(), element(*amount)));
    Val::StrMap(entries.collect())
}

/// The own entity's 0x3C4 of its `expansions` ([`ITEM_EXPANSIONS`]).
///
/// # Errors
///
/// [`BuildError`] when the body does not fit the client's class, a bug here.
pub fn item_expansions_body(expansions: &Expansions) -> Result<Body, BuildError> {
    let mut body = Body::new(ITEM_EXPANSIONS)?;
    body.set(0, expansion_entries(expansions))?;
    Ok(body)
}

/// The own entity `own`'s update to its `expansions`: 0x3C4 f0 whole ([`ITEM_EXPANSIONS`]).
///
/// # Errors
///
/// [`BuildError`] when the field does not fit the client's class, a bug here.
pub fn item_expansions_update(own: u64, expansions: &Expansions) -> Result<RawMessage, BuildError> {
    let mut delta = Delta::new(ITEM_EXPANSIONS)?;
    delta.set(0, expansion_entries(expansions))?;
    Ok(super::claims::delta_update(own, &delta))
}

/// The own entity's 0x2A4 of its lockbox `karma` ([`KARMA`]).
///
/// # Errors
///
/// [`BuildError`] when the body does not fit the client's class, a bug here.
pub fn karma_body(karma: &Karma) -> Result<Body, BuildError> {
    let mut body = Body::new(KARMA)?;
    body.set(0, karma_entries(karma))?;
    Ok(body)
}

/// `WORLD_ENTITY_UPDATE` of the player `entity` with the deltas of a lockbox open's `update` as
/// [`inventory_update`] gives them, then, when the open changed it, its `karma`, 0x2A4 f0 whole
/// (ours; the official one patched the entry, OBSERVED); `None` when nothing
/// goes on the wire.
///
/// # Errors
///
/// [`BuildError`] when a delta does not fit the client's class, a bug here.
pub fn lockbox_update(
    entity: u64,
    update: &InventoryUpdate,
    karma: Option<&Karma>,
    items: &ItemCatalog,
) -> Result<Option<RawMessage>, BuildError> {
    let mut run = UpdateBuilder::new();
    let any = push_inventory(&mut run, update, items)?;
    if let Some(karma) = karma {
        let mut bar = Delta::new(KARMA)?;
        bar.set(0, karma_entries(karma))?;
        run.push_delta(&bar);
    }
    Ok((any || karma.is_some()).then(|| entity_update(entity, &[run.bytes()])))
}

/// 0x2A4 f0 of `karma`: an entry `{0: path, 1: count}` per box.
fn karma_entries(karma: &Karma) -> Val {
    let entry = |(path, count): (&String, &i64)| {
        let entry = Obj::new().with(0, Val::Str(path.clone()));
        Val::Obj(entry.with(1, Val::Int(*count)))
    };
    Val::List(karma.iter().map(entry).collect())
}

/// A `DeconstructRecord` (module docs), `whole` in the entity's body.
fn record_value(
    record: &DeconstructRecord,
    whole: bool,
    items: &ItemCatalog,
) -> Result<Val, BuildError> {
    let yields = record.yields.iter().map(|material| {
        let given = Obj::new().with(0, Val::Str(material.prefab.clone()));
        Val::Obj(given.with(1, Val::Int(material.count)))
    });
    let mut value = Obj::new()
        .with(0, item_pointer(&record.item, None, items)?)
        .with(1, Val::Int(i64::from(record.count)))
        .with(2, timepoint(record.at))
        .with(3, Val::List(yields.collect()));
    if whole {
        value = value
            .with(4, Val::List(Vec::new()))
            .with(5, Val::Bool(false));
    }
    Ok(Val::Obj(value.with(6, Val::Int(record.kind))))
}

/// `WORLD_ENTITY_UPDATE` of the player `entity` with the deltas of `update` as
/// [`inventory_update`] gives them, then `last` (a craft's 0x7A, [`super::crafting_update`]).
pub(super) fn inventory_update_then(
    entity: u64,
    update: &InventoryUpdate,
    last: &Delta,
    items: &ItemCatalog,
) -> Result<RawMessage, BuildError> {
    let mut run = UpdateBuilder::new();
    push_inventory(&mut run, update, items)?;
    run.push_delta(last);
    Ok(entity_update(entity, &[run.bytes()]))
}

/// `WORLD_ENTITY_UPDATE` of the player `entity` with its forge window's stored item, the own
/// 0x126 sent whole as the client clears it whole (FACT).
///
/// # Errors
///
/// [`BuildError`] when the item's values do not fit, a bug here.
pub fn stored_item_update(
    entity: u64,
    preview: Option<&(Item, EntityId)>,
    items: &ItemCatalog,
) -> Result<RawMessage, BuildError> {
    let (made, original) = match preview {
        Some((made, original)) => (item_pointer(made, None, items)?, original.0),
        None => (Val::Null, 0),
    };
    let mut stored = Delta::new(STORED_ITEM)?;
    stored.set(0, made)?;
    stored.set(1, Val::I64(i64::try_from(original).unwrap_or(i64::MAX)))?;
    stored.set(2, Val::Int(0))?;
    let mut run = UpdateBuilder::new();
    run.push_delta(&stored);
    Ok(entity_update(entity, &[run.bytes()]))
}

/// The own entity's stored item of the forge windows (FACT, component 0x126).
const STORED_ITEM: u64 = 0x126;

/// Pushes the deltas of `update` onto `run`, in container order, then the quick slots; whether
/// any went.
fn push_inventory(
    run: &mut UpdateBuilder,
    update: &InventoryUpdate,
    items: &ItemCatalog,
) -> Result<bool, BuildError> {
    let mut any = false;
    for change in &update.changes {
        if let Some(delta) = container_delta(change, items)? {
            run.push_delta(&delta);
            any = true;
        }
    }
    if !update.quick_slots.is_empty() {
        run.push_delta(&quick_slots_delta(&update.quick_slots)?);
        any = true;
    }
    Ok(any)
}

/// `WORLD_ENTITY_UPDATE` of the community chest `chest` with the delta of its ServiceInventory's
/// changed slots (0x822); `None` when nothing goes on the wire.
///
/// # Errors
///
/// [`BuildError`] when the delta does not fit the client's class, a bug here.
pub fn chest_update(
    chest: u64,
    change: &InventoryChange,
    items: &ItemCatalog,
) -> Result<Option<RawMessage>, BuildError> {
    Ok(container_delta(change, items)?.map(|delta| {
        let mut run = UpdateBuilder::new();
        run.push_delta(&delta);
        entity_update(chest, &[run.bytes()])
    }))
}

/// `WORLD_ENTITY_UPDATE` of the chest service `service` with `held`, a community chest's slots,
/// as its whole `ServiceInventory` (0x822), what the client's chest window shows.
///
/// # Errors
///
/// [`BuildError`] when the body does not fit the client's class, a bug here.
pub fn service_inventory(
    service: u64,
    held: &Container,
    items: &ItemCatalog,
) -> Result<RawMessage, BuildError> {
    let mut run = UpdateBuilder::new();
    run.push(&container_body(held, items)?);
    Ok(entity_update(service, &[run.bytes()]))
}

/// A placed community chest's spawn, `placed_object_spawn`'s with its ServiceInventory (0x822) whole
/// over the prefab's empty one when it holds anything, so that a player shown it sees its slots.
///
/// # Errors
///
/// [`BuildError`] when the body does not fit the client's class, a bug here.
pub fn chest_spawn(
    entity: u64,
    path: &str,
    cell: [i32; 3],
    rotation: u8,
    held: &Container,
    items: &ItemCatalog,
) -> Result<RawMessage, BuildError> {
    let mut run = UpdateBuilder::new();
    if held.slots().any(|slot| slot.is_some()) {
        run.push(&container_body(held, items)?);
    }
    let more = run.bytes();
    Ok(super::placed_object_spawn_with(
        entity, path, cell, rotation, &more,
    ))
}

/// The equipment component's bindings (0x84 field 0): one per slot type (FACT, the slot type
/// table of 53, `libretrv_content::tables::SLOT_TYPE_COUNT`).
const BINDINGS: u64 = libretrv_content::tables::SLOT_TYPE_COUNT as u64;

/// What an equip changes of its player's look besides its containers (`crate::world::content`'s
/// look of gear, docs/research/gear-items.md section 3.4): the rig's delta (0x50), the face's
/// element of the hide flags (0x84 field 2: 8 under a helmet, else 0) and the head's delta (0xDC).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LookDelta {
    /// The rig's delta, or `None` for no change.
    pub rig: Option<Vec<u8>>,
    /// The face's hide flags, or `None` for no change.
    pub face_hide: Option<i64>,
    /// The head's delta, or `None` for no change.
    pub head: Option<Vec<u8>>,
}

/// The equipment slot type of the face, whose element of 0x84 field 2 a helmet sets (FACT,
/// `FUN_1407c3fb0`).
const FACE_SLOT: u64 = 5;

/// The `WORLD_ENTITY_UPDATE` of the player `entity` that an equip or another change of its active
/// class's gear makes: the changed containers' slots, the rig, the bindings, the quick slots, the
/// head and the stats, in the order the others' equips came (OBSERVED, docs/research/gear-items.md
/// section 3.4); `None` when nothing changed.
///
/// # Errors
///
/// [`BuildError`] when a delta does not fit the client's class, a bug here.
pub fn equipment_change(
    entity: u64,
    update: &InventoryUpdate,
    bindings: &[(i64, i64)],
    stats: &libretrv_world::stats::StatChange,
    extra: &SlotOverrides,
    look: &LookDelta,
    items: &ItemCatalog,
) -> Result<Option<RawMessage>, BuildError> {
    let mut run = UpdateBuilder::new();
    let mut any = false;
    let none = SlotOverrides::new();
    for change in &update.changes {
        let extra = if change.container == ContainerKind::Class {
            extra
        } else {
            &none
        };
        if let Some(delta) = container_delta_with(change, extra, items)? {
            run.push_delta(&delta);
            any = true;
        }
    }
    if let Some(rig) = &look.rig {
        run.push_raw(0x50, rig.clone());
        any = true;
    }
    let bound: Vec<(u64, i64)> = bindings
        .iter()
        .filter_map(|(slot_type, global)| Some((u64::try_from(*slot_type).ok()?, *global)))
        .filter(|(slot_type, _)| *slot_type < BINDINGS)
        .collect();
    if !bound.is_empty() || look.face_hide.is_some() {
        let mut equipment = Delta::new(0x84)?;
        for (slot_type, global) in bound {
            equipment.set_index(0, BINDINGS, slot_type, Val::Int(global))?;
        }
        if let Some(hide) = look.face_hide {
            equipment.set_index(2, BINDINGS, FACE_SLOT, Val::Int(hide))?;
        }
        run.push_delta(&equipment);
        any = true;
    }
    if !update.quick_slots.is_empty() {
        run.push_delta(&quick_slots_delta(&update.quick_slots)?);
        any = true;
    }
    if let Some(head) = &look.head {
        run.push_raw(0xdc, head.clone());
        any = true;
    }
    if let Some(delta) = super::stats_delta(stats)? {
        run.push_delta(&delta);
        any = true;
    }
    Ok(any.then(|| entity_update(entity, &[run.bytes()])))
}

#[cfg(test)]
mod tests {
    use libretrv_content::tables::{Appearance, Modifier, StatRoll};
    use libretrv_entity::{Change, ComponentView, UpdateView};
    use libretrv_world::inventory::{Inventory, class_slot, global_slot};
    use libretrv_world::{EntityId, EntityIds, ItemStack};

    use super::*;

    /// A catalog without the tests' made-up prefabs.
    fn none() -> ItemCatalog {
        ItemCatalog::default()
    }

    fn plain(prefab: &str, id: u64, count: u32) -> Slot {
        Slot {
            item: Item {
                id: EntityId(id),
                prefab: prefab.into(),
                data: ItemData::Plain,
                locked: None,
                decay: Vec::new(),
            },
            count,
        }
    }

    fn read(kind: ContainerKind, body: &Body) -> Vec<Val> {
        let bytes = body.encode();
        let view = ComponentView::parse(container_wire(kind), &bytes).unwrap();
        assert!(view.notes().is_empty(), "{kind:?}: {:?}", view.notes());
        match view.get(0, 0) {
            Some(Val::List(slots)) => slots,
            other => panic!("{kind:?}: {other:?}"),
        }
    }

    #[test]
    fn every_container_goes_out_with_its_size_and_items() {
        let mut inventory = Inventory::new();
        let bag = inventory.container_mut(ContainerKind::Adventure).unwrap();
        bag.put(3, Some(plain("item/zq_potion", 41, 12)));
        let class = inventory.container_mut(ContainerKind::Class).unwrap();
        let weapon = class_slot(0, libretrv_content::tables::slot_type::WEAPON).unwrap();
        class.put(weapon, Some(plain("equipment/zq_sword", 42, 1)));
        for container in inventory.containers() {
            let body = container_body(container, &none()).unwrap();
            let kind = container.kind();
            if matches!(kind, ContainerKind::Gems | ContainerKind::Deleted) {
                continue;
            }
            let slots = read(kind, &body);
            assert_eq!(slots.len(), container.len(), "{kind:?}");
        }
        let slots = read(
            ContainerKind::Adventure,
            &container_body(
                inventory.container(ContainerKind::Adventure).unwrap(),
                &none(),
            )
            .unwrap(),
        );
        assert_eq!(slots.len(), 150);
        assert_eq!(slots[0], empty_slot());
        let Val::Obj(filled) = &slots[3] else {
            panic!("{:?}", slots[3]);
        };
        assert!(matches!(
            filled.get(0, 0),
            Some(Val::Prefab { path, id: 41, overrides })
                if path == "item/zq_potion" && overrides.iter().map(|(w, _)| *w).eq([0x62])
        ));
        assert_eq!(filled.get(0, 1), Some(&Val::Int(12)));
        let slots = read(
            ContainerKind::Class,
            &container_body(inventory.container(ContainerKind::Class).unwrap(), &none()).unwrap(),
        );
        assert_eq!(slots.len(), 108);
        assert_ne!(slots[weapon], empty_slot());
    }

    #[test]
    fn an_equip_sends_its_slots_look_bindings_and_stats_in_one_update() {
        use libretrv_content::tables::slot_type;
        use libretrv_world::gear::GEAR_TYPES;
        use libretrv_world::stats::{
            CLASS_LABEL, STAT_COUNT, Source, StatSheet, power_rank_modifier,
        };

        // A hat from bag slot 2 into class 0's hat slot under a new id; its power rank added.
        let mut inventory = Inventory::new();
        inventory
            .container_mut(ContainerKind::Adventure)
            .unwrap()
            .put(2, Some(plain("equipment/zq_hat", 41, 1)));
        let hat = class_slot(0, slot_type::HAT).unwrap();
        let update = inventory
            .move_across(
                (ContainerKind::Adventure, 2),
                (ContainerKind::Class, hat),
                1,
                &EntityIds::new(50),
            )
            .unwrap();
        let mut sheet = StatSheet::new([0.0; STAT_COUNT]);
        sheet.set(Source::Class, vec![power_rank_modifier(15, CLASS_LABEL)]);
        let stats = sheet.set(
            Source::Equipment(slot_type::HAT),
            vec![power_rank_modifier(1, "Hat")],
        );
        let global = global_slot(ContainerKind::Class, hat).unwrap();
        // The hat's part at its key, a helmet's hide of the face, the head's hat, and a style's
        // model over the worn hat.
        let mut rig = Delta::new(0x50).unwrap();
        rig.insert_entry(
            1,
            1,
            Val::Obj(
                Obj::new()
                    .with(0, Val::Str("zq_helm.blueprint".into()))
                    .with(1, Val::Str("AP_hat".into())),
            ),
        )
        .unwrap();
        rig.map_count(1, 12).unwrap();
        let mut head = Delta::new(0xdc).unwrap();
        head.set(8, Val::Str("zq_helm.blueprint".into())).unwrap();
        let look = LookDelta {
            rig: Some(rig.encode()),
            face_hide: Some(8),
            head: Some(head.encode()),
        };
        let style = Restyle {
            blueprint: "zq_style.blueprint".into(),
            name_key: "$zq_style_name".into(),
            description_key: String::new(),
        };
        let extra: SlotOverrides = [(hat, style)].into();
        let message = equipment_change(
            9,
            &update,
            &[(slot_type::HAT, global)],
            &stats,
            &extra,
            &look,
            &none(),
        )
        .unwrap()
        .unwrap();
        let run = message.field(1).unwrap().value.as_bytes().unwrap().to_vec();
        let view = UpdateView::parse(&run).unwrap();
        let wires: Vec<u64> = view.components().iter().map(ComponentView::wire).collect();
        assert_eq!(wires, [0x196, 0x1c0, 0x50, 0x84, 0xdc, 0x0e]);
        let hidden = view.component(0x84).unwrap().patch(0, 2).unwrap();
        assert_eq!(hidden.entries, [(5, Change::Update(Val::Int(8)))]);
        let parts = view.component(0x50).unwrap().patch(0, 1).unwrap();
        assert_eq!((parts.count, parts.entries.len()), (12, 1));
        for component in view.components() {
            assert!(component.notes().is_empty(), "{:#x}", component.wire());
        }
        let bindings = view.component(0x84).unwrap().patch(0, 0).unwrap();
        assert_eq!(bindings.count, 53);
        assert_eq!(
            bindings.entries,
            [(
                u64::try_from(slot_type::HAT).unwrap(),
                Change::Update(Val::Int(global))
            )]
        );
        let modifiers = view.component(0x0e).unwrap().patch(0, 1).unwrap();
        assert_eq!((modifiers.count, modifiers.entries.len()), (2, 1));
        // The worn hat is the new entity, the bag slot empty.
        let worn = view.component(0x1c0).unwrap().patch(0, 0).unwrap();
        assert!(matches!(
            &worn.entries[..],
            [(at, Change::Update(Val::Obj(slot)))]
                if *at == hat as u64
                    && matches!(slot.get(0, 0), Some(Val::Prefab { id: 50, overrides, .. })
                        if overrides.iter().any(|(wire, _)| *wire == 0x4a))
        ));
        assert_eq!(GEAR_TYPES.len(), 6);
        // Nothing to send for nothing.
        assert!(
            equipment_change(
                9,
                &InventoryUpdate::default(),
                &[],
                &Default::default(),
                &SlotOverrides::new(),
                &LookDelta::default(),
                &none(),
            )
            .unwrap()
            .is_none()
        );
    }

    #[test]
    fn the_gems_go_by_class_and_the_deleted_list_with_its_notes() {
        let mut inventory = Inventory::new();
        inventory
            .container_mut(ContainerKind::Gems)
            .unwrap()
            .put(gem_slot(2, 5).unwrap(), Some(plain("item/gem/zq", 7, 1)));
        let gems =
            container_body(inventory.container(ContainerKind::Gems).unwrap(), &none()).unwrap();
        let bytes = gems.encode();
        let view = ComponentView::parse(0x2d8, &bytes).unwrap();
        assert!(view.notes().is_empty(), "{:?}", view.notes());
        let Some(Val::Map(classes)) = view.get(0, 0) else {
            panic!("no map");
        };
        assert_eq!(classes.len(), CLASS_COUNT);
        let Val::Obj(third) = &classes[2].1 else {
            panic!("{:?}", classes[2]);
        };
        let Some(Val::List(slots)) = third.get(0, 0) else {
            panic!("{third:?}");
        };
        assert_eq!(slots.len(), GEM_SLOTS);
        assert_ne!(slots[5], empty_slot());
        // The Deleted list: 100 slots, and a timepoint and a note for each.
        let mut trashed = Inventory::new();
        trashed
            .container_mut(ContainerKind::Adventure)
            .unwrap()
            .put(0, Some(plain("equipment/zq_hat", 8, 1)));
        let deleted =
            container_body(trashed.container(ContainerKind::Deleted).unwrap(), &none()).unwrap();
        let bytes = deleted.encode();
        let view = ComponentView::parse(0x2aa, &bytes).unwrap();
        assert!(view.notes().is_empty(), "{:?}", view.notes());
        for (section, num) in [(0, 0), (1, 0), (1, 1)] {
            let Some(Val::List(items)) = view.get(section, num) else {
                panic!("{section}.{num}");
            };
            assert_eq!(items.len(), 100);
        }
    }

    #[test]
    fn a_chest_spawns_with_what_it_holds_and_its_change_reads_back() {
        let mut chest = Container::new(ContainerKind::Service, 16);
        // Empty: the plain object spawn.
        let empty = chest_spawn(700, "placeable/zq_chest", [1, 2, 3], 0, &chest, &none()).unwrap();
        assert_eq!(
            empty,
            super::super::placed_object_spawn(700, "placeable/zq_chest", [1, 2, 3], 0)
        );
        chest.put(2, Some(plain("item/zq_potion", 41, 3)));
        let spawn = chest_spawn(700, "placeable/zq_chest", [1, 2, 3], 0, &chest, &none()).unwrap();
        let run = spawn.field(1).unwrap().value.as_bytes().unwrap();
        let update = UpdateView::parse(run).unwrap();
        let wires: Vec<u64> = update.wires().collect();
        assert_eq!(wires, [0x2e, 0x822]);
        let held = read(
            ContainerKind::Service,
            &container_body(&chest, &none()).unwrap(),
        );
        assert_eq!(held.len(), 16);
        // A change of slot 2: the delta of 0x822 on the chest's entity.
        let change = libretrv_world::InventoryChange::of(&chest, &[2], &[]);
        let message = chest_update(700, &change, &none()).unwrap().unwrap();
        let run = message.field(1).unwrap().value.as_bytes().unwrap();
        let update = UpdateView::parse(run).unwrap();
        let delta =
            ComponentView::parse_delta(0x822, update.component(0x822).unwrap().body()).unwrap();
        let patch = delta.patch(0, 0).unwrap();
        assert_eq!(patch.count, 16);
        assert!(matches!(patch.entries[..], [(2, Change::Update(_))]));
    }

    #[test]
    fn a_closed_container_says_so() {
        let mut chest = Container::new(ContainerKind::PersonalChest6, 50);
        chest.set_open(false);
        let body = container_body(&chest, &none()).unwrap();
        let bytes = body.encode();
        let view = ComponentView::parse(0x82e, &bytes).unwrap();
        assert_eq!(view.get(0, 1), Some(Val::Bool(false)));
        assert_eq!(container_wire(ContainerKind::PersonalChest6), 0x82e);
    }

    #[test]
    fn a_rolled_item_carries_its_values_as_overrides() {
        let gear = ItemData::Gear(GearData {
            rarity: 13,
            level: 3,
            secondaries: 0,
            rolls: vec![StatRoll {
                stat: 22,
                op: 1,
                boosts: 1,
                value: 31.5,
                top: 40.0,
            }],
            stats: vec![Modifier {
                stat: 22,
                op: 1,
                amount: 31.5,
                label: String::new(),
                flags: 3,
                depth_factor: 0.0,
                depth_mode: 0,
                added: 0.0,
            }],
            look: Some(Appearance {
                blueprint: "zq_hat.blueprint".into(),
                name_key: "$zq_hat_name".into(),
                description_key: "$zq_hat_desc".into(),
                appearance_type: 1,
                tags: Vec::new(),
                prefab: String::new(),
            }),
            form: 1,
            level_requirement: Some(-1),
            effects: Some("particles/zq_aura.pkfx".into()),
            aura: Some("collections/aura/aura_zq".into()),
            base_rarity: None,
        });
        let gem = ItemData::Gem(GemData {
            tier: 110,
            level: 2,
            stats: vec![Modifier {
                stat: 22,
                op: 1,
                amount: 3.5,
                label: String::new(),
                flags: Modifier::DEFAULT_FLAGS,
                depth_factor: 0.0,
                depth_mode: 0,
                added: 0.0,
            }],
            rolls: vec![libretrv_world::inventory::GemRoll {
                stat: 22,
                op: 1,
                ups: vec![0.5, -1.0],
                low: 3.0,
                high: 4.0,
            }],
            steps: Vec::new(),
            karma: None,
            rarity: None,
            gain: 0.0,
        });
        let fish = ItemData::Fish(libretrv_world::FishData {
            weight: 1_234,
            size: 2,
            version: 1,
        });
        for data in [gear, gem, fish] {
            let slot = Slot {
                item: Item {
                    id: EntityId(9),
                    prefab: "equipment/zq_hat".into(),
                    data,
                    locked: None,
                    decay: Vec::new(),
                },
                count: 1,
            };
            let Val::Obj(value) = slot_value_with(&slot, None, &none()).unwrap() else {
                panic!("not an object");
            };
            let Some(Val::Prefab { overrides, .. }) = value.get(0, 0) else {
                panic!("not a prefab pointer");
            };
            assert!(!overrides.is_empty());
            for (wire, body) in overrides {
                let view = ComponentView::parse_delta(*wire, body).unwrap();
                assert!(view.notes().is_empty(), "{wire:#x}: {:?}", view.notes());
            }
        }
    }

    /// A piece Magic Find raised sends its rarity before the raise as 0x62 f17 and its own as f9,
    /// after a save and a reload, over its prefab or whole; one stored before the raise was kept
    /// sends f17 = f9 (D3a 4; OBSERVED DW, f17 below f9 on the 3 raised pieces, water/gap-2-9 §7).
    #[test]
    fn a_magic_find_raise_keeps_the_rarity_before_it_after_a_reload() {
        use libretrv_content::tables::{Equip, item_rarity, slot_type};

        let def = ItemDef {
            category: "Equipment".into(),
            rarity: item_rarity::SHADOW1,
            equip: Some(Equip {
                slot_type: slot_type::HAT,
                modifiers: Vec::new(),
                power_rank_key: 0,
                class: -1,
            }),
            ..ItemDef::new("equipment/zq_hat")
        };
        let raised = serde_json::json!({"gear": {
            "rarity": 4, "level": 3, "rolls": [], "stats": [], "look": null, "base_rarity": 3,
        }});
        let mut old = raised.clone();
        old["gear"].as_object_mut().unwrap().remove("base_rarity");
        // The two rarities each form sends, read back from its stored JSON.
        let sent = |stored: &serde_json::Value| {
            let data: ItemData = serde_json::from_value(stored.clone()).unwrap();
            let again = serde_json::to_value(&data).unwrap();
            assert_eq!(serde_json::from_value::<ItemData>(again).unwrap(), data);
            let over = item_overrides(&data, None, Some(&def)).unwrap();
            let (wire, body) = over.iter().find(|(wire, _)| *wire == 0x62).unwrap();
            let view = ComponentView::parse_delta(*wire, body).unwrap();
            let over = [9, 17].map(|num| view.get(0, num));
            let whole = whole_item(9, &data, None, &def, (None, None)).unwrap();
            let (_, body) = whole
                .components
                .iter()
                .find(|(wire, _)| *wire == 0x62)
                .unwrap();
            let whole = ComponentView::parse(0x62, body).unwrap();
            let whole = [9, 17].map(|num| whole.get(0, num));
            assert_eq!(over, whole);
            over
        };
        assert_eq!(sent(&raised), [Some(Val::Int(4)), Some(Val::Int(3))]);
        assert_eq!(sent(&old), [Some(Val::Int(4)), Some(Val::Int(4))]);
    }

    #[test]
    fn a_trash_sends_the_deleted_lists_note() {
        use libretrv_content::tables::{Equip, ItemCatalog, ItemDef, item_rarity, slot_type};

        // A Shadow hat thrown away waits in the Deleted list: its slot and its note there, the
        // bag's slot emptied.
        let catalog = ItemCatalog::from_items(vec![ItemDef {
            category: "Equipment".into(),
            rarity: item_rarity::SHADOW1,
            equip: Some(Equip {
                slot_type: slot_type::HAT,
                modifiers: Vec::new(),
                power_rank_key: 0,
                class: -1,
            }),
            ..ItemDef::new("equipment/zq_hat")
        }]);
        let ids = EntityIds::new(100);
        let mut inventory = Inventory::new();
        inventory
            .add(&ItemStack::new("equipment/zq_hat", 1), &catalog, &ids, 0)
            .unwrap();
        let update = inventory
            .trash(ContainerKind::Adventure, 0, 1, &catalog, &ids, 7_000)
            .unwrap();
        let message = inventory_update(1234, &update, &none()).unwrap().unwrap();
        let run = message.fields[1].value.as_bytes().unwrap().to_vec();
        let view = UpdateView::parse(&run).unwrap();
        let bag = view.component(0x196).unwrap();
        assert_eq!(
            bag.patch(0, 0).unwrap().entries,
            [(0, Change::Update(empty_slot()))]
        );
        let deleted = view.component(0x2aa).unwrap();
        assert!(deleted.notes().is_empty(), "{:?}", deleted.notes());
        let slots = deleted.patch(0, 0).unwrap();
        assert_eq!((slots.count, slots.entries.len()), (100, 1));
        let when = deleted.patch(1, 0).unwrap();
        assert_eq!(when.entries, [(0, Change::Update(timepoint(7_000)))]);
        let note = deleted.patch(1, 1).unwrap();
        assert_eq!(note.entries, [(0, Change::Update(deleted_note(7_000, 2)))]);
    }

    #[test]
    fn a_change_patches_the_slots_it_changed() {
        let catalog = libretrv_content::tables::ItemCatalog::from_items(vec![
            libretrv_content::tables::ItemDef {
                category: "Items".into(),
                stackable: true,
                components: vec![0x00, 0x62, 0x68],
                ..libretrv_content::tables::ItemDef::new("item/zq_potion")
            },
        ]);
        let ids = EntityIds::new(100);
        let mut inventory = Inventory::new();
        let fill = std::sync::Arc::new(catalog.clone());
        inventory.quick_slots_mut().fill_from(fill);
        inventory
            .add(&ItemStack::new("item/zq_potion", 5), &catalog, &ids, 0)
            .unwrap();
        // A split: slot 0 keeps its entity, slot 4 takes a new one (and the adventure mode's
        // second quick slot); then a whole move, whose stack the first quick slot follows.
        let mut update = inventory
            .swap_within(ContainerKind::Adventure, 0, 4, 2, &catalog, &ids)
            .unwrap();
        let delta = container_delta(&update.changes[0], &none())
            .unwrap()
            .unwrap();
        let bytes = delta.encode();
        let view = ComponentView::parse_delta(0x196, &bytes).unwrap();
        assert!(view.notes().is_empty(), "{:?}", view.notes());
        let patch = view.patch(0, 0).unwrap();
        assert_eq!(patch.count, 150);
        let (kept, moved) = (&patch.entries[0], &patch.entries[1]);
        assert_eq!(kept.0, 0);
        assert_eq!(
            kept.1,
            Change::Update(Val::Obj(Obj::new().with(1, Val::Int(3))))
        );
        assert_eq!(moved.0, 4);
        assert!(
            matches!(&moved.1, Change::Update(Val::Obj(slot)) if matches!(slot.get(0, 0), Some(Val::Prefab { .. })))
        );
        update = inventory
            .swap_within(ContainerKind::Adventure, 0, 9, 3, &catalog, &ids)
            .unwrap();
        let message = inventory_update(1234, &update, &none()).unwrap().unwrap();
        let run = message.fields[1].value.as_bytes().unwrap().to_vec();
        let view = UpdateView::parse(&run).unwrap();
        assert!(view.component(0x196).is_some());
        let quick = view.component(QUICK_SLOTS).unwrap();
        assert_eq!(
            quick.patch(0, 2).unwrap().entries,
            [(0, Change::Update(Val::Int(9)))]
        );
        // Nothing for the wire: no message.
        assert!(
            inventory_update(1234, &InventoryUpdate::default(), &none())
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn an_item_changed_in_place_goes_as_a_patch_of_its_entity() {
        use libretrv_content::binfab::{DeltaEntry, Pointer, Value};

        // A bag piece and a gem of class 2 upgraded in place, after a take from the bag: each
        // slot `01 00` with its item's own values and no count.
        let gear = |level| {
            ItemData::Gear(GearData {
                rarity: 13,
                level,
                secondaries: 0,
                rolls: Vec::new(),
                stats: Vec::new(),
                look: None,
                ..GearData::default()
            })
        };
        let gem = |level| {
            ItemData::Gem(GemData {
                tier: 110,
                level,
                ..GemData::default()
            })
        };
        let held = |prefab: &str, id, data| {
            let mut slot = plain(prefab, id, 1);
            slot.item.data = data;
            Some(slot)
        };
        let gem_at = gem_slot(2, 5).unwrap();
        let mut inventory = Inventory::new();
        let bag = inventory.container_mut(ContainerKind::Adventure).unwrap();
        bag.put(0, Some(plain("item/zq_flux", 41, 12)));
        bag.put(3, held("equipment/zq_hat", 42, gear(1)));
        let gems = inventory.container_mut(ContainerKind::Gems).unwrap();
        gems.put(gem_at, held("item/gem/zq", 43, gem(5)));
        let mut update = inventory.take(ContainerKind::Adventure, 0, 2).unwrap();
        for (kind, at, data) in [
            (ContainerKind::Adventure, 3, gear(2)),
            (ContainerKind::Gems, gem_at, gem(6)),
        ] {
            update.merge(inventory.replace_data(kind, at, data).unwrap());
        }
        let message = inventory_update(1234, &update, &none()).unwrap().unwrap();
        let run = message.fields[1].value.as_bytes().unwrap().to_vec();
        let view = UpdateView::parse(&run).unwrap();
        let bag = view.component(0x196).unwrap().patch(0, 0).unwrap();
        assert_eq!(
            bag.entries[0],
            (
                0,
                Change::Update(Val::Obj(Obj::new().with(1, Val::Int(10))))
            )
        );
        let (3, Change::Update(Val::Obj(slot))) = &bag.entries[1] else {
            panic!("{:?}", bag.entries);
        };
        assert_eq!(slot.get(0, 1), None, "a count");
        let Some(Val::Patch { changes }) = slot.get(0, 0) else {
            panic!("not changed in place: {slot:?}");
        };
        let changed: Vec<u64> = changes.iter().map(|(wire, _)| *wire).collect();
        assert_eq!(changed, [0x62, 0x82, 0x100]);
        let rolls = ComponentView::parse_delta(0x100, &changes[2].1).unwrap();
        assert_eq!(rolls.get(0, 7), Some(Val::Int(2)));
        // The gem: class 2's entry patched (op 2), its slot 5 alone of twelve.
        let gems = view.component(0x2d8).unwrap();
        let Some(Value::MapDelta {
            count: 18, entries, ..
        }) = gems.sections()[0].get(0)
        else {
            panic!("not a map delta of the 18 classes");
        };
        let [(2, DeltaEntry::Update(Value::Object(entry)))] = &entries[..] else {
            panic!("not class 2 patched: {entries:?}");
        };
        let Some(Value::VectorDelta {
            count: 12, entries, ..
        }) = entry.get(0)
        else {
            panic!("not the class's slots in part");
        };
        let [(5, Value::Object(slot))] = &entries[..] else {
            panic!("not slot 5 alone: {entries:?}");
        };
        assert!(slot.get(1).is_none(), "a count");
        let Some(Value::Pointer(Pointer::Other(payload))) = slot.get(0) else {
            panic!("not a pointer: {slot:?}");
        };
        let changes = payload.strip_prefix(&[1, 0]).expect("changed in place");
        let changed: Vec<u64> = UpdateView::parse(changes).unwrap().wires().collect();
        assert_eq!(changed, [0x62, 0x2d2, 0x82]);
    }

    #[test]
    fn a_custom_items_prefab_keys_get_its_texts_at_the_entry() {
        let crate_def = ItemDef {
            name_key: "$prefabs_zq_crate_name".into(),
            description_key: "$prefabs_zq_crate_description".into(),
            ..ItemDef::new("item/lootbox/holiday/sunfest_boss_2019")
        };
        let items = ItemCatalog::from_items(vec![crate_def]);
        let notices: Vec<_> = custom_item_notices(&items)
            .iter()
            .map(|raw| super::super::wire::WorldLocalizedNotice::from_raw(raw).unwrap())
            .collect();
        let en = |key: &str| {
            let notice = notices.iter().find(|n| n.locale == "en" && n.key == key);
            notice.map(|notice| notice.text.clone())
        };
        assert_eq!(en("$prefabs_zq_crate_name").as_deref(), Some("Libre Crate"));
        assert!(
            en("$prefabs_zq_crate_description")
                .unwrap()
                .contains("sign of resistance")
        );
        assert_eq!(notices.len(), 16);
        // Its slot form names no keys of its own: the prefab's keys carry the new text.
        let overrides =
            item_overrides(&ItemData::Plain, None, items.get(&items.items[0].path)).unwrap();
        let (_, identity) = overrides.iter().find(|(wire, _)| *wire == 0x62).unwrap();
        let identity = ComponentView::parse_delta(0x62, identity).unwrap();
        assert_eq!((identity.get(0, 1), identity.get(0, 5)), (None, None));
    }

    #[test]
    fn every_item_carries_its_loot_collector_lock_rolled_gear_its_tag_and_trvds_trade_flag() {
        use libretrv_content::tables::item_type::{NONE, WEAPON_BOW, WEAPON_MELEE};
        use libretrv_world::deconstruct::UNLOCKED_TAG;

        // A flux rock with the tag that unlocks it, an untradable crafting item without (the
        // materials tab, opened by trading.yaml), and a rolled Uncommon bow and Common sword
        // (equippable gear, closed by it), in a bag: each body's 0x62 f9, f22 and f14 and 0xD4 f1
        // (made-up prefabs).
        let def = |path: &str, item_type, tags: &[&str]| ItemDef {
            item_type,
            tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
            ..ItemDef::new(path)
        };
        let rolled = |rarity| {
            ItemData::Gear(GearData {
                rarity,
                ..GearData::default()
            })
        };
        let held = [
            (
                def("item/zq_fluxrock", NONE, &[UNLOCKED_TAG]),
                ItemData::Plain,
            ),
            (
                ItemDef {
                    category: "Crafting".into(),
                    tradable: false,
                    ..def("item/crafting/zq_ore", NONE, &[])
                },
                ItemData::Plain,
            ),
            (def("equipment/zq_bow", WEAPON_BOW, &[]), rolled(1)),
            (def("equipment/zq_sword", WEAPON_MELEE, &[]), rolled(0)),
        ];
        let mut inventory = Inventory::new();
        let bag = inventory.container_mut(ContainerKind::Adventure).unwrap();
        for (at, (def, data)) in held.iter().enumerate() {
            let mut slot = plain(&def.path, 50 + at as u64, 1);
            slot.item.data = data.clone();
            bag.put(at, Some(slot));
        }
        let items = ItemCatalog::from_items(held.into_iter().map(|(def, _)| def).collect());
        let bag = inventory.container(ContainerKind::Adventure).unwrap();
        let shown: Vec<_> = read(
            ContainerKind::Adventure,
            &container_body(bag, &items).unwrap(),
        )[..4]
            .iter()
            .map(|slot| {
                let Val::Obj(slot) = slot else {
                    panic!("{slot:?}")
                };
                let Some(Val::Prefab { overrides, .. }) = slot.get(0, 0) else {
                    panic!("{slot:?}");
                };
                let field = |wire, number| {
                    let (_, body) = overrides.iter().find(|(w, _)| *w == wire)?;
                    ComponentView::parse_delta(wire, body)
                        .unwrap()
                        .get(0, number)
                };
                (
                    field(0x62, 9),
                    field(0x62, 22),
                    field(0x62, 14),
                    field(0xd4, 1),
                )
            })
            .collect();
        let bow_tag = Val::List(vec![Val::Str("Gear Weapon Bow".into())]);
        assert_eq!(
            shown,
            [
                (None, Some(Val::Int(0)), None, None),
                (None, Some(Val::Int(1)), Some(Val::Bool(true)), None),
                (
                    Some(Val::Int(1)),
                    Some(Val::Int(0)),
                    Some(Val::Bool(false)),
                    Some(bow_tag)
                ),
                (
                    Some(Val::Int(0)),
                    Some(Val::Int(0)),
                    Some(Val::Bool(false)),
                    None
                ),
            ]
        );
    }
}
