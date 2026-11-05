//! The pieces and gems `gear.grant` and `gem.grant` make (docs/gear-plan.md step 9a): the
//! request's values turned into trove-world's, the item made by the game's rules
//! (`trove_world::gear::make`, `trove_world::gems::make`), and the report of every value it got,
//! given or rolled.

use trove_admin::results::{Given, MadeItem, MadeStat};
use trove_admin::{GearGrantParams, GemGrantParams, GemSize, StatGiven};
use trove_content::tables::item_rarity;
use trove_world::gear::{self, GivenStat, PieceSpec, StatKind};
use trove_world::gems::{self, GemChoice, GemElement, GemSpec};
use trove_world::inventory::{InventoryRefusal, ItemData};
use trove_world::{ItemStack, WorldContent};

use super::JobError;
use crate::world::content::GearLooks;

/// An item a grant makes: the stack to give, the report of it and the audit note.
pub(super) struct Made {
    pub(super) stack: ItemStack,
    pub(super) made: MadeItem,
    pub(super) note: String,
}

/// The piece `params` asks for (module docs), what it leaves out rolled from `seed`: the prefab
/// given, or a random loot piece of the item type given or of any, and its look from `looks`.
pub(super) fn piece(
    content: &WorldContent,
    looks: &GearLooks,
    params: &GearGrantParams,
    seed: u64,
) -> Result<Made, JobError> {
    let def = match &params.prefab {
        Some(prefab) => content
            .items
            .get(prefab.as_str())
            .ok_or(JobError::Items(InventoryRefusal::UnknownItem))?,
        None => content
            .pick_piece(params.item_type.map(|kind| kind.item_type()), seed)
            .ok_or_else(|| {
                JobError::Refused(String::from(
                    "the install has no loot piece of that type to roll",
                ))
            })?,
    };
    if def.gear.is_none() {
        return Err(JobError::NotOfKind("a piece of gear"));
    }
    // A random piece takes a style of its type's loot pool, as a dropped one; a piece named
    // keeps its own look unless a style is given.
    let styles: Vec<_> = looks
        .styles()
        .filter(|style| params.prefab.is_none() && style.item_type == def.item_type)
        .map(|style| style.appearance.clone())
        .collect();
    let look = match &params.style {
        Some(name) => {
            let style = looks
                .style(name.as_str())
                .ok_or_else(|| JobError::Refused(String::from("no loot pool has that style")))?;
            if !params.unchecked && style.item_type != def.item_type {
                return Err(JobError::Refused(gear::PieceRefusal::Look.to_string()));
            }
            Some(style.appearance.clone())
        }
        None => None,
    };
    let spec = PieceSpec {
        rarity: params.rarity.map(i64::from),
        level: params.level.map(i64::from),
        stats: given_stats(&params.stats)?,
        look,
        unchecked: params.unchecked,
    };
    let tuning = &content.data.tuning().gear;
    let data = gear::make(def, &spec, &styles, seed.rotate_left(17), tuning)
        .map_err(|refusal| JobError::Refused(refusal.to_string()))?;
    let mut rolled = Vec::new();
    if params.prefab.is_none() {
        rolled.push(String::from("piece"));
    }
    if params.rarity.is_none() && def.rarity_override == -1 && gear::is_loot(def) {
        rolled.push(String::from("rarity"));
    }
    if params.level.is_none() {
        rolled.push(String::from("level"));
    }
    if params.style.is_none() && data.look.is_some() {
        rolled.push(String::from("style"));
    }
    let name_key = data
        .look
        .as_ref()
        .map_or(&def.name_key, |look| &look.name_key);
    let rarity = item_rarity::name(data.rarity).unwrap_or("Unknown");
    let stats = data
        .stats
        .iter()
        .map(|stat| {
            let kind = StatKind {
                stat: stat.stat,
                op: stat.op,
            };
            made_stat(kind, stat.amount, &spec.stats)
        })
        .collect();
    let made = MadeItem {
        prefab: def.path.clone(),
        name: content.names.get(name_key).cloned(),
        rarity: Some(rarity.to_owned()),
        tier: None,
        level: data.level,
        style: data.look.as_ref().map(|look| look.blueprint.clone()),
        stats,
        rolled,
    };
    let note = format!(
        "1 of {} at rarity {} and level {}",
        def.path, data.rarity, data.level
    );
    Ok(Made {
        stack: ItemStack::new(def.path.clone(), 1).with_data(ItemData::Gear(data)),
        made,
        note,
    })
}

/// The gem `params` asks for (module docs), what it leaves out rolled from `seed`: the prefab
/// given, at its own tier or the one given, or the gem of the element, size, ability and tier
/// given, the rest drawn.
pub(super) fn gem(
    content: &WorldContent,
    params: &GemGrantParams,
    seed: u64,
) -> Result<Made, JobError> {
    let (def, tier) = match &params.prefab {
        Some(prefab) => {
            let def = content
                .items
                .get(prefab.as_str())
                .ok_or(JobError::Items(InventoryRefusal::UnknownItem))?;
            let own = def.gem.as_ref().ok_or(JobError::NotOfKind("a gem"))?.tier;
            (def, params.tier.map_or(own, i64::from))
        }
        None => {
            let choice = GemChoice {
                element: params.element.map(element),
                empowered: params.size.map(|size| size == GemSize::Big),
                ability: params
                    .ability
                    .as_ref()
                    .map(|ability| ability.as_str().to_owned()),
                tier: params.tier.map(i64::from),
            };
            let def = content
                .pick_gem(&choice, seed)
                .map_err(|refusal| JobError::Refused(refusal.to_string()))?;
            let tier = def.gem.as_ref().map_or_else(|| -1, |gem| gem.tier);
            (def, tier)
        }
    };
    let spec = GemSpec {
        level: params.level.map(i64::from),
        stats: given_stats(&params.stats)?,
        unchecked: params.unchecked,
    };
    let data = gems::make(
        def,
        tier,
        content.gem_tiers.get(tier),
        &spec,
        seed.rotate_left(31),
    )
    .map_err(|refusal| JobError::Refused(refusal.to_string()))?;
    let mut rolled = Vec::new();
    if params.prefab.is_none() {
        let missing = [
            ("element", params.element.is_none()),
            ("size", params.size.is_none() && params.ability.is_none()),
            (
                "ability",
                params.ability.is_none()
                    && gems::GemName::of(&def.path).is_some_and(|name| name.ability.is_some()),
            ),
            ("tier", params.tier.is_none()),
        ];
        rolled.extend(
            missing
                .into_iter()
                .filter(|(_, rolled)| *rolled)
                .map(|(what, _)| what.to_owned()),
        );
    }
    if params.level.is_none() {
        rolled.push(String::from("level"));
    }
    let stats = data
        .stats
        .iter()
        .map(|stat| {
            let kind = StatKind {
                stat: stat.stat,
                op: stat.op,
            };
            made_stat(kind, stat.amount, &spec.stats)
        })
        .collect();
    let made = MadeItem {
        prefab: def.path.clone(),
        name: content.item_name(def).map(str::to_owned),
        rarity: None,
        tier: Some(data.tier),
        level: data.level,
        style: None,
        stats,
        rolled,
    };
    let note = format!(
        "1 of {} at tier {} and level {}",
        def.path, data.tier, data.level
    );
    Ok(Made {
        stack: ItemStack::new(def.path.clone(), 1).with_data(ItemData::Gem(data)),
        made,
        note,
    })
}

/// trove-world's element of an admin's.
fn element(element: trove_admin::GemElement) -> GemElement {
    match element {
        trove_admin::GemElement::Fire => GemElement::Fire,
        trove_admin::GemElement::Water => GemElement::Water,
        trove_admin::GemElement::Air => GemElement::Air,
        trove_admin::GemElement::Cosmic => GemElement::Cosmic,
    }
}

/// The stats given, as trove-world's.
fn given_stats(stats: &[StatGiven]) -> Result<Vec<GivenStat>, JobError> {
    stats
        .iter()
        .map(|given| {
            let kind = StatKind::named(given.stat.name()).ok_or_else(|| {
                JobError::Refused(format!("troved rolls no stat named {}", given.stat))
            })?;
            Ok(GivenStat {
                kind,
                amount: given.amount,
            })
        })
        .collect()
}

/// A stat of the report, how much of it was given.
fn made_stat(kind: StatKind, amount: f32, given: &[GivenStat]) -> MadeStat {
    let given = match given.iter().find(|given| given.kind == kind) {
        Some(GivenStat {
            amount: Some(_), ..
        }) => Given::Amount,
        Some(_) => Given::Stat,
        None => Given::Rolled,
    };
    MadeStat {
        stat: kind.name(),
        amount,
        given,
    }
}
