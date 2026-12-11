//! Conveyances that put their rider in a form on foot (data/conveyance_forms.yaml): a mount whose
//! ride gives a polymorph and a no-ride rather than a saddle, the mount's ground speed or the
//! row's, and a throw on the left mouse button ([`BASIC_ABILITY`]), its cooldown started at the
//! mount.
//!
//! - At load ([`ConveyanceForms::apply`]) the row's polymorph takes the whole look of its
//!   `look_of` prefab, as the client's copy of a 0x1AA f16 takes it (FACT `FUN_14072add0`;
//!   [`Polymorph::copying`]), its scale effect its factor, and the throw its bullet, speed,
//!   gravity and cooldown. [`ConveyanceForms::roots`] names the prefabs the content must load for
//!   them.
//! - The throw is a 0x72's, whose client draws its aim arc from its user, the rider, in the world
//!   on foot: its arc and its throw leave the user's `VFX_spawn` bone, else its feet (FACT
//!   `FUN_14029e0a0`, `FUN_140765830`, `FUN_14053b880`), so the arc drawn is the flight. Its client
//!   predicts nothing (f12 false): its owner is told of the bullet as anyone's, which carries the
//!   flight's pitch and 0xAE f14 so that the client turns its nose along the arc at each step
//!   (FACT `FUN_140786630`), and the throw draws nothing (`crate::ability_entities`,
//!   `crate::abilities`). Its use ends at the throw, as the client waits for a key of its look's
//!   animations that no form's look plays (FACT `FUN_1407aa970`, `FUN_1407aa750`). While it
//!   flies, the row's `marker` stands where it will land ([`MARKER_RISE`]) until its end.
//! - The left button shows no cooldown, so while the throw cools down, from the mount and from
//!   each throw, its rider wears the row's `cooldown_shown` effect, display-only, for exactly the
//!   time left ([`ConveyanceForms::cooldown_effect_of`], `crate::Registry::force_cooldown`): its
//!   prefab's duration is set to the longer of the two cooldowns, and a shorter one starts it as
//!   much before now, so that its end, the client's from the start it is told, is the cooldown's
//!   end. It goes at the form's end too.
//! - A look whose skeleton has no `AP_flag` has nowhere to hang its rider's banner, which the
//!   client would leave at the model's origin, so its polymorph hides the banner's slot while it
//!   holds ([`ConveyanceForms::hide_banners`],
//!   [`libretrv_content::tables::POLYMORPH_BANNER_HIDE`]); every player polymorph's skeleton has
//!   the bone (FACT, the install).
//! - The host (`libretrvd`'s world host) starts and ends the form; the engine holds its effects
//!   ([`crate::Registry::form_effects`]) and its forced cooldown
//!   ([`crate::Registry::force_cooldown`]).

use std::sync::LazyLock;

use libretrv_content::granny::{GrannyFile, Skeleton};
use libretrv_content::tables::{
    AbilityUses, EffectDetail, Modifier, Polymorph, Prefabs, ThrowPoint, ThrowPoints, prefab_key,
};
use serde::Deserialize;
use tracing::warn;

use crate::data::DataError;

const CONVEYANCE_FORMS_YAML: &str = include_str!("../../../data/conveyance_forms.yaml");

/// The steps' kind (0xB8 f0) of a form whose steps make no sound: with no step name of its own
/// (f7 f5) a step plays its kind's generic set, and 0 has none (FACT `FUN_140274e00`,
/// `FUN_140274c80`; 651 install prefabs hold it, `npc/crab_mana_opal` among them, whose
/// `crab.gsf` walks with `step` keys). Its jumps and landings keep their own names (f3, f4).
pub const SILENT_STEPS: i64 = 0;

/// The slot type a form's throw is bound at while it holds: BasicAbility, which the client's left
/// mouse button begins (FACT `FUN_1401ff4d0`: input 0x1C to 17). A ridden dragon's breath takes it
/// through its mount's 0xA0 f4 accessory, which maps 17 to its own 29 while the client rides (FACT
/// `FUN_140770ff0`, `FUN_140773250`); a form's client is on foot, so the binding of 17 itself goes
/// to the throw, the class's basic attack back at the form's end.
pub const BASIC_ABILITY: usize = 17;

/// The stat a form's `ground_speed` sets, MovementSpeed (FACT, the 0x0E stat list).
pub const MOVEMENT_SPEED: i64 = 8;

/// The bone a player's banner hangs at (FACT `FUN_1407c0df0`), which a form's look lacking it
/// hides ([`ConveyanceForms::hide_banners`]).
pub const BANNER_BONE: &str = "AP_flag";

/// How far over where a form's bullet will land its marker stands: the Worldender's reticle
/// draws 0.95 below its entity (FACT, its 0x2C f3), and the Shadow Tower's stood 1 over the floor
/// (OBSERVED 103-463 capture, 3 of 3).
pub const MARKER_RISE: f32 = 1.0;

/// data/conveyance_forms.yaml, read.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConveyanceForms {
    /// The rows, in file order.
    pub forms: Vec<ConveyanceForm>,
}

/// One conveyance form (module docs).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConveyanceForm {
    /// A short name for logs.
    pub key: String,
    /// The mount whose ride starts it.
    pub mount: String,
    /// Its MovementSpeed on the ground, over the Set its mount's kind-0 modifiers hold
    /// ([`ConveyanceForm::ground_modifiers`]); `None` keeps the mount's.
    #[serde(default)]
    pub ground_speed: Option<f32>,
    /// What its rider wears while it holds.
    pub form: Form,
    /// The throw on its rider's bar while it holds.
    pub throw: FormThrow,
    /// Seconds of the throw's cooldown started at the mount.
    pub cooldown_at_mount: f64,
}

/// What a form's rider wears.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Form {
    /// The 0x1AA its look goes on as.
    pub polymorph: String,
    /// The prefab whose look it copies (its s1 f16).
    pub look_of: String,
    /// The 0x300 it holds.
    pub no_ride: String,
    /// A 0x156 and its factor, when the form changes its size.
    #[serde(default)]
    pub scale: Option<FormScale>,
    /// Whether its steps make no sound, its jumps and landings still its look's
    /// ([`SILENT_STEPS`]).
    #[serde(default)]
    pub silent_steps: bool,
}

/// A form's size.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormScale {
    /// The 0x156 it goes on as.
    pub prefab: String,
    /// Its s1 f3.
    pub factor: f32,
}

/// A form's throw: the 0x72 item and its s1 fields.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormThrow {
    /// The install item it goes on the bar as, bound at [`BASIC_ABILITY`].
    pub prefab: String,
    /// f0.
    pub bullet: String,
    /// f1.
    pub speed: f32,
    /// f2.
    pub gravity: f32,
    /// f16, seconds.
    pub cooldown: f64,
    /// The ability entity that stands where its bullet will land while it flies (module docs).
    #[serde(default)]
    pub marker: Option<String>,
    /// What shows its cooldown while it runs (module docs).
    #[serde(default)]
    pub cooldown_shown: Option<CooldownShown>,
}

/// The display-only effect a form's rider wears while its throw cools down, and the HUD icon
/// and name it shows over the prefab's.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CooldownShown {
    /// An install effect with no modifiers.
    pub effect: String,
    /// Its s0 f16, the icon, over the prefab's.
    #[serde(default)]
    pub icon: Option<String>,
}

impl ConveyanceForms {
    /// The data file built into the binary.
    ///
    /// # Panics
    ///
    /// Never: its test reads it.
    pub fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<ConveyanceForms> = LazyLock::new(|| {
            ConveyanceForms::parse(CONVEYANCE_FORMS_YAML).expect("built-in conveyance forms")
        });
        &BUILTIN
    }

    /// The data of the file's text, its paths as [`prefab_key`]s.
    ///
    /// # Errors
    ///
    /// A [`DataError`] for a text that does not parse, an empty key or path, two rows of one key,
    /// mount, polymorph or throw, or a cooldown or speed of 0 or below.
    pub fn parse(text: &str) -> Result<Self, DataError> {
        let mut data: Self = serde_norway::from_str(text)
            .map_err(|error| DataError(format!("conveyance_forms.yaml: {error}")))?;
        let bad = |why: String| Err(DataError(format!("conveyance_forms.yaml: {why}")));
        for row in &mut data.forms {
            let form = &mut row.form;
            let throw = &mut row.throw;
            let scale = form.scale.as_mut().map(|scale| &mut scale.prefab);
            let marker = throw.marker.as_mut();
            let shown = throw.cooldown_shown.as_mut().map(|shown| &mut shown.effect);
            let paths = [
                &mut row.mount,
                &mut form.polymorph,
                &mut form.look_of,
                &mut form.no_ride,
                &mut throw.prefab,
                &mut throw.bullet,
            ];
            for path in paths.into_iter().chain(scale).chain(marker).chain(shown) {
                *path = prefab_key(path);
            }
        }
        for (at, row) in data.forms.iter().enumerate() {
            let (form, throw) = (&row.form, &row.throw);
            let empty = [&row.key, &row.mount, &form.polymorph, &form.look_of]
                .into_iter()
                .chain([&form.no_ride, &throw.prefab, &throw.bullet])
                .any(String::is_empty);
            if empty {
                return bad(format!("{}: an empty key or path", row.key));
            }
            let earlier = &data.forms[..at];
            if earlier.iter().any(|e| {
                e.key == row.key
                    || e.mount == row.mount
                    || e.form.polymorph == form.polymorph
                    || e.throw.prefab == throw.prefab
            }) {
                return bad(format!(
                    "{}: a second row of its key, mount, polymorph or throw",
                    row.key
                ));
            }
            let positive = [
                throw.cooldown,
                f64::from(throw.speed),
                row.cooldown_at_mount,
                row.ground_speed.map_or(1.0, f64::from),
            ];
            if positive.iter().any(|value| value.is_nan() || *value <= 0.0) {
                return bad(format!("{}: a cooldown or speed of 0 or below", row.key));
            }
        }
        Ok(data)
    }

    /// The row whose ride of `mount` starts it.
    #[must_use]
    pub fn of_mount(&self, mount: &str) -> Option<&ConveyanceForm> {
        let mount = prefab_key(mount);
        self.forms.iter().find(|row| row.mount == mount)
    }

    /// The row of `key`.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&ConveyanceForm> {
        self.forms.iter().find(|row| row.key == key)
    }

    /// The prefab whose look the polymorph at `prefab` copies, when a row's polymorph is there.
    #[must_use]
    pub fn look_of(&self, prefab: &str) -> Option<&str> {
        let row = self.forms.iter().find(|row| row.form.polymorph == prefab);
        row.map(|row| row.form.look_of.as_str())
    }

    /// The factor of the scale effect at `prefab`, when a row's is there.
    #[must_use]
    pub fn scale_of(&self, prefab: &str) -> Option<f32> {
        let scales = self.forms.iter().filter_map(|row| row.form.scale.as_ref());
        scales
            .into_iter()
            .find(|scale| scale.prefab == prefab)
            .map(|scale| scale.factor)
    }

    /// Whether `prefab` is a row's no-ride.
    #[must_use]
    pub fn is_no_ride(&self, prefab: &str) -> bool {
        self.forms.iter().any(|row| row.form.no_ride == prefab)
    }

    /// The throws of the rows.
    pub fn throws(&self) -> impl Iterator<Item = &str> {
        self.forms.iter().map(|row| row.throw.prefab.as_str())
    }

    /// Whether `path` is a row's throw.
    #[must_use]
    pub fn has_throw(&self, path: &str) -> bool {
        let path = prefab_key(path);
        self.throws().any(|throw| throw == path)
    }

    /// The marker of the row whose throw is at `path` (module docs).
    #[must_use]
    pub fn marker_of(&self, path: &str) -> Option<&str> {
        let path = prefab_key(path);
        let row = self.forms.iter().find(|row| row.throw.prefab == path)?;
        row.throw.marker.as_deref()
    }

    /// The effect that shows the cooldown of the throw at `path` (module docs).
    #[must_use]
    pub fn cooldown_effect_of(&self, path: &str) -> Option<&str> {
        let path = prefab_key(path);
        let row = self.forms.iter().find(|row| row.throw.prefab == path)?;
        Some(row.throw.cooldown_shown.as_ref()?.effect.as_str())
    }

    /// The row whose throw's cooldown the effect `prefab` shows.
    #[must_use]
    pub fn showing_cooldown(&self, prefab: &str) -> Option<&ConveyanceForm> {
        let prefab = prefab_key(prefab);
        self.forms.iter().find(|row| {
            let shown = row.throw.cooldown_shown.as_ref();
            shown.is_some_and(|shown| shown.effect == prefab)
        })
    }

    /// The look of the form whose effects include `effects`' polymorph, if one does: where its
    /// rider throws from ([`ConveyanceForms::throw_points`]).
    pub fn look_worn<'a>(&self, mut effects: impl Iterator<Item = &'a String>) -> Option<&str> {
        effects.find_map(|effect| self.look_of(effect))
    }

    /// `points` with each row's look's throw bone, read from `install` through the rig of its
    /// prefab in `prefabs` ([`ThrowPoints::of_rig`]): a look with no such bone throws from its
    /// feet (FACT `FUN_14053b880` gives a bone it lacks the model's origin). A look whose rig
    /// cannot be read is left out with a warning, its rider throwing from its class's bone.
    pub fn throw_points(
        &self,
        install: &libretrv_content::Install,
        prefabs: &Prefabs,
        points: &mut ThrowPoints,
    ) {
        for row in &self.forms {
            let look = &row.form.look_of;
            let rig = prefabs.get(look).and_then(|prefab| prefab.rig.as_deref());
            let point = rig.and_then(|rig| ThrowPoints::of_rig(install, &rig.skeleton, &rig.set));
            match point {
                Some(point) => {
                    let feet = ThrowPoint {
                        rest: [0.0; 3],
                        release: [0.0; 3],
                    };
                    points.insert_look(look, point.unwrap_or(feet));
                }
                None => {
                    warn!(form = %row.key, look_of = %look, "a conveyance form's look has no rig to throw from; its class's bone stands in");
                }
            }
        }
    }

    /// Each row's polymorph in `prefabs`, as [`ConveyanceForms::apply`] wrote it, hiding its
    /// rider's banner when its look's skeleton, read from `install`, has no [`BANNER_BONE`]: the
    /// client hangs a banner there and, without it, leaves it at the model's origin (FACT
    /// `FUN_1407c0df0`, `FUN_14053afe0`; [`libretrv_content::tables::POLYMORPH_BANNER_HIDE`]).
    /// A skeleton that cannot be read leaves the banner as it is, with a warning.
    pub fn hide_banners(&self, install: &libretrv_content::Install, prefabs: &mut Prefabs) {
        for row in &self.forms {
            let detail = (prefabs.get_mut(&row.form.polymorph))
                .and_then(|prefab| Some(&mut prefab.effect.as_mut()?.detail));
            let Some(EffectDetail::Polymorph(look)) = detail else {
                continue;
            };
            match has_bone(install, &look.skeleton, BANNER_BONE) {
                Ok(holds) => look.banner_hidden = !holds,
                Err(error) => {
                    warn!(form = %row.key, skeleton = %look.skeleton, %error, "a conveyance form's skeleton could not be read; its banner shown");
                }
            }
        }
    }

    /// The prefabs the rows need loaded: each polymorph, look, no-ride, scale, bullet, marker and
    /// cooldown effect.
    pub fn roots(&self) -> impl Iterator<Item = String> + '_ {
        self.forms.iter().flat_map(|row| {
            let form = &row.form;
            let scale = form.scale.iter().map(|scale| scale.prefab.clone());
            let marker = row.throw.marker.iter().cloned();
            let shown = row.throw.cooldown_shown.iter();
            let marker = marker.chain(shown.map(|shown| shown.effect.clone()));
            [
                &form.polymorph,
                &form.look_of,
                &form.no_ride,
                &row.throw.bullet,
            ]
            .into_iter()
            .cloned()
            .chain(scale)
            .chain(marker)
        })
    }

    /// The rows written into `abilities` and `prefabs` at load (module docs): the throw thrown at
    /// once, its user unslowed, at no cost and from no stack (ours). A row whose polymorph, look,
    /// scale or throw the content lacks, or of another kind, is left as it is with a warning.
    pub fn apply(&self, abilities: &mut AbilityUses, prefabs: &mut Prefabs) {
        for row in &self.forms {
            let form = &row.form;
            let look = (prefabs.get(&form.look_of))
                .and_then(|template| Polymorph::copying(&form.look_of, template));
            let look = look.map(|mut look| {
                if form.silent_steps {
                    look.footsteps = SILENT_STEPS;
                    look.sounds.steps.clear();
                }
                look
            });
            let detail = (prefabs.get_mut(&form.polymorph))
                .and_then(|prefab| Some(&mut prefab.effect.as_mut()?.detail));
            match (look, detail) {
                (Some(look), Some(detail @ EffectDetail::Polymorph(_))) => {
                    *detail = EffectDetail::Polymorph(look);
                }
                _ => {
                    warn!(form = %row.key, polymorph = %form.polymorph, look_of = %form.look_of, "a conveyance form's polymorph or look is not in the content; left as it is");
                }
            }
            if let Some(scale) = &form.scale {
                let detail = (prefabs.get_mut(&scale.prefab))
                    .and_then(|prefab| Some(&mut prefab.effect.as_mut()?.detail));
                match detail {
                    Some(EffectDetail::Resize { factor, .. }) => *factor = scale.factor,
                    _ => {
                        warn!(form = %row.key, scale = %scale.prefab, "a conveyance form's scale is no 0x156 of the content; left out");
                    }
                }
            }
            let throw = &row.throw;
            let changed = abilities.change_unpredicted_thrower(&throw.prefab, prefabs, |shot| {
                shot.bullet.clone_from(&throw.bullet);
                shot.speed = throw.speed;
                shot.gravity = throw.gravity;
                shot.cooldown = throw.cooldown;
                (shot.consumes, shot.slow, shot.cost, shot.charges) = (false, 1.0, 0.0, 1);
            });
            if !changed {
                warn!(form = %row.key, throw = %throw.prefab, "a conveyance form's throw is no 0x72 of the content; left as it is");
            }
            // The cooldown's effect lasts the longer cooldown (module docs).
            if let Some(shown) = &throw.cooldown_shown {
                let longer = row.cooldown_at_mount.max(throw.cooldown) as f32;
                let effect = prefabs
                    .get_mut(&shown.effect)
                    .and_then(|p| p.effect.as_mut());
                match effect {
                    Some(effect) => effect.base.duration = longer,
                    None => {
                        warn!(form = %row.key, effect = %shown.effect, "a conveyance form's cooldown effect is no effect of the content; none shown");
                    }
                }
            }
        }
    }
}

/// Whether the skeleton file `skeleton` of `install`'s models holds the bone `bone`.
fn has_bone(
    install: &libretrv_content::Install,
    skeleton: &str,
    bone: &str,
) -> Result<bool, String> {
    let data = (install.read(&format!("models/{skeleton}"))).map_err(|e| e.to_string())?;
    let file = GrannyFile::parse(&data).map_err(|e| e.to_string())?;
    let skeleton = Skeleton::read(&file).map_err(|e| e.to_string())?;
    Ok(skeleton.bone(bone).is_some())
}

impl ConveyanceForm {
    /// The ground modifiers of a ride of its mount, `mount`'s kind-0 ones, with its
    /// `ground_speed` as the amount of their Set of [`MOVEMENT_SPEED`], one added when they hold
    /// none (ours).
    #[must_use]
    pub fn ground_modifiers(&self, mut mount: Vec<Modifier>) -> Vec<Modifier> {
        const SET: i64 = 2;
        let Some(speed) = self.ground_speed else {
            return mount;
        };
        let set = |modifier: &&mut Modifier| modifier.stat == MOVEMENT_SPEED && modifier.op == SET;
        match mount.iter_mut().find(set) {
            Some(modifier) => modifier.amount = speed,
            None => mount.push(Modifier {
                stat: MOVEMENT_SPEED,
                op: SET,
                amount: speed,
                label: "ground_movespeed".to_owned(),
                flags: 51,
                depth_factor: 0.0,
                depth_mode: 0,
                added: 0.0,
            }),
        }
        mount
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dreadnought_mk4_rides_as_the_dreadnought_with_the_worldender() {
        let forms = ConveyanceForms::builtin();
        let row = forms.of_mount("collections/mount/mechquad_alien").unwrap();
        assert_eq!(row.key, "dreadnought_mk4");
        assert_eq!(row.form.look_of, "npc/shadowtitan/dreadnought");
        assert_eq!(
            forms.look_of("effects/effect_polymorph"),
            Some("npc/shadowtitan/dreadnought")
        );
        assert!(forms.is_no_ride("abilities/dinotamer/passive_effect_disable_mount"));
        let throw = &row.throw;
        assert_eq!(throw.prefab, "abilities/adventurer/bomb");
        assert_eq!(
            throw.bullet,
            "abilities/npc/shadowtitan/dreadnought_worldender_projectile"
        );
        assert_eq!((throw.speed, throw.gravity), (29.0, -20.0));
        assert_eq!((throw.cooldown, row.cooldown_at_mount), (60.0, 60.0));
        assert_eq!(row.ground_speed, Some(65.0));
        let reticle = "abilities/npc/shadowtitan/dreadnought_worldender_effect_vfx";
        assert_eq!(forms.marker_of(&throw.prefab), Some(reticle));
        assert!(forms.has_throw("abilities/adventurer/bomb"));
        assert!(forms.roots().any(|root| root == reticle));
        let timer = "abilities/mods_01/candybarbarian/emergency_snack_cooldown_timer_buff";
        assert_eq!(forms.cooldown_effect_of(&throw.prefab), Some(timer));
        assert_eq!(
            forms.showing_cooldown(timer).map(|row| row.key.as_str()),
            Some("dreadnought_mk4")
        );
        assert!(forms.roots().any(|root| root == timer));
        // The row's ground speed over the mount's Set, the rest kept.
        let modifier = |stat, op, amount| Modifier {
            stat,
            op,
            amount,
            label: String::new(),
            flags: 3,
            depth_factor: 0.0,
            depth_mode: 0,
            added: 0.0,
        };
        let ground = row.ground_modifiers(vec![modifier(8, 2, 90.0), modifier(9, 1, 1.0)]);
        let amounts: Vec<_> = ground.iter().map(|m| (m.stat, m.op, m.amount)).collect();
        assert_eq!(amounts, [(8, 2, 65.0), (9, 1, 1.0)]);
        // A second row of the same mount is refused.
        let text = CONVEYANCE_FORMS_YAML.replace("forms:\n", "");
        let twice = format!("forms:\n{text}{text}");
        assert!(ConveyanceForms::parse(&twice).is_err());
    }
}
