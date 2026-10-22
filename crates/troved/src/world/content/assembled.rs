//! The shared hub entry and the generic profile together ([`AssembledEntryContent`]).

use std::fmt;
use std::sync::Arc;

use trove_codec::RawMessage;

use super::{
    CapturedEntryContent, ComponentStubs, EntryContext, OtherView, OtherViewError, OwnIds,
    PlayerProfile, ProfileTemplate, WorldEntryContent,
};

/// Why an entry file and a profile template do not go together.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AssembledError {
    /// The entry file carries the captured own entity (`troveps-world-entry/1`).
    #[error(
        "the entry file is a troveps-world-entry/1 file, which carries its owner's whole profile; \
         a profile template goes with the troveps-world-entry/2 file trovecap profile-template \
         wrote beside it"
    )]
    NotShared,
    /// The two were cut from different captures.
    #[error(
        "the profile template and the entry file come from different captures (their own entity \
         ids differ); use the pair trovecap profile-template wrote together"
    )]
    Mismatch,
    /// The template cannot be shown to the other players ([`OtherView::new`]).
    #[error(transparent)]
    Others(#[from] OtherViewError),
}

/// A world entry from a shared entry file (`troveps-world-entry/2`) and a [`ProfileTemplate`]:
/// every player gets the shared messages with troved's values filled in, and its own entity
/// rendered from the template ([`ProfileTemplate::render_own`]) as field 2 of its
/// `WORLD_LOCAL_PLAYER_LOADED`, with its entity id, name, class, position and fresh ids for the
/// abilities ([`EntryContext::embedded_ids`]).
///
/// Everything but the own entity comes from the shared file. The player's health is the
/// template's ([`ProfileTemplate::max_health`]), and the template's starter class makes classes
/// owned ([`WorldEntryContent::starter_class`]). The other players see each player through the
/// template's [`OtherView`], its private components cut to the strangers' stubs when
/// [`AssembledEntryContent::with_stubs`] gives them ([`WorldEntryContent::others_entity`]; the
/// social id stays the template's), and a class switch as the view's ability bar, the starter's
/// whatever the class, and its class component
/// ([`WorldEntryContent::class_change_components`]).
pub struct AssembledEntryContent {
    shared: Arc<CapturedEntryContent>,
    profile: Arc<ProfileTemplate>,
    others: Arc<OtherView>,
}

impl fmt::Debug for AssembledEntryContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AssembledEntryContent")
            .field("shared", &self.shared)
            .field("profile", &self.profile)
            .field("others", &self.others)
            .finish()
    }
}

impl AssembledEntryContent {
    /// The entry of `shared` completed by `profile`.
    ///
    /// # Errors
    ///
    /// [`AssembledError::NotShared`] for a `troveps-world-entry/1` file;
    /// [`AssembledError::Mismatch`] when the template names another captured own entity than the
    /// entry file; [`AssembledError::Others`] when the template cannot be shown to the other
    /// players.
    pub fn new(
        shared: Arc<CapturedEntryContent>,
        profile: Arc<ProfileTemplate>,
    ) -> Result<Self, AssembledError> {
        if !shared.is_shared() {
            return Err(AssembledError::NotShared);
        }
        if shared.own_entity() != profile.captured_own() {
            return Err(AssembledError::Mismatch);
        }
        let others = Arc::new(OtherView::new(&profile, None)?);
        Ok(Self {
            shared,
            profile,
            others,
        })
    }

    /// This entry with the other players' view of each player cut to `stubs` (the strangers'
    /// bodies `trovecap entity-census` found) where the template's form is not one of them.
    ///
    /// # Errors
    ///
    /// [`AssembledError::Others`] when the template cannot be shown to the other players.
    pub fn with_stubs(mut self, stubs: &ComponentStubs) -> Result<Self, AssembledError> {
        self.others = Arc::new(OtherView::new(&self.profile, Some(stubs))?);
        Ok(self)
    }

    /// The shared entry.
    #[must_use]
    pub fn shared(&self) -> &CapturedEntryContent {
        &self.shared
    }

    /// The profile template.
    #[must_use]
    pub fn profile(&self) -> &ProfileTemplate {
        &self.profile
    }

    /// How the other players see each player.
    #[must_use]
    pub fn others(&self) -> &OtherView {
        &self.others
    }

    /// The profile of an entry troved did not fill in: no name, the starter class, standing on
    /// the spawn block.
    fn fallback(&self, entry: &EntryContext) -> PlayerProfile {
        let [x, y, z] = entry.spawn_point;
        #[allow(clippy::cast_precision_loss)]
        let position = [x as f32 + 0.5, y as f32, z as f32 + 0.5];
        PlayerProfile::new("", self.profile.starter_class(), position)
    }
}

impl WorldEntryContent for AssembledEntryContent {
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
        let own = self.profile.render_own(profile, &entry.own_ids());
        self.shared.player_loaded_with(entry, own)
    }

    fn highest_entity_id(&self) -> u64 {
        self.shared.highest_entity_id()
    }

    fn map_columns(&self) -> Vec<RawMessage> {
        self.shared.map_columns()
    }

    fn player_health(&self) -> Option<f64> {
        self.profile.max_health()
    }

    fn embedded_entities(&self) -> usize {
        self.profile.embedded()
    }

    fn starter_class(&self) -> Option<i64> {
        Some(self.profile.starter_class())
    }

    fn others_entity(
        &self,
        profile: &PlayerProfile,
        ids: &OwnIds,
        _social_id: i64,
    ) -> Option<Vec<u8>> {
        Some(self.others.render(profile, ids))
    }

    fn class_change_components(
        &self,
        profile: &PlayerProfile,
        ids: &OwnIds,
    ) -> Option<Vec<(u64, Vec<u8>)>> {
        self.others.class_change(profile.active_class, ids)
    }
}

/// A synthetic shared entry and generic profile for the tests of other modules: made-up bodies
/// only.
#[cfg(test)]
pub(crate) mod testing {
    use trove_codec::generated::p1_103_455 as wire;
    use trove_codec::typed::Message;
    use trove_codec::{RawField, RawMessage};

    use super::super::others::testing as stubs;
    use super::super::profile::testing as profile;
    use super::super::spawns::testing::base64;
    use super::*;

    /// A line of an entry file holding `message` of `phase`, `extra` added to its record.
    pub(crate) fn line(phase: &str, message: &RawMessage, extra: &str) -> String {
        format!(
            r#"{{"type":"message","phase":"{phase}","type_id":"0x{:08X}","bytes":"{}"{extra}}}"#,
            message.type_id,
            base64(&message.encode().unwrap())
        )
    }

    /// A shared entry: `WORLD_DATA`, then the own `WORLD_LOCAL_PLAYER_LOADED` without field 2,
    /// marked as the template's, and a message after it.
    pub(crate) fn shared_lines(own: u64) -> Vec<String> {
        let data = RawMessage {
            type_id: wire::WorldData::TYPE_ID,
            fields: vec![RawField::int(0, -81_000)],
        };
        let loaded = RawMessage {
            type_id: wire::WorldLocalPlayerLoaded::TYPE_ID,
            fields: vec![RawField::uint(0, own), RawField::uint(3, 1)],
        };
        let after = RawMessage {
            type_id: wire::WorldPermissionState::TYPE_ID,
            fields: vec![RawField::uint(0, 10_000_001)],
        };
        vec![
            format!(
                r#"{{"type":"meta","format":"troveps-world-entry/2","own_entity":{own},"complete":true,"own_entity_source":"profile-template"}}"#
            ),
            line(
                "world_data",
                &data,
                r#","subst":[{"field":0,"kind":"world"}]"#,
            ),
            line(
                "player_loaded",
                &loaded,
                r#","subst":[{"field":0,"kind":"entity"}],"own_entity":"template""#,
            ),
            line(
                "player_loaded",
                &after,
                r#","subst":[{"field":0,"kind":"account"}]"#,
            ),
            r#"{"type":"end","messages":3}"#.to_owned(),
        ]
    }

    /// The shared entry of the synthetic templates' capture ([`shared_lines`]), which also takes
    /// players troved builds.
    pub(crate) fn shared_entry() -> Arc<CapturedEntryContent> {
        let (_dir, path) = profile::write(&shared_lines(profile::CAPTURED_OWN));
        Arc::new(CapturedEntryContent::load(&path).unwrap())
    }

    /// The synthetic generic profile whose kept component holds `marker`, on its shared entry,
    /// its others' view cut to the stub file of `stubs` (`(component, body, modal)`).
    pub(crate) fn content(
        marker: &'static [u8],
        stubs: &[(u64, Vec<u8>, bool)],
    ) -> AssembledEntryContent {
        AssembledEntryContent::new(shared_entry(), Arc::new(profile::template(marker)))
            .unwrap()
            .with_stubs(&stubs::stubs(stubs))
            .unwrap()
    }
}

#[cfg(test)]
mod tests {
    use trove_codec::generated::p1_103_455 as wire;
    use trove_codec::typed::Message;
    use trove_codec::{RawField, RawValue};
    use trove_content::binfab;
    use trove_store::WorldKind;

    use super::super::profile::testing;
    use super::testing::{line, shared_lines};
    use super::*;
    use crate::protocol;

    const MARKER: &[u8] = b"zq.template.marker.assembled";

    fn shared(lines: &[String]) -> Result<CapturedEntryContent, super::super::CapturedError> {
        let (_dir, path) = testing::write(lines);
        CapturedEntryContent::load(&path)
    }

    fn entry(entity: u64) -> EntryContext {
        EntryContext::new(
            3,
            "hub",
            WorldKind::Hub,
            7,
            900_000_000_000_077,
            entity,
            [4, 90, -6],
        )
    }

    #[test]
    fn players_get_the_shared_entry_and_their_own_entity() {
        let shared = Arc::new(shared(&shared_lines(testing::CAPTURED_OWN)).unwrap());
        assert!(shared.is_shared());
        assert!(
            shared
                .summary()
                .to_string()
                .contains("own entity from a profile template")
        );
        // Without a template, the own WORLD_LOCAL_PLAYER_LOADED has no field 2.
        let bare = shared.player_loaded(&entry(500));
        assert!(bare[0].field(2).is_none());
        assert_eq!(shared.player_health(), None);

        let template = Arc::new(testing::template(MARKER));
        let content = AssembledEntryContent::new(Arc::clone(&shared), template).unwrap();
        assert_eq!(content.embedded_entities(), 3);
        assert_eq!(content.starter_class(), Some(testing::STARTER));
        assert_eq!(content.player_health(), Some(testing::HEALTH));
        assert_eq!(content.highest_entity_id(), testing::CAPTURED_OWN);

        let mut blobs = Vec::new();
        for (entity, name, class, ids) in [
            (500, "Zq Alice", 1, vec![7_001, 7_002, 7_003]),
            (501, "Zq Bob", 6, vec![7_004, 7_005, 7_006]),
        ] {
            let context = entry(entity).with_profile(
                PlayerProfile::new(name, class, [4.5, 90.0, -5.5]),
                ids.clone(),
            );
            let loaded = content.player_loaded(&context);
            assert_eq!(loaded.len(), 2);
            assert_eq!(
                protocol::parse_local_player_loaded(&loaded[0]),
                Some(entity)
            );
            let numbers: Vec<u32> = loaded[0].fields.iter().map(|f| f.num).collect();
            assert_eq!(numbers, [0, 2, 3], "field 2 between the others");
            let RawValue::Bytes(blob) = &loaded[0].field(2).unwrap().value else {
                panic!("field 2 is no bytes");
            };
            let own = binfab::parse_entity(blob).unwrap();
            assert_eq!(own.id, i64::try_from(entity).unwrap());
            let named = binfab::parse_sections(own.component(0x00).unwrap());
            assert_eq!(named.sections[1].get(2).unwrap().as_str(), Some(name));
            let classes = binfab::parse_sections(own.component(0x14).unwrap());
            assert_eq!(
                classes.root().unwrap().get(2).unwrap().as_zigzag(),
                Some(class)
            );
            assert!(blob.windows(MARKER.len()).any(|w| w == MARKER));
            blobs.push(blob.clone());
            // The message after it is the shared one.
            assert_eq!(loaded[1].type_id, wire::WorldPermissionState::TYPE_ID);
        }
        assert_ne!(blobs[0], blobs[1]);

        // An entry troved did not fill in still gets an own entity, with the starter class.
        let loaded = content.player_loaded(&entry(502));
        let RawValue::Bytes(blob) = &loaded[0].field(2).unwrap().value else {
            panic!("field 2 is no bytes");
        };
        let own = binfab::parse_entity(blob).unwrap();
        let classes = binfab::parse_sections(own.component(0x14).unwrap());
        assert_eq!(
            classes.root().unwrap().get(2).unwrap().as_zigzag(),
            Some(testing::STARTER)
        );
    }

    #[test]
    fn templates_go_with_their_own_shared_file_only() {
        let template = Arc::new(testing::template(MARKER));
        let other = Arc::new(shared(&shared_lines(testing::CAPTURED_OWN + 1)).unwrap());
        assert_eq!(
            AssembledEntryContent::new(other, Arc::clone(&template)).unwrap_err(),
            AssembledError::Mismatch
        );
    }

    #[test]
    fn shared_files_are_checked() {
        let refused = |lines: Vec<String>, expected: &str| {
            let error = shared(&lines).unwrap_err().to_string();
            assert!(error.contains(expected), "{error}");
        };
        let good = shared_lines(testing::CAPTURED_OWN);

        let mut lines = good.clone();
        lines[0] = lines[0].replace(r#","own_entity_source":"profile-template""#, "");
        refused(lines, "does not name \"profile-template\"");

        // The own-entity line still holds the own entity.
        let mut lines = good.clone();
        let loaded = RawMessage {
            type_id: wire::WorldLocalPlayerLoaded::TYPE_ID,
            fields: vec![
                RawField::uint(0, testing::CAPTURED_OWN),
                RawField::bytes(2, vec![0x00, 0x02, 0x00]),
            ],
        };
        lines[2] = line(
            "player_loaded",
            &loaded,
            r#","subst":[{"field":0,"kind":"entity"}],"own_entity":"template""#,
        );
        refused(
            lines,
            "line 3: the own-entity line of a troveps-world-entry/2 file still holds field 2",
        );

        let mut lines = good.clone();
        lines[2] = lines[2].replace(r#","own_entity":"template""#, "");
        refused(lines, "no own-entity line marked");

        let mut lines = good.clone();
        lines[3] = lines[3].replace(r#"}]"#, r#"}],"own_entity":"template""#);
        refused(
            lines,
            "line 4: the own-entity marking is on another message",
        );

        let mut lines = good.clone();
        lines[2] = lines[2].replace(r#""own_entity":"template""#, r#""own_entity":"captured""#);
        refused(lines, "line 3: an unknown own-entity marking");

        // A /1 file marks no line, and does not go with a template.
        let mut lines = good.clone();
        lines[0] = lines[0].replace("troveps-world-entry/2", "troveps-world-entry/1");
        refused(
            lines,
            "line 3: an own-entity marking, which only a troveps-world-entry/2",
        );
        let mut lines = good;
        lines[0] = lines[0].replace("troveps-world-entry/2", "troveps-world-entry/1");
        lines[2] = lines[2].replace(r#","own_entity":"template""#, "");
        let captured = Arc::new(shared(&lines).unwrap());
        assert!(!captured.is_shared());
        assert_eq!(
            AssembledEntryContent::new(captured, Arc::new(testing::template(MARKER))).unwrap_err(),
            AssembledError::NotShared
        );
    }

    #[test]
    fn the_others_see_players_and_class_switches_through_the_others_view() {
        let stub = vec![0x00, 0x01, 0x1e];
        let content = super::testing::content(MARKER, &[(0x84, stub.clone(), true)]);
        let profile = PlayerProfile::new("Zq Alice", 6, [4.5, 90.0, -5.5])
            .facing(1.5)
            .with_health(Some(617.25));
        let ids = OwnIds {
            entity: 500,
            embedded: vec![7_001, 7_002, 7_003],
        };
        // The player: the others' view rendered for it, whatever the social id (the template's
        // stays).
        let blob = content.others_entity(&profile, &ids, 7).unwrap();
        assert_eq!(blob, content.others().render(&profile, &ids));
        assert_eq!(content.others_entity(&profile, &ids, 8), Some(blob.clone()));
        let others = binfab::parse_entity(&blob).unwrap();
        assert_eq!(others.component(0x84), Some(stub.as_slice()), "the stub");
        // A class switch: the view's ability bar with the player's ids, then its class component
        // with the class, as the others' entity holds them.
        let change = content.class_change_components(&profile, &ids).unwrap();
        let kinds: Vec<u64> = change.iter().map(|(kind, _)| *kind).collect();
        assert_eq!(kinds, [0x194, 0x14]);
        for (kind, body) in &change {
            assert_eq!(others.component(*kind), Some(body.as_slice()), "{kind:#x}");
        }
        let class = binfab::parse_sections(&change[1].1);
        assert_eq!(class.root().unwrap().get(2).unwrap().as_zigzag(), Some(6));
    }
}
