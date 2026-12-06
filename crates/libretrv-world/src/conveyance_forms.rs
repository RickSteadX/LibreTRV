//! Conveyances that put their rider in a form on foot (data/conveyance_forms.yaml): a mount whose
//! ride gives a polymorph and a no-ride rather than a saddle, and a launcher in place of a class
//! ability, its cooldown started at the mount.
//!
//! - At load ([`ConveyanceForms::apply`]) the row's polymorph takes the whole look of its
//!   `look_of` prefab, as the client's copy of a 0x1AA f16 takes it (FACT `FUN_14072add0`;
//!   [`Polymorph::copying`]), its scale effect its factor, and the launcher its bullet, arc,
//!   cooldown, bone and life. [`ConveyanceForms::roots`] names the prefabs the content must load
//!   for them.
//! - The host (`libretrvd`'s world host) starts and ends the form; the engine holds its effects
//!   ([`crate::Registry::form_effects`]) and its forced cooldown
//!   ([`crate::Registry::force_cooldown`]).

use std::sync::LazyLock;

use libretrv_content::tables::{AbilityUses, EffectDetail, Polymorph, Prefabs, prefab_key};
use serde::Deserialize;
use tracing::warn;

use crate::data::DataError;

const CONVEYANCE_FORMS_YAML: &str = include_str!("../../../data/conveyance_forms.yaml");

/// The class bar's slot types a launcher may stand in for: the primary, the first and second
/// abilities and the basic attack (ours).
pub const FORM_SLOT_TYPES: [usize; 4] = [1, 2, 3, 17];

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
    /// What its rider wears while it holds.
    pub form: Form,
    /// The launcher on its rider's bar while it holds.
    pub launcher: FormLauncher,
    /// Seconds of the launcher's cooldown started at the mount.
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

/// A form's launcher: the 0x222 item and its s1 fields.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FormLauncher {
    /// The install item it goes on the bar as.
    pub prefab: String,
    /// The class item's slot type it stands in for ([`FORM_SLOT_TYPES`]).
    pub slot_type: usize,
    /// f1.
    pub bullet: String,
    /// f3.
    pub speed: f32,
    /// f4.
    pub gravity: f32,
    /// f11.
    pub lift: f32,
    /// f6, seconds.
    pub cooldown: f32,
    /// f8.
    pub bone: String,
    /// f16, seconds.
    pub life: f32,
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
    /// mount, polymorph or launcher, a slot type not of [`FORM_SLOT_TYPES`], or a cooldown, speed
    /// or life of 0 or below.
    pub fn parse(text: &str) -> Result<Self, DataError> {
        let mut data: Self = serde_norway::from_str(text)
            .map_err(|error| DataError(format!("conveyance_forms.yaml: {error}")))?;
        let bad = |why: String| Err(DataError(format!("conveyance_forms.yaml: {why}")));
        for row in &mut data.forms {
            let form = &mut row.form;
            let launcher = &mut row.launcher;
            let scale = form.scale.as_mut().map(|scale| &mut scale.prefab);
            let paths = [
                &mut row.mount,
                &mut form.polymorph,
                &mut form.look_of,
                &mut form.no_ride,
                &mut launcher.prefab,
                &mut launcher.bullet,
            ];
            for path in paths.into_iter().chain(scale) {
                *path = prefab_key(path);
            }
        }
        for (at, row) in data.forms.iter().enumerate() {
            let (form, launcher) = (&row.form, &row.launcher);
            let empty = [&row.key, &row.mount, &form.polymorph, &form.look_of]
                .into_iter()
                .chain([&form.no_ride, &launcher.prefab, &launcher.bullet])
                .any(String::is_empty);
            if empty {
                return bad(format!("{}: an empty key or path", row.key));
            }
            let earlier = &data.forms[..at];
            if earlier.iter().any(|e| {
                e.key == row.key
                    || e.mount == row.mount
                    || e.form.polymorph == form.polymorph
                    || e.launcher.prefab == launcher.prefab
            }) {
                return bad(format!(
                    "{}: a second row of its key, mount, polymorph or launcher",
                    row.key
                ));
            }
            if !FORM_SLOT_TYPES.contains(&launcher.slot_type) {
                return bad(format!(
                    "{}: slot type {} is none of 1, 2, 3, 17",
                    row.key, launcher.slot_type
                ));
            }
            let positive = [
                f64::from(launcher.cooldown),
                f64::from(launcher.speed),
                f64::from(launcher.life),
                row.cooldown_at_mount,
            ];
            if positive.iter().any(|value| value.is_nan() || *value <= 0.0) {
                return bad(format!(
                    "{}: a cooldown, speed or life of 0 or below",
                    row.key
                ));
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

    /// The launchers of the rows.
    pub fn launchers(&self) -> impl Iterator<Item = &str> {
        self.forms.iter().map(|row| row.launcher.prefab.as_str())
    }

    /// The prefabs the rows need loaded: each polymorph, look, no-ride, scale and bullet.
    pub fn roots(&self) -> impl Iterator<Item = String> + '_ {
        self.forms.iter().flat_map(|row| {
            let form = &row.form;
            let scale = form.scale.iter().map(|scale| scale.prefab.clone());
            [
                &form.polymorph,
                &form.look_of,
                &form.no_ride,
                &row.launcher.bullet,
            ]
            .into_iter()
            .cloned()
            .chain(scale)
        })
    }

    /// The rows written into `abilities` and `prefabs` at load (module docs). A row whose
    /// polymorph, look, scale or launcher the content lacks, or of another kind, is left as it
    /// is with a warning.
    pub fn apply(&self, abilities: &mut AbilityUses, prefabs: &mut Prefabs) {
        for row in &self.forms {
            let form = &row.form;
            let look = (prefabs.get(&form.look_of))
                .and_then(|template| Polymorph::copying(&form.look_of, template));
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
            let launcher = &row.launcher;
            let changed = abilities.change_launcher(&launcher.prefab, prefabs, |shot| {
                shot.bullet.clone_from(&launcher.bullet);
                shot.speed = launcher.speed;
                shot.gravity = launcher.gravity;
                shot.lift = launcher.lift;
                shot.cooldown = launcher.cooldown;
                shot.bone.clone_from(&launcher.bone);
                shot.life = Some(launcher.life);
            });
            if !changed {
                warn!(form = %row.key, launcher = %launcher.prefab, "a conveyance form's launcher is no 0x222 of the content; left as it is");
            }
        }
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
        let launcher = &row.launcher;
        assert_eq!(
            launcher.bullet,
            "abilities/npc/shadowtitan/dreadnought_worldender_projectile"
        );
        assert_eq!(
            (launcher.speed, launcher.gravity, launcher.lift),
            (29.0, -20.0, 1.73)
        );
        assert_eq!((launcher.cooldown, row.cooldown_at_mount), (60.0, 60.0));
        assert!(launcher.life >= 4.0);
        // A second row of the same mount, or a slot type off the class bar, is refused.
        let text = CONVEYANCE_FORMS_YAML.replace("forms:\n", "");
        let twice = format!("forms:\n{text}{text}");
        assert!(ConveyanceForms::parse(&twice).is_err());
        let off = CONVEYANCE_FORMS_YAML.replace("slot_type: 3", "slot_type: 29");
        assert!(ConveyanceForms::parse(&off).is_err());
    }
}
