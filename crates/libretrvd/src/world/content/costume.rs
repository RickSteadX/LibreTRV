//! Costumes and secondary skins (docs/research/gear-items.md section
//! 4.3): the skin a player's class wears, its parts in the rig, the attachments 0x178 and the
//! effect mappings 0x1CA it brings, and the choices 0x1AC keeps.
//!
//! | What | How | Basis |
//! |---|---|---|
//! | a costume | a skin prefab of `prefabs/skins` whose class is the player's (its root's field 0), by its file stem; the class's own level skins are costumes too | FACT `FUN_140728990`, `FUN_140868f50`; OBSERVED: 0x1AC field 1 at the active class was a skin stem of the class in 257 of 259 player entities of the goldens, 81 of them level skins |
//! | the skin worn | the costume chosen for the active class, else the skin of the class's level | FACT the class switch's default (`FUN_140644650`); trvd's level skins as before |
//! | the rig | the worn skin's first object's parts, after the gear's (`super::look`) | OBSERVED: the rig's other parts were the costume's in every player |
//! | a minion's rig | the worn skin's object of the minion's skeleton, when it has one (`super::mobs::minion_birth`) | OBSERVED: the gatling plant's 4 parts, 9 of 9 births in golden C |
//! | 0x178 | field 1 the skin's parts, field 2 its head scale, field 3 its effect mappings | OBSERVED: equal in every player |
//! | 0x1CA | fields 2 and 3, maps keyed 0, 1, ... of the particle and sound mappings: the class file's own (field 14, the dodge's sound in every class), the skin's, then each secondary skin's | FACT the adders take the highest key plus one (`FUN_140798190`, `FUN_1407981f0`) and a secondary skin's mappings go there (`FUN_14086f370`); OBSERVED dense keys in every player, one sound more than the skin's (`$SFX_DODGE`) |
//! | 0x1AC | field 1 the worn skin's name per class, field 2 per class `{f0: the secondary skins}` | FACT `FUN_140728aa0`, `FUN_140728ee0`; OBSERVED |
//! | a sailed boat's | after those, while it is sailed: the wading of every boat, then a `galleon`'s wake and splash or a `clipper`'s small splash ([`boat_mappings`]) | FACT the authority adds them as the boat starts and removes them as it stops (`FUN_14062e750`, `FUN_14062f270`); OBSERVED 18 added after the player's own in a delta of field 2 (op 1, the map's size after), 5 of 5 mounts, and removed (op 3) at each dismount ([`boat_change`]); trvd's whole write at a costume or class change keeps them |
//! | a secondary skin | one of `prefabs/skins/secondary` per group (`basic_bomb`, ...) and class: a new one of a group replaces the old | FACT `FUN_140728aa0` |
//!
//! A change of the costume replaces the skin's parts in the rig at their keys, as the official
//! server did (OBSERVED: eighteen parts replaced at their known keys, with 0x1AC's class, 0x178
//! and 0x1CA, docs/research/gear-items.md section 3.4).

use std::collections::{BTreeMap, BTreeSet};

use libretrv_content::Install;
use libretrv_content::tables::{
    self, EffectMappings, ParticleMapping, SecondarySkin, Skin, SoundMapping,
};
use libretrv_entity::{Body, BuildError, Delta, Obj, Val};
use libretrv_world::inventory::CLASS_COUNT;

use super::PlayerProfile;
use super::look::{GearLooks, Part, Style, short_name};

/// The loot pools' costume group of each class, by its wire number (FACT, the install's hat pool
/// holds one `<class>Costume` group per class in the class enum's order, 103-475): where a
/// costume's hat and weapon styles are ([`Costumes::pieces_by_name`]).
const COSTUME_GROUPS: [&str; CLASS_COUNT] = [
    "KnightCostume",
    "GunslingerCostume",
    "FaeTricksterCostume",
    "DracolyteCostume",
    "NeonNinjaCostume",
    "CandyBarbarianCostume",
    "IceSageCostume",
    "ShadowHunterCostume",
    "PirateCaptainCostume",
    "BoomerangerCostume",
    "TombRaiserCostume",
    "LunarLancerCostume",
    "RevenantCostume",
    "ChloromancerCostume",
    "DinoTamerCostume",
    "VanguardianCostume",
    "BardCostume",
    "SolarionCostume",
];

/// Whether `word` of a level skin's name marks its level (`lvl1`, `02`), not its class.
fn level_word(word: &str) -> bool {
    let digits = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
    match word.strip_prefix("lvl") {
        Some(level) => digits(level),
        None => !word.is_empty() && digits(word),
    }
}

/// The costume component (index 0xD6).
pub const COSTUME: u64 = 0x1ac;
/// The attachments component, 0x178.
pub const ATTACHMENTS: u64 = 0x178;
/// The effect mappings component, 0x1CA.
pub const EFFECTS: u64 = 0x1ca;

/// The skins there are, the secondary skins and each class's own effect mappings (module docs).
#[derive(Debug, Clone, Default)]
pub struct Costumes {
    skins: BTreeMap<String, Skin>,
    secondary: BTreeMap<String, SecondarySkin>,
    classes: BTreeMap<i64, EffectMappings>,
}

impl Costumes {
    /// Costumes from these parts: the skins and the secondary skins by stem, the classes' own
    /// effect mappings by wire number.
    #[must_use]
    pub fn from_parts(
        skins: BTreeMap<String, Skin>,
        secondary: BTreeMap<String, SecondarySkin>,
        classes: BTreeMap<i64, EffectMappings>,
    ) -> Self {
        Self {
            skins,
            secondary,
            classes,
        }
    }

    /// Reads them from the install: every skin and secondary skin, and the class files of
    /// `classes`.
    ///
    /// # Errors
    ///
    /// [`libretrv_content::Error`] when an archive entry cannot be read.
    pub fn load(
        install: &Install,
        classes: &[(i64, &str)],
    ) -> Result<Self, libretrv_content::Error> {
        let (skins, secondary) = tables::load_skins(install)?;
        let mut effects = BTreeMap::new();
        for (number, stem) in classes {
            let data = install.read(&format!("{}/{stem}.binfab", tables::CLASS_DIR))?;
            effects.insert(*number, tables::class_effects(&data));
        }
        Ok(Self::from_parts(skins, secondary, effects))
    }

    /// The skin `name` (a stem).
    #[must_use]
    pub fn skin(&self, name: &str) -> Option<&Skin> {
        self.skins.get(name)
    }

    /// The secondary skin `name` (a stem).
    #[must_use]
    pub fn secondary(&self, name: &str) -> Option<&SecondarySkin> {
        self.secondary.get(name)
    }

    /// Every skin's stem: those a player may own (0x1BC field 4 lists those it owns,
    /// `super::PlayerBuilder::owns`).
    pub fn skin_names(&self) -> impl Iterator<Item = &str> {
        self.skins.keys().map(String::as_str)
    }

    /// The styles of the costume `name` (ASCII case ignored) by its name, for a store row that
    /// lists none (INFERRED: it gives exactly what 72 of the 73 one-costume products of S1's
    /// books list, 103-475, the miss a sword not named after its costume): those of its class's
    /// costume group in the loot pools (`COSTUME_GROUPS`) whose short names, without `_`, hold
    /// the costume's theme, its name's words but its class's (those of the class's level skins'
    /// names, alone or two joined: `neon_ninja_lunar`'s `lunar`), in pool order, each once. None
    /// for a level skin, a skin of no class, and a costume whose name is its class's words alone.
    #[must_use]
    pub fn pieces_by_name<'a>(&self, looks: &'a GearLooks, name: &str) -> Vec<&'a str> {
        let found = self
            .skins
            .iter()
            .find(|(stem, _)| stem.eq_ignore_ascii_case(name));
        let Some((stem, skin)) = found.filter(|(_, skin)| !skin.level_skin) else {
            return Vec::new();
        };
        let class = skin.class.and_then(|class| usize::try_from(class).ok());
        let Some(group) = class.and_then(|class| COSTUME_GROUPS.get(class)) else {
            return Vec::new();
        };
        let levels = self.skins.iter();
        let levels = levels.filter(|(_, level)| level.level_skin && level.class == skin.class);
        let mut class_words = BTreeSet::new();
        for (level, _) in levels {
            let level = level.to_ascii_lowercase();
            let words = level
                .split('_')
                .filter(|word| !word.is_empty() && !level_word(word));
            class_words.extend(words.map(str::to_owned));
        }
        let joined = |word: &str| {
            let mut firsts = class_words.iter();
            firsts.any(|first| {
                let rest = word.strip_prefix(first.as_str());
                rest.is_some_and(|rest| class_words.contains(rest))
            })
        };
        let stem = stem.to_ascii_lowercase();
        let theme: String = (stem.split('_'))
            .filter(|word| !class_words.contains(*word) && !joined(word))
            .collect();
        if theme.is_empty() {
            return Vec::new();
        }
        let mut pieces: Vec<&str> = Vec::new();
        let styles = looks.styles().filter(|style| style.group == *group);
        for style in styles.map(Style::name) {
            let named = short_name(style).replace('_', "").contains(&theme);
            if named && !pieces.contains(&style) {
                pieces.push(style);
            }
        }
        pieces
    }

    /// Every secondary skin's stem: those a player may own (0x1BC field 22).
    pub fn secondary_names(&self) -> impl Iterator<Item = &str> {
        self.secondary.keys().map(String::as_str)
    }

    /// The costume `profile` chose for the class of wire number `class`, when it is a skin of
    /// that class; a profile as its player is shown holds only those it owns
    /// (`super::PlayerBuilder::owned_view`).
    #[must_use]
    pub fn chosen(&self, profile: &PlayerProfile, class: i64) -> Option<(&str, &Skin)> {
        let name = profile.costumes.get(&class)?;
        let (name, skin) = self.skins.get_key_value(name)?;
        (skin.class == Some(class)).then_some((name.as_str(), skin))
    }

    /// The effect mappings of the class of wire number `class` wearing `skin` with `profile`'s
    /// secondary skins: the class's own, the skin's, then each secondary skin's (module docs).
    #[must_use]
    pub fn mappings<'a>(
        &'a self,
        profile: &PlayerProfile,
        class: i64,
        skin: Option<&'a Skin>,
    ) -> Vec<&'a EffectMappings> {
        let own = self.classes.get(&class);
        let secondary = profile
            .secondary
            .get(&class)
            .into_iter()
            .flatten()
            .filter_map(|name| self.secondary.get(name))
            .map(|found| &found.effects);
        own.into_iter()
            .chain(skin.map(|skin| &skin.effects))
            .chain(secondary)
            .collect()
    }
}

/// The liquids of a boat's particle mappings: the suffix of the name and the infix of the file,
/// in the order the official boat's ran in each group (FACT the strings, the exe's
/// `$VFX_ENVIRONMENT_WADING_*`, `$VFX_BOAT_WAKE_*`, `$VFX_ENVIRONMENT_SPLASH_*` and
/// `Particles/character_boat_*`; OBSERVED the order, and each file's length, 5 of 5 mounts).
const BOAT_LIQUIDS: [(&str, &str); 6] = [
    ("BALEFIRE", "_balefire"),
    ("CHOCOLATE", "_chocolate"),
    ("HONEY", "_honey"),
    ("LAVA", "_lava"),
    ("PLASMA", "_plasma"),
    ("WATER", ""),
];

/// The particle mappings a boat of `tags` adds while it is sailed (module docs; FACT
/// `FUN_14062e820`, the tag test `FUN_14062f470`): every boat's wading, then a `galleon`'s wake
/// and splash, or a `clipper`'s small splash.
#[must_use]
pub fn boat_mappings(tags: &[String]) -> EffectMappings {
    // Each group's name and file stem, `*` where the liquid's infix goes.
    let tagged = |tag: &str| tags.iter().any(|held| held == tag);
    let mut groups = vec![("ENVIRONMENT_WADING", "wading")];
    if tagged("galleon") {
        groups.extend([
            ("BOAT_WAKE", "waterWake*_01"),
            ("ENVIRONMENT_SPLASH", "splash*_01"),
        ]);
    } else if tagged("clipper") {
        groups.push(("ENVIRONMENT_SPLASH", "splash_small*_01"));
    }
    let particles = groups
        .into_iter()
        .flat_map(|(name, stem)| {
            BOAT_LIQUIDS
                .iter()
                .map(move |(liquid, infix)| ParticleMapping {
                    name: format!("$VFX_{name}_{liquid}"),
                    effect: format!("Particles/character_boat_{}.pkfx", stem.replace('*', infix)),
                    colors: None,
                })
        })
        .collect();
    EffectMappings {
        particles,
        sounds: Vec::new(),
    }
}

/// The delta of 0x1CA that takes a sailed boat's particle mappings from `was` to `now`, after the
/// player's own `first` (module docs), and the map's size after.
///
/// # Errors
///
/// [`BuildError`] when the delta does not fit the client's class, a bug here.
pub fn boat_change(
    first: u64,
    was: &EffectMappings,
    now: &EffectMappings,
) -> Result<Delta, BuildError> {
    let mut delta = Delta::new(EFFECTS)?;
    let end = first + now.particles.len() as u64;
    for (key, mapping) in (first..).zip(&now.particles) {
        delta.insert_entry(2, key, particle(mapping))?;
    }
    for key in end..first + was.particles.len() as u64 {
        delta.remove_entry(2, key)?;
    }
    delta.map_count(2, end)?;
    Ok(delta)
}

/// A particle mapping as the client's `ParticleEffectMapping`.
fn particle(mapping: &ParticleMapping) -> Val {
    let mut obj = Obj::new()
        .with(0, Val::Str(mapping.name.clone()))
        .with(1, Val::Str(mapping.effect.clone()));
    if let Some([first, second]) = mapping.colors {
        obj.put(
            0,
            2,
            Val::Obj(
                Obj::new()
                    .with(0, Val::Color(first))
                    .with(1, Val::Color(second)),
            ),
        );
    }
    Val::Obj(obj)
}

/// A sound mapping as the client's `SoundEffectMapping`.
fn sound(mapping: &SoundMapping) -> Val {
    let mut obj = Obj::new()
        .with(0, Val::Str(mapping.name.clone()))
        .with(1, Val::Str(mapping.sound.clone()));
    if !mapping.rtpcs.is_empty() {
        obj.put(
            0,
            2,
            Val::List(
                mapping
                    .rtpcs
                    .iter()
                    .map(|(name, value)| {
                        Val::Obj(
                            Obj::new()
                                .with(0, Val::Str(name.clone()))
                                .with(1, Val::F32(*value)),
                        )
                    })
                    .collect(),
            ),
        );
    }
    Val::Obj(obj)
}

/// The attachments component of a player wearing a skin of `parts`, head scale `head_scale` and
/// effect mappings `effects` (module docs).
///
/// # Errors
///
/// [`BuildError`] when the body does not fit the client's class, a bug here.
pub fn attachments_body(
    parts: &[Part],
    head_scale: Option<f32>,
    effects: &EffectMappings,
) -> Result<Body, BuildError> {
    let mut body = Body::new(ATTACHMENTS)?;
    body.set(1, Val::List(parts.iter().map(Part::whole).collect()))?;
    if let Some(scale) = head_scale {
        body.set(2, Val::F32(scale))?;
    }
    body.set(
        3,
        Val::Obj(
            Obj::new()
                .with(
                    0,
                    Val::List(effects.particles.iter().map(particle).collect()),
                )
                .with(1, Val::List(effects.sounds.iter().map(sound).collect())),
        ),
    )?;
    Ok(body)
}

/// The effect mappings component of `mappings`, in order: field 2 the particle mappings and
/// field 3 the sound mappings, each a map keyed from 0 (module docs).
///
/// # Errors
///
/// [`BuildError`] when the body does not fit the client's class, a bug here.
pub fn effects_body(mappings: &[&EffectMappings]) -> Result<Body, BuildError> {
    let mut body = Body::new(EFFECTS)?;
    let particles = mappings.iter().flat_map(|m| &m.particles).map(particle);
    let sounds = mappings.iter().flat_map(|m| &m.sounds).map(sound);
    body.set(2, Val::Map((0..).zip(particles).collect()))?;
    body.set(3, Val::Map((0..).zip(sounds).collect()))?;
    Ok(body)
}

/// The costume component: field 1 each class's worn skin (`worn`, empty for none), field 2 each
/// class's secondary skins (module docs).
///
/// # Errors
///
/// [`BuildError`] when the body does not fit the client's class, a bug here.
pub fn costume_body(
    profile: &PlayerProfile,
    worn: impl Fn(i64) -> String,
) -> Result<Body, BuildError> {
    let (names, secondary) = costume_fields(profile, worn);
    let mut body = Body::new(COSTUME)?;
    body.set(1, Val::List(names))?;
    body.set(2, Val::List(secondary))?;
    Ok(body)
}

/// The elements of 0x1AC's fields 1 and 2, one per class.
fn costume_fields(profile: &PlayerProfile, worn: impl Fn(i64) -> String) -> (Vec<Val>, Vec<Val>) {
    let classes = (0..CLASS_COUNT).filter_map(|class| i64::try_from(class).ok());
    let names = classes.clone().map(|class| Val::Str(worn(class))).collect();
    let secondary = classes
        .map(|class| {
            let list = profile
                .secondary
                .get(&class)
                .into_iter()
                .flatten()
                .map(|name| Val::Str(name.clone()))
                .collect();
            Val::Obj(Obj::new().with(0, Val::List(list)))
        })
        .collect();
    (names, secondary)
}

/// The delta of 0x1AC between `before` and `after`, whose worn skins `worn_before` and
/// `worn_after` give: each class's element that changed; `None` when none did.
///
/// # Errors
///
/// [`BuildError`] when the delta does not fit the client's class, a bug here.
pub fn costume_change(
    before: &PlayerProfile,
    worn_before: impl Fn(i64) -> String,
    after: &PlayerProfile,
    worn_after: impl Fn(i64) -> String,
) -> Result<Option<Vec<u8>>, BuildError> {
    let (names_before, secondary_before) = costume_fields(before, worn_before);
    let (names, secondary) = costume_fields(after, worn_after);
    let mut delta = Delta::new(COSTUME)?;
    let count = CLASS_COUNT as u64;
    for (class, (was, now)) in names_before.iter().zip(&names).enumerate() {
        if was != now {
            delta.set_index(1, count, class as u64, now.clone())?;
        }
    }
    for (class, (was, now)) in secondary_before.iter().zip(&secondary).enumerate() {
        if was != now {
            delta.set_index(2, count, class as u64, now.clone())?;
        }
    }
    Ok((!delta.is_empty()).then(|| delta.encode()))
}

/// The secondary skins of a class after `name` (of group `group`) is put on: the one of its group
/// replaced, then it at the end (FACT, `FUN_140728aa0`).
#[must_use]
pub fn with_secondary(
    current: &[String],
    name: &str,
    group: &str,
    group_of: impl Fn(&str) -> Option<String>,
) -> Vec<String> {
    let mut list: Vec<String> = current
        .iter()
        .filter(|held| *held != name && group_of(held).as_deref() != Some(group))
        .cloned()
        .collect();
    list.push(name.to_owned());
    list
}

#[cfg(test)]
mod tests {
    use libretrv_content::tables::SkinPart;
    use libretrv_entity::{Change, ComponentView};

    use super::*;

    fn skin(class: i64, part: &str, particles: usize) -> Skin {
        Skin {
            skeleton: "zq.skeleton.gr2".into(),
            parts: vec![SkinPart {
                model: part.into(),
                attach_point: "AP_chest".into(),
                extra: String::new(),
                scale: 1.0,
                flag: true,
                priorities: Vec::new(),
            }],
            head_scale: Some(0.5),
            class: Some(class),
            level_skin: false,
            name_key: "$zq".into(),
            effects: EffectMappings {
                particles: (0..particles)
                    .map(|n| ParticleMapping {
                        name: format!("$VFX_ZQ_{n}"),
                        effect: format!("zq_{n}.pkfx"),
                        colors: Some([1, 2]),
                    })
                    .collect(),
                sounds: Vec::new(),
            },
            creatures: Vec::new(),
        }
    }

    fn costumes() -> Costumes {
        let dodge = EffectMappings {
            particles: Vec::new(),
            sounds: vec![SoundMapping {
                name: "$SFX_ZQ_DODGE".into(),
                sound: "zq_dodge".into(),
                rtpcs: vec![("zq_pitch".into(), 0.5)],
            }],
        };
        let bomb = |name: &str| SecondarySkin {
            effects: EffectMappings {
                particles: vec![ParticleMapping {
                    name: "$VFX_ZQ_BOMB".into(),
                    effect: format!("{name}.pkfx"),
                    colors: None,
                }],
                sounds: Vec::new(),
            },
            name_key: format!("${name}"),
            group: "basic_bomb".into(),
        };
        Costumes::from_parts(
            [
                ("zq_lvl1".to_owned(), skin(1, "C_P_zq_torso", 0)),
                ("zq_pirate".to_owned(), skin(1, "C_P_zq_pirate", 2)),
                ("zq_other".to_owned(), skin(2, "C_P_zq_other", 0)),
            ]
            .into(),
            [
                ("zq_bomb_lava".to_owned(), bomb("zq_bomb_lava")),
                ("zq_bomb_ice".to_owned(), bomb("zq_bomb_ice")),
            ]
            .into(),
            [(1, dodge)].into(),
        )
    }

    #[test]
    fn a_costume_of_the_class_is_worn_and_brings_its_mappings() {
        let costumes = costumes();
        let mut profile = PlayerProfile::new("Zq", 1, [0.0; 3]);
        assert!(costumes.chosen(&profile, 1).is_none());
        profile.costumes.insert(1, "zq_pirate".into());
        let (name, skin) = costumes.chosen(&profile, 1).unwrap();
        assert_eq!(name, "zq_pirate");
        // Another class's skin is not worn.
        profile.costumes.insert(2, "zq_pirate".into());
        assert!(costumes.chosen(&profile, 2).is_none());
        // The class's own mappings, the skin's, then the secondary skins'.
        profile.secondary.insert(1, vec!["zq_bomb_ice".into()]);
        let mappings = costumes.mappings(&profile, 1, Some(skin));
        let body = effects_body(&mappings).unwrap().encode();
        let view = ComponentView::parse(EFFECTS, &body).unwrap();
        assert!(view.notes().is_empty(), "{:?}", view.notes());
        let Some(Val::Map(particles)) = view.get(0, 2) else {
            panic!("no particles");
        };
        assert_eq!(
            particles.iter().map(|(key, _)| *key).collect::<Vec<_>>(),
            [0, 1, 2]
        );
        let Some(Val::Map(sounds)) = view.get(0, 3) else {
            panic!("no sounds");
        };
        assert_eq!(sounds.len(), 1);
        // 0x178: the parts, the head's scale and the skin's mappings.
        let parts: Vec<Part> = skin
            .parts
            .iter()
            .map(|part| {
                let mut found = Part::at(&part.attach_point);
                found.blueprint.clone_from(&part.model);
                found
            })
            .collect();
        let body = attachments_body(&parts, skin.head_scale, &skin.effects)
            .unwrap()
            .encode();
        let view = ComponentView::parse(ATTACHMENTS, &body).unwrap();
        assert!(view.notes().is_empty(), "{:?}", view.notes());
        assert!(matches!(view.get(0, 1), Some(Val::List(parts)) if parts.len() == 1));
        assert_eq!(view.get(0, 2), Some(Val::F32(0.5)));
    }

    #[test]
    fn a_costume_change_patches_its_class_alone() {
        let before = PlayerProfile::new("Zq", 1, [0.0; 3]);
        let mut after = before.clone();
        after.costumes.insert(1, "zq_pirate".into());
        after.secondary.insert(1, vec!["zq_bomb_ice".into()]);
        let worn = |profile: &PlayerProfile| {
            let profile = profile.clone();
            move |class: i64| profile.costumes.get(&class).cloned().unwrap_or_default()
        };
        let body = costume_body(&after, worn(&after)).unwrap().encode();
        let view = ComponentView::parse(COSTUME, &body).unwrap();
        assert!(view.notes().is_empty(), "{:?}", view.notes());
        assert!(matches!(view.get(0, 1), Some(Val::List(names)) if names.len() == CLASS_COUNT));
        let change = costume_change(&before, worn(&before), &after, worn(&after))
            .unwrap()
            .unwrap();
        let delta = ComponentView::parse_delta(COSTUME, &change).unwrap();
        assert_eq!(
            delta.patch(0, 1).unwrap().entries,
            [(1, Change::Update(Val::Str("zq_pirate".into())))]
        );
        assert_eq!(delta.patch(0, 2).unwrap().entries.len(), 1);
        assert_eq!(
            costume_change(&after, worn(&after), &after, worn(&after)).unwrap(),
            None
        );
    }

    #[test]
    fn a_secondary_skin_replaces_the_one_of_its_group() {
        let costumes = costumes();
        let group = |name: &str| costumes.secondary(name).map(|found| found.group.clone());
        let held = vec!["zq_bomb_lava".to_owned(), "zq_unknown".to_owned()];
        assert_eq!(
            with_secondary(&held, "zq_bomb_ice", "basic_bomb", group),
            ["zq_unknown", "zq_bomb_ice"]
        );
        assert_eq!(
            costumes.skin_names().collect::<Vec<_>>(),
            ["zq_lvl1", "zq_other", "zq_pirate"]
        );
    }
}
