//! Players built by troved (PLAN.md, milestone A): each player's own entity made from the game's
//! data, troved's records and troved's rules, with no captured profile.
//!
//! The entity carries the components the official server gives an own player ([`OWN_COMPONENTS`],
//! in its order and with its section counts on the wire; OBSERVED structure of the s1b own entity).
//! Each is built with [`trove_entity::Body`], which takes only fields the client's class has in
//! the type it reads; a field left out keeps the client's constructor default (FACT,
//! docs/research/protocol-map/encoding.md section 3). The builder sets:
//!
//! | Component | Fields | Source |
//! |---|---|---|
//! | 0x2E transform | 0 position, 6 rotation | the player's place and facing |
//! | 0x50 model rig | 0 skeleton, 1 parts | the class prefab's skeleton and the skin of its level ([`trove_content::tables::class_look`], [`trove_content::tables::skin`]) |
//! | 0x52 animation player | 0 animation set | the class prefab's field 5 |
//! | 0x14 class progression | 0 level per class, 2 active class, 3 starter class chosen, 4 owned per class | troved's records |
//! | 0x02 health | 22 current health, 5 current energy | full: the stats' maximum health and energy |
//! | 0x0E stats | 0 base stats | troved's base array ([`BaseStats`]) |
//!
//! Every other component goes out with all its fields at the client's defaults: an END per
//! section. The head (0xDC) in particular takes the client's default head, hair and eyes (FACT,
//! symptom.md section 2). FACT behind the choices: actions need current health above zero
//! (`FUN_1408cfd90`); the HUD shows the level from 0x14 field 0 and ownership from field 4
//! (symptom.md section 4); maximum health and energy are stats 2 and 3 computed from 0x0E
//! (section 3); the class switch writes the class's skeleton into 0x50 and its animation set into
//! 0x52 (entities.md section 7).

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use tracing::error;
use trove_codec::RawMessage;
use trove_content::Install;
use trove_content::tables::{self, ClassLook, Skin};
use trove_entity::{Body, BuildError, EntityBuilder, Obj, Val};

use super::{CapturedEntryContent, EntryContext, OwnIds, PlayerProfile, WorldEntryContent};
use crate::protocol;
use crate::world::classes::CLASS_NUMBERS;

/// The components of an own player, in the official server's order, each with its section count
/// on the wire (OBSERVED, the s1b own entity; types and counts only). 0x00 is the entity's own
/// fields, not a registered component.
pub const OWN_COMPONENTS: [(u64, usize); 130] = [
    (0x0, 3),
    (0x2e, 1),
    (0x10, 1),
    (0x196, 1),
    (0x192, 1),
    (0x194, 1),
    (0x1c0, 1),
    (0x120, 1),
    (0x368, 1),
    (0x374, 1),
    (0x3aa, 1),
    (0x6a, 1),
    (0x24, 1),
    (0x58, 2),
    (0x22, 1),
    (0x10c, 1),
    (0x1ea, 1),
    (0x1ec, 1),
    (0x24c, 1),
    (0x38, 1),
    (0x26, 1),
    (0x36, 1),
    (0x52, 1),
    (0x50, 1),
    (0x60, 1),
    (0x84, 1),
    (0x5e, 1),
    (0x7a, 2),
    (0x1b6, 1),
    (0x96, 1),
    (0xa6, 1),
    (0x248, 2),
    (0x14, 1),
    (0x23a, 1),
    (0x1c4, 1),
    (0xa8, 1),
    (0xda, 1),
    (0xdc, 1),
    (0xe2, 2),
    (0xf2, 1),
    (0xf4, 1),
    (0xf6, 1),
    (0xf8, 1),
    (0x390, 1),
    (0x82e, 1),
    (0x2aa, 2),
    (0x2ca, 1),
    (0x1bc, 1),
    (0x102, 1),
    (0x112, 1),
    (0x114, 1),
    (0x126, 1),
    (0x372, 1),
    (0x148, 1),
    (0x150, 1),
    (0x1ac, 1),
    (0x178, 1),
    (0x188, 1),
    (0x190, 1),
    (0xd4, 1),
    (0x1ca, 1),
    (0xa2, 1),
    (0x1cc, 1),
    (0x66, 1),
    (0x1f2, 1),
    (0x1fe, 1),
    (0x202, 1),
    (0x214, 1),
    (0x22e, 1),
    (0x250, 1),
    (0x252, 1),
    (0x258, 1),
    (0x122, 1),
    (0x27a, 1),
    (0x272, 1),
    (0x290, 1),
    (0x2a4, 1),
    (0x2b2, 1),
    (0x2b4, 1),
    (0x40, 1),
    (0x2c0, 1),
    (0x2c2, 1),
    (0x36e, 1),
    (0x360, 1),
    (0x2d4, 1),
    (0x2d8, 1),
    (0x2d6, 1),
    (0x268, 1),
    (0x2e8, 1),
    (0x2f0, 1),
    (0x308, 1),
    (0xc, 1),
    (0xe, 1),
    (0x2, 1),
    (0xa, 1),
    (0x2a, 1),
    (0x312, 1),
    (0x31e, 1),
    (0x328, 1),
    (0x33a, 1),
    (0xb8, 1),
    (0x346, 1),
    (0x348, 1),
    (0x350, 1),
    (0x354, 2),
    (0x35c, 1),
    (0x366, 1),
    (0x37c, 1),
    (0x380, 1),
    (0x38c, 1),
    (0x398, 1),
    (0x3a0, 1),
    (0x3a8, 1),
    (0x3c4, 1),
    (0x3d2, 1),
    (0x3de, 1),
    (0x7d6, 1),
    (0x7e8, 1),
    (0x7fe, 1),
    (0x802, 1),
    (0x80a, 1),
    (0x82a, 1),
    (0x82c, 1),
    (0x842, 1),
    (0x848, 1),
    (0x84e, 1),
    (0x2b8, 1),
    (0x3f2, 1),
    (0x83e, 1),
    (0x844, 1),
];

/// The entries of the per-class vectors of 0x14: the exe's class enum has 18 classes.
const CLASS_COUNT: usize = 18;
/// The stat types of 0x0E's base array (entities.md section 5).
pub const STAT_COUNT: usize = 47;
/// Stat 2, MaxHealth, and stat 3, MaxEnergy.
const MAX_HEALTH: usize = 2;
const MAX_ENERGY: usize = 3;
/// The kind byte of a player entity (OBSERVED: the own entity's).
const PLAYER_KIND: u8 = 0;
/// The level a newly owned class starts at.
pub const START_LEVEL: i64 = 1;

/// troved's base stats: the 47 values of 0x0E field 0. The official array is one constant for
/// every player (OBSERVED on 90) that no install file holds, so troved chooses its own.
#[derive(Clone, PartialEq)]
pub struct BaseStats(pub [f32; STAT_COUNT]);

impl BaseStats {
    /// The client constructor's array (stats 11, 12, 24, 45 and 46 at 1, FACT `FUN_1408f5610`)
    /// with `max_health` and `max_energy`.
    #[must_use]
    pub fn new(max_health: f32, max_energy: f32) -> Self {
        let mut stats = [0.0; STAT_COUNT];
        for multiplier in [11, 12, 24, 45, 46] {
            stats[multiplier] = 1.0;
        }
        stats[MAX_HEALTH] = max_health;
        stats[MAX_ENERGY] = max_energy;
        Self(stats)
    }

    /// troved's choice (PROVISIONAL until docs/research/protocol-map/player-build.md says which
    /// stats the client reads for itself): the constructor's array with maximum health 1,000 and
    /// maximum energy 100.
    #[must_use]
    pub fn troved() -> Self {
        Self::new(1000.0, 100.0)
    }

    /// The maximum health.
    #[must_use]
    pub fn max_health(&self) -> f32 {
        self.0[MAX_HEALTH]
    }

    /// The maximum energy.
    #[must_use]
    pub fn max_energy(&self) -> f32 {
        self.0[MAX_ENERGY]
    }
}

impl fmt::Debug for BaseStats {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let set = self.0.iter().filter(|v| **v != 0.0).count();
        write!(f, "BaseStats({set} of {STAT_COUNT} set)")
    }
}

/// A class's body: its look and the skins it names.
#[derive(Debug, Clone)]
pub struct ClassBody {
    /// The class prefab's look.
    pub look: ClassLook,
    /// The skins its levels name, by name.
    pub skins: BTreeMap<String, Skin>,
}

/// Why the builder cannot load.
#[derive(Debug, thiserror::Error)]
pub enum PlayerBuilderError {
    /// A class prefab or skin is missing or unreadable.
    #[error("{path}: {why}")]
    Content {
        /// The install path.
        path: String,
        /// What is wrong.
        why: String,
    },
    /// A body does not fit the client's class (a bug in the builder).
    #[error("building component: {0}")]
    Build(#[from] BuildError),
}

/// Builds players' own entities (module docs).
#[derive(Debug, Clone)]
pub struct PlayerBuilder {
    classes: BTreeMap<i64, ClassBody>,
    stats: BaseStats,
}

impl PlayerBuilder {
    /// The builder for the classes of [`CLASS_NUMBERS`], read from `install`, with `stats`.
    ///
    /// # Errors
    ///
    /// [`PlayerBuilderError::Content`] when a class prefab or one of its skins is missing or does
    /// not read.
    pub fn load(install: &Install, stats: BaseStats) -> Result<Self, PlayerBuilderError> {
        let read = |path: String| {
            install
                .read(&path)
                .map_err(|e| PlayerBuilderError::Content {
                    path: path.clone(),
                    why: e.to_string(),
                })
                .map(|data| (path, data))
        };
        let mut classes = BTreeMap::new();
        for (number, stem) in CLASS_NUMBERS {
            let (path, data) = read(format!("{}/{stem}.binfab", tables::CLASS_DIR))?;
            let look = tables::class_look(&data).ok_or_else(|| PlayerBuilderError::Content {
                path,
                why: "no skeleton or animation set".into(),
            })?;
            let mut skins = BTreeMap::new();
            for name in look.skins.values() {
                let (path, data) = read(format!("{}/{name}.binfab", tables::SKIN_DIR))?;
                let skin = tables::skin(&data).ok_or_else(|| PlayerBuilderError::Content {
                    path,
                    why: "no skeleton".into(),
                })?;
                skins.insert(name.clone(), skin);
            }
            classes.insert(number, ClassBody { look, skins });
        }
        Ok(Self { classes, stats })
    }

    /// A builder of these classes (wire number to body) and stats, for tests.
    #[must_use]
    pub fn from_parts(classes: BTreeMap<i64, ClassBody>, stats: BaseStats) -> Self {
        Self { classes, stats }
    }

    /// The base stats.
    #[must_use]
    pub fn stats(&self) -> &BaseStats {
        &self.stats
    }

    /// The player's own entity, as `WORLD_LOCAL_PLAYER_LOADED` field 2 carries it.
    ///
    /// # Errors
    ///
    /// [`BuildError`] when a body does not fit the client's class, which is a bug here.
    pub fn own(&self, profile: &PlayerProfile, ids: &OwnIds) -> Result<Vec<u8>, BuildError> {
        let id = i64::try_from(ids.entity).unwrap_or(i64::MAX);
        let mut entity = EntityBuilder::new(PLAYER_KIND, id);
        for (wire, sections) in OWN_COMPONENTS {
            match wire {
                0x00 => {
                    entity.push_raw(wire, entity_section(&profile.name));
                }
                0x2e => {
                    entity.push(&transform(profile.position, profile.facing)?);
                }
                0x50 => match self.rig(profile.active_class)? {
                    Some(rig) => {
                        entity.push(&rig);
                    }
                    None => {
                        entity.push_raw(wire, ends(sections));
                    }
                },
                0x52 => match self.classes.get(&profile.active_class) {
                    Some(class) => {
                        let mut body = Body::new(0x52)?;
                        body.set(0, Val::Str(class.look.animation_set.clone()))?;
                        entity.push(&body);
                    }
                    None => {
                        entity.push_raw(wire, ends(sections));
                    }
                },
                0x14 => {
                    entity.push(&class_progress(profile)?);
                }
                0x02 => {
                    entity.push(&self.health()?);
                }
                0x0e => {
                    let mut body = Body::new(0x0e)?;
                    body.set(
                        0,
                        Val::List(self.stats.0.iter().map(|v| Val::F32(*v)).collect()),
                    )?;
                    entity.push(&body);
                }
                _ => {
                    entity.push_raw(wire, ends(sections));
                }
            }
        }
        Ok(entity.assemble())
    }

    /// The model rig of `class` at the start level: the class's skeleton and the parts of its
    /// skin; `None` for a class the builder lacks.
    fn rig(&self, class: i64) -> Result<Option<Body>, BuildError> {
        let Some(body) = self.classes.get(&class) else {
            return Ok(None);
        };
        let level = u64::try_from(START_LEVEL).unwrap_or(1);
        let parts = body
            .look
            .skin_at(level)
            .and_then(|name| body.skins.get(name))
            .map(|skin| skin.parts.as_slice())
            .unwrap_or_default();
        let mut rig = Body::new(0x50)?;
        rig.set(0, Val::Str(body.look.skeleton.clone()))?;
        rig.set(
            1,
            Val::Map(
                parts
                    .iter()
                    .enumerate()
                    .map(|(i, part)| {
                        let mut obj = Obj::new()
                            .with(0, Val::Str(part.model.clone()))
                            .with(1, Val::Str(part.attach_point.clone()))
                            .with(2, Val::Str(part.extra.clone()))
                            .with(3, Val::F32(part.scale))
                            .with(5, Val::Bool(part.flag));
                        if !part.priorities.is_empty() {
                            let mut priorities = Obj::new();
                            for (num, value) in &part.priorities {
                                priorities.put(0, *num, Val::Int(*value));
                            }
                            obj.put(0, 6, Val::Obj(priorities));
                        }
                        (i as u64, Val::Obj(obj))
                    })
                    .collect(),
            ),
        )?;
        Ok(Some(rig))
    }

    /// Full health and energy.
    fn health(&self) -> Result<Body, BuildError> {
        let mut body = Body::new(0x02)?;
        body.set(22, Val::F64(f64::from(self.stats.max_health())))?;
        body.set(5, Val::F32(self.stats.max_energy()))?;
        Ok(body)
    }
}

/// Why a shared entry and the builder do not go together.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BuiltEntryError {
    /// The entry file carries the captured own entity (`troveps-world-entry/1`).
    #[error(
        "the entry file is a troveps-world-entry/1 file, which carries its owner's whole profile; \
         world.player: built takes the troveps-world-entry/2 file, which has none"
    )]
    NotShared,
    /// The starter class is not one the builder has.
    #[error("the starter class {0} is not one of the builder's classes")]
    UnknownStarter(i64),
}

/// A world entry from a shared entry file (`troveps-world-entry/2`) whose players troved builds
/// ([`PlayerBuilder`]): every player gets the shared messages with troved's values filled in, and
/// its own entity built for it as field 2 of its `WORLD_LOCAL_PLAYER_LOADED`. Nothing of a captured
/// profile reaches any player, so it may be served beyond loopback.
///
/// The other players are shown through troved's minimal entity for now
/// ([`WorldEntryContent::others_view`] is `None`).
pub struct BuiltEntryContent {
    shared: Arc<CapturedEntryContent>,
    players: Arc<PlayerBuilder>,
    starter_class: i64,
}

impl fmt::Debug for BuiltEntryContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BuiltEntryContent")
            .field("shared", &self.shared)
            .field("players", &self.players.classes.len())
            .field("starter_class", &self.starter_class)
            .finish()
    }
}

impl BuiltEntryContent {
    /// The entry of `shared` with players built by `players`, new ones starting in
    /// `starter_class` (a wire number).
    ///
    /// # Errors
    ///
    /// [`BuiltEntryError::NotShared`] for a `troveps-world-entry/1` file;
    /// [`BuiltEntryError::UnknownStarter`] for a class the builder lacks.
    pub fn new(
        shared: Arc<CapturedEntryContent>,
        players: Arc<PlayerBuilder>,
        starter_class: i64,
    ) -> Result<Self, BuiltEntryError> {
        if !shared.is_shared() {
            return Err(BuiltEntryError::NotShared);
        }
        if !players.classes.contains_key(&starter_class) {
            return Err(BuiltEntryError::UnknownStarter(starter_class));
        }
        Ok(Self {
            shared,
            players,
            starter_class,
        })
    }

    /// The builder.
    #[must_use]
    pub fn players(&self) -> &PlayerBuilder {
        &self.players
    }

    /// The profile of an entry troved did not fill in: no name, the starter class, standing on
    /// the spawn block.
    fn fallback(&self, entry: &EntryContext) -> PlayerProfile {
        let [x, y, z] = entry.spawn_point;
        #[allow(clippy::cast_precision_loss)]
        let position = [x as f32 + 0.5, y as f32, z as f32 + 0.5];
        PlayerProfile::new("", self.starter_class, position)
    }
}

impl WorldEntryContent for BuiltEntryContent {
    fn map_data(&self, entry: &EntryContext) -> Vec<RawMessage> {
        self.shared.map_data(entry)
    }

    fn world_data(&self, entry: &EntryContext) -> Vec<RawMessage> {
        self.shared.world_data(entry)
    }

    fn player_loaded(&self, entry: &EntryContext) -> Vec<RawMessage> {
        let fallback;
        let profile = match &entry.profile {
            Some(profile) => profile,
            None => {
                fallback = self.fallback(entry);
                &fallback
            }
        };
        let own = self
            .players
            .own(profile, &entry.own_ids())
            .unwrap_or_else(|build| {
                // The builder's bodies are checked by its tests; this is a bug.
                error!(%build, "the player's own entity could not be built");
                Vec::new()
            });
        self.shared.player_loaded_with(entry, own)
    }

    fn highest_entity_id(&self) -> u64 {
        self.shared.highest_entity_id()
    }

    fn map_columns(&self) -> Vec<RawMessage> {
        self.shared.map_columns()
    }

    fn player_health(&self) -> Option<f64> {
        Some(f64::from(self.players.stats.max_health()))
    }

    fn starter_class(&self) -> Option<i64> {
        Some(self.starter_class)
    }
}

/// `sections` ENDs: a body with every field at the client's default.
fn ends(sections: usize) -> Vec<u8> {
    vec![0x1e; sections]
}

/// The transform: position and facing.
fn transform(position: [f32; 3], yaw: f32) -> Result<Body, BuildError> {
    let mut body = Body::new(0x2e)?;
    body.set(0, Val::Floats(position.to_vec()))?;
    body.set(6, Val::Floats(protocol::yaw_quaternion(yaw).to_vec()))?;
    Ok(body)
}

/// The class progression: the active class, every owned class at the start level and marked
/// owned, the starter class chosen.
fn class_progress(profile: &PlayerProfile) -> Result<Body, BuildError> {
    let mut levels = vec![Val::Int(0); CLASS_COUNT];
    let mut owned = vec![Val::Int(0); CLASS_COUNT];
    for class in profile.owned_classes.iter().chain([&profile.active_class]) {
        if let Some(index) = usize::try_from(*class).ok().filter(|i| *i < CLASS_COUNT) {
            levels[index] = Val::Int(START_LEVEL);
            owned[index] = Val::Int(1);
        }
    }
    let mut body = Body::new(0x14)?;
    body.set(0, Val::List(levels))?;
    body.set(2, Val::Int(profile.active_class))?;
    body.set(3, Val::Bool(false))?;
    body.set(4, Val::List(owned))?;
    Ok(body)
}

/// The entity's own fields (type 0x00, three sections): the name in section 1 field 2 (OBSERVED),
/// everything else at the client's defaults. PROVISIONAL until the entity class's layout is read
/// (docs/research/protocol-map/player-build.md).
fn entity_section(name: &str) -> Vec<u8> {
    let mut out = vec![0x1e];
    // Section 1, field 2: a string (binfab nibble 8): token zigzag((2 << 3) | 4) = 0x28.
    out.push(0x28);
    trove_content::varint::write_uleb(name.len() as u64, &mut out);
    out.extend_from_slice(name.as_bytes());
    out.push(0x1e);
    out.push(0x1e);
    out
}

#[cfg(test)]
mod tests {
    use trove_content::binfab::{self, Value};
    use trove_content::tables::SkinPart;

    use super::*;

    fn knight() -> ClassBody {
        let part = |model: &str, point: &str| SkinPart {
            model: model.into(),
            attach_point: point.into(),
            extra: String::new(),
            scale: 1.0,
            flag: true,
            priorities: vec![(0, 2), (1, 2), (2, 3)],
        };
        ClassBody {
            look: ClassLook {
                skeleton: "zq_medium.skeleton.gr2".into(),
                animation_set: "zq_medium.gsf".into(),
                starter_items: vec!["equipment/starterweapon_zq.prefab".into()],
                skins: [(1, "zq_lvl1".to_owned())].into(),
            },
            skins: [(
                "zq_lvl1".to_owned(),
                Skin {
                    skeleton: "zq_medium.skeleton.gr2".into(),
                    parts: vec![
                        part("C_P_zq_torso", "AP_chest"),
                        part("C_P_zq_L_hand", "AP_l_hand"),
                    ],
                },
            )]
            .into(),
        }
    }

    fn builder() -> PlayerBuilder {
        PlayerBuilder::from_parts([(0, knight())].into(), BaseStats::new(1000.0, 100.0))
    }

    fn component<'e>(entity: &'e binfab::Entity<&[u8]>, wire: u64) -> binfab::Document<'e> {
        let doc = binfab::parse_sections(entity.component(wire).expect("component"));
        assert!(doc.is_complete(), "{wire:#x}");
        doc
    }

    /// The user's install (`TROVE_INSTALL`, else `<workspace>/Trove/Games/Trove/Live`), if there.
    fn install() -> Option<Install> {
        let root = std::env::var_os("TROVE_INSTALL").map_or_else(
            || {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .ancestors()
                    .nth(2)
                    .map(|workspace| workspace.join("Trove/Games/Trove/Live"))
            },
            |root| Some(std::path::PathBuf::from(root)),
        )?;
        if !root.join("manifest.txt").is_file() {
            eprintln!("no Trove install at {}: skipped", root.display());
            return None;
        }
        Some(Install::open(root).expect("the install opens"))
    }

    #[test]
    fn every_class_builds_from_the_install() {
        let Some(install) = install() else { return };
        let players = PlayerBuilder::load(&install, BaseStats::troved()).expect("loads");
        for (number, stem) in CLASS_NUMBERS {
            let profile = PlayerProfile::new("Zq", number, [63.5, 91.0, 64.5]);
            let ids = OwnIds {
                entity: 9,
                embedded: Vec::new(),
            };
            let blob = players
                .own(&profile, &ids)
                .unwrap_or_else(|e| panic!("{stem}: {e}"));
            // The client's rules: alive, level, body, animation (trove_entity::rules).
            assert_eq!(trove_entity::rules::check_own_player(&blob), [], "{stem}");
            let entity = binfab::parse_entity(&blob).expect(stem);
            let rig = component(&entity, 0x50);
            let root = rig.root().unwrap();
            assert!(
                root.str(0).is_some_and(|s| s.ends_with(".skeleton.gr2")),
                "{stem}"
            );
            let Some(Value::Map { entries, .. }) = root.get(1) else {
                panic!("{stem}: no parts");
            };
            assert!(!entries.is_empty(), "{stem}");
            let animation = component(&entity, 0x52);
            assert!(
                animation
                    .root()
                    .unwrap()
                    .str(0)
                    .is_some_and(|s| s.ends_with(".gsf")),
                "{stem}"
            );
        }
    }

    #[test]
    fn a_built_player_has_every_component_in_order() {
        let profile = PlayerProfile::new("Zq Player", 0, [63.5, 91.0, 64.5]).facing(1.0);
        let ids = OwnIds {
            entity: 77,
            embedded: Vec::new(),
        };
        let blob = builder().own(&profile, &ids).unwrap();
        let entity = binfab::parse_entity(&blob).unwrap();
        assert_eq!((entity.kind, entity.id), (PLAYER_KIND, 77));
        let wires: Vec<u64> = entity.components.iter().map(|(w, _)| *w).collect();
        let expected: Vec<u64> = OWN_COMPONENTS.iter().map(|(w, _)| *w).collect();
        assert_eq!(wires, expected);
        // Every component parses whole and has its sections.
        for (wire, sections) in OWN_COMPONENTS {
            let doc = component(&entity, wire);
            assert_eq!(doc.sections.len(), sections, "{wire:#x}");
        }
        assert_eq!(trove_entity::rules::check_own_player(&blob), []);
        // Nothing of a captured profile: the head is the client's default.
        assert_eq!(entity.component(0xdc), Some(&[0x1e][..]));
    }

    #[test]
    fn the_player_is_alive_with_full_health_and_energy() {
        // Actions need current health above zero (FACT, FUN_1408cfd90); full means the stats'
        // maximum.
        let profile = PlayerProfile::new("Zq", 0, [0.0, 0.0, 0.0]);
        let ids = OwnIds {
            entity: 5,
            embedded: Vec::new(),
        };
        let blob = builder().own(&profile, &ids).unwrap();
        let entity = binfab::parse_entity(&blob).unwrap();
        let health = component(&entity, 0x02);
        let root = health.root().unwrap();
        assert_eq!(root.get(22), Some(&Value::Fixed64(1000.0f64.to_bits())));
        assert_eq!(root.get(5), Some(&Value::Fixed32(100.0f32.to_bits())));
        let stats = component(&entity, 0x0e);
        let base = stats.root().unwrap().items(0).unwrap();
        assert_eq!(base.len(), STAT_COUNT);
        assert_eq!(base[MAX_HEALTH], Value::Fixed32(1000.0f32.to_bits()));
        assert_eq!(base[11], Value::Fixed32(1.0f32.to_bits()));
    }

    #[test]
    fn the_class_shows_its_level_ownership_and_body() {
        let profile = PlayerProfile::new("Zq", 0, [0.0, 0.0, 0.0]).with_owned([4]);
        let ids = OwnIds {
            entity: 5,
            embedded: Vec::new(),
        };
        let blob = builder().own(&profile, &ids).unwrap();
        let entity = binfab::parse_entity(&blob).unwrap();
        let class = component(&entity, 0x14);
        let root = class.root().unwrap();
        assert_eq!(root.get(2).and_then(Value::as_zigzag), Some(0));
        for field in [0, 4] {
            let values: Vec<i64> = root
                .items(field)
                .unwrap()
                .iter()
                .map(|v| v.as_zigzag().unwrap())
                .collect();
            assert_eq!(values.len(), CLASS_COUNT);
            for (class, value) in values.iter().enumerate() {
                assert_eq!(
                    *value,
                    i64::from([0, 4].contains(&class)),
                    "field {field} class {class}"
                );
            }
        }
        // The rig: the class's skeleton and its level-1 skin's parts.
        let rig = component(&entity, 0x50);
        let root = rig.root().unwrap();
        assert_eq!(root.str(0), Some("zq_medium.skeleton.gr2"));
        let Some(Value::Map { entries, .. }) = root.get(1) else {
            panic!("parts");
        };
        assert_eq!(entries.len(), 2);
        let animation = component(&entity, 0x52);
        assert_eq!(animation.root().unwrap().str(0), Some("zq_medium.gsf"));
        // The name, in the entity's own section.
        let own = binfab::parse_sections(entity.component(0x00).unwrap());
        assert!(own.is_complete());
        assert_eq!(own.sections[1].str(2), Some("Zq"));
    }
}
