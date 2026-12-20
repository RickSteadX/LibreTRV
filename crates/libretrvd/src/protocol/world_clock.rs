//! The world's clock as an entry sends it: the world's age in seconds, and the day and the hour
//! the client's sky shows from it.

use libretrv_codec::{F32Bits, F64Bits, Message, RawMessage};
use libretrv_content::binfab::{self, Field};
use libretrv_entity::{ObjectBuilder, Val};

use super::wire;
use super::world_data::WORLD_DEFINITION_CLASS;

/// The seconds of a world day: f1 of both forms (480.0 in every entry; the
/// constructor's default, the static int at `0x1413663a4`).
pub const WORLD_DAY_SECONDS: f64 = 480.0;

/// The world definition's field that holds the clock (the definition's visitor).
const CLOCK_FIELD: u64 = 9;

/// The clock's class in the world definition (constructor `0x14094e240`).
const CLOCK_CLASS: &str = "class_14094e240";

/// Why a body here is never refused.
const IN_SCHEMA: &str = "the clock's fields are in the component schema, of their types";

/// A world's time: its age in seconds since it began.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldTime {
    /// The world's age in seconds, which its clock reads.
    pub age: f64,
}

impl WorldTime {
    /// The world day the sky shows: floor(age/480 + 0.5).
    #[must_use]
    pub fn day(self) -> i32 {
        (self.age / WORLD_DAY_SECONDS + 0.5).floor() as i32
    }

    /// The hour the sky shows, 0 to 24: (12 + 24 * frac(age/480)) mod 24, noon at age 0 (module
    /// docs).
    #[must_use]
    pub fn hour(self) -> f64 {
        (12.0 + 24.0 * (self.age / WORLD_DAY_SECONDS).fract()).rem_euclid(24.0)
    }

    /// A world definition holding this time as its clock, f9, alone.
    fn definition(self) -> Vec<u8> {
        let mut clock = ObjectBuilder::new(CLOCK_CLASS).expect(IN_SCHEMA);
        clock
            .set(0, Val::F64(self.age))
            .and_then(|clock| clock.set(1, Val::F64(WORLD_DAY_SECONDS)))
            .and_then(|clock| clock.set(2, Val::Int(i64::from(self.day()))))
            .and_then(|clock| clock.set(3, Val::F64(self.hour())))
            .and_then(|clock| clock.set(4, Val::F64(1.0)))
            .expect(IN_SCHEMA);
        let mut world = ObjectBuilder::new(WORLD_DEFINITION_CLASS).expect(IN_SCHEMA);
        world.set(CLOCK_FIELD, clock.into_val()).expect(IN_SCHEMA);
        world.encode()
    }
}

/// `WORLD_004DBA16 {0: world, 1: {0: age, 1: 480.0, 2: day, 3: hour}}`, `world`
/// the world's id on the wire; the day left out at 0, as the official encoder did.
#[must_use]
pub fn world_clock(world: i64, time: WorldTime) -> RawMessage {
    let day = time.day();
    wire::World004dba16 {
        unknown_0: Some(world),
        unknown_1: Some(wire::Exe008c7ce0 {
            unknown_0: Some(F64Bits::from_f64(time.age)),
            unknown_1: Some(F32Bits::from_f32(WORLD_DAY_SECONDS as f32)),
            unknown_2: (day != 0).then_some(day),
            unknown_3: Some(F64Bits::from_f64(time.hour())),
            ..Default::default()
        }),
        ..Default::default()
    }
    .to_raw()
}

/// The world definition `world` with its clock, f9, at `time`: the captured hub's
/// replaced, a definition without one given one; every other field as it was. `None` when the
/// definition does not read as a binfab object.
#[must_use]
pub fn with_world_time(world: &[u8], time: WorldTime) -> Option<Vec<u8>> {
    let clock = time.definition();
    let ours = binfab::parse_sections(&clock);
    let value = ours.sections.first()?.get(CLOCK_FIELD)?.clone();
    let mut doc = binfab::parse_sections(world);
    if doc.failure.is_some() {
        return None;
    }
    let fields = &mut doc.sections.first_mut()?.fields;
    match fields.iter_mut().find(|field| field.number == CLOCK_FIELD) {
        Some(field) => field.value = value,
        None => {
            let at = fields
                .iter()
                .position(|field| field.number > CLOCK_FIELD)
                .unwrap_or(fields.len());
            let field = Field {
                number: CLOCK_FIELD,
                value,
            };
            fields.insert(at, field);
        }
    }
    Some(binfab::encode_document(&doc))
}

#[cfg(test)]
mod tests {
    use libretrv_entity::ObjectView;

    use super::*;

    #[test]
    fn day_and_hour_follow_age() {
        // Three entries of the new-account capture: age, day, hour.
        for (age, day, hour) in [
            (2_606.072_855, 5, 22.303_643),
            (3_003.433_356, 6, 18.171_668),
            (18.394_31, 0, 12.919_715),
        ] {
            let time = WorldTime { age };
            assert_eq!(time.day(), day);
            assert!((time.hour() - hour).abs() < 1e-5, "{}", time.hour());
        }
    }

    #[test]
    fn replaces_only_clock_definition() {
        let mut world = ObjectBuilder::new(WORLD_DEFINITION_CLASS).unwrap();
        world.set(0, Val::I64(-42)).unwrap();
        world.set(10, Val::Str("hub".into())).unwrap();
        let bare = world.encode();
        let time = WorldTime { age: 747.0 };
        let clocked = with_world_time(&bare, time).unwrap();
        let later = with_world_time(&clocked, WorldTime { age: 960.0 }).unwrap();
        for (bytes, age) in [(&clocked, 747.0), (&later, 960.0)] {
            let view = ObjectView::parse(WORLD_DEFINITION_CLASS, bytes).unwrap();
            assert_eq!(view.get(0, 0), Some(Val::I64(-42)));
            assert_eq!(view.get(0, 10), Some(Val::Str("hub".into())));
            let Some(Val::Obj(clock)) = view.get(0, CLOCK_FIELD) else {
                panic!("no clock");
            };
            let time = WorldTime { age };
            assert_eq!(clock.get(0, 0), Some(&Val::F64(age)));
            assert_eq!(clock.get(0, 2), Some(&Val::Int(i64::from(time.day()))));
            assert_eq!(clock.get(0, 3), Some(&Val::F64(time.hour())));
        }
    }
}
