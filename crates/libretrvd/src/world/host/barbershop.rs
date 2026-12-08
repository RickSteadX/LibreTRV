//! The barbershop (`placeable/barbershop_interactive`): each class's head as a preview chooses it
//! and `ApplyPreview` keeps it, in 0xDC f5 and f6 (`crate::world::content`'s look,
//! [`CustomHead`]). The client's window sends the events on the own 0xDC (field 4 = 110), all of a
//! preview in one frame (OBSERVED, na 08:52.251).
//!
//! | Client event | What trvd does | Basis |
//! |---|---|---|
//! | `SetPreviewMode ()` | opens a preview from the active class's head shown: the one kept over its own ([`crate::world::content::GearLooks::head_of`]) | OBSERVED that the batch began with it; nothing answered |
//! | `SetRace`, `SetHeadModel`, `SetHairModel`, `SetEyeModel (string)` | the preview's race and models | OBSERVED, nothing answered |
//! | `SetHairColor`, `SetEyeColor (color4)` | the preview's colours | OBSERVED, nothing answered |
//! | `ApplyPreview ()` | the preview kept as the active class's head ([`HEADS_KEY`]); the player and the others who see it get one update of 0xDC ([`applied_head`]), and the rig's delta after it when a hat's part mode changes with the hair (`C_P_hair_bald`; ours) | OBSERVED, 198 ms after the batch |
//! | `DiscardPreview ()` | the preview dropped, nothing told | ours |
//!
//! An event outside an open preview opens one (ours). A head that does not store is not shown.

use libretrv_store::Store;
use libretrv_world::SessionId;
use tracing::{debug, warn};

use super::{Delivery, WorldHost};
use crate::protocol::entity_update;
use crate::world::content::{CustomHead, CustomHeads, applied_head};
use crate::world::net_event::Param;

/// The key of `profile_meta`'s `extra` under which trvd keeps a player's barbershop heads: an
/// object from class wire number to [`CustomHead`].
pub(crate) const HEADS_KEY: &str = "heads";

/// One barbershop event of a player's preview (module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HeadEdit {
    /// `SetPreviewMode ()`.
    Preview,
    /// `SetRace (race)`.
    Race(String),
    /// `SetHeadModel (model)`.
    Head(String),
    /// `SetHairModel (model)`.
    Hair(String),
    /// `SetEyeModel (model)`.
    Eyes(String),
    /// `SetHairColor (colour)`, its four bytes read big-endian.
    HairColor(u32),
    /// `SetEyeColor (colour)`, read as the hair's.
    EyeColor(u32),
    /// `ApplyPreview ()`.
    Apply,
    /// `DiscardPreview ()`.
    Discard,
}

impl HeadEdit {
    /// The edit of the barbershop event `name` with `params` (module docs); `None` for another
    /// event or a parameter of another layout.
    pub(crate) fn of(name: &str, params: &[Param]) -> Option<Self> {
        let text = || String::from_utf8(params.first()?.as_text()?.to_vec()).ok();
        let color = || match params.first()? {
            Param::Color4(bytes) => Some(u32::from_be_bytes(*bytes)),
            _ => None,
        };
        Some(match name {
            "SetPreviewMode" => Self::Preview,
            "SetRace" => Self::Race(text()?),
            "SetHeadModel" => Self::Head(text()?),
            "SetHairModel" => Self::Hair(text()?),
            "SetEyeModel" => Self::Eyes(text()?),
            "SetHairColor" => Self::HairColor(color()?),
            "SetEyeColor" => Self::EyeColor(color()?),
            "ApplyPreview" => Self::Apply,
            "DiscardPreview" => Self::Discard,
            _ => return None,
        })
    }
}

impl WorldHost {
    /// The active class of `session`'s player, as its wire number.
    fn active_wire_class(&self, session: SessionId) -> Option<i64> {
        let world = self.registry.world_of(session)?;
        let view = self.registry.instance(world)?.player(session)?;
        self.classes.wire(view.class)
    }

    /// `session`'s player's barbershop event `edit` (module docs).
    pub(crate) fn head_edit(&mut self, store: &mut Store, session: SessionId, edit: HeadEdit) {
        let Some(class) = self.active_wire_class(session) else {
            return;
        };
        let looks = self.entry.players().looks();
        let Some(member) = self.members.get_mut(&session) else {
            return;
        };
        let (kept, preview) = &mut member.heads;
        let kept = looks.head_of(class, kept.get(&class)).unwrap_or_default();
        if edit == HeadEdit::Discard {
            *preview = None;
            return;
        }
        let open = preview.get_or_insert(kept.clone());
        match edit {
            HeadEdit::Preview => *open = kept,
            HeadEdit::Race(race) => open.race = race,
            HeadEdit::Head(head) => open.head = head,
            HeadEdit::Hair(hair) => open.hair = hair,
            HeadEdit::Eyes(eyes) => open.eyes = eyes,
            HeadEdit::HairColor(color) => open.hair_color = Some(color),
            HeadEdit::EyeColor(color) => open.eye_color = Some(color),
            HeadEdit::Discard => {}
            HeadEdit::Apply => {
                if let Some(head) = preview.take() {
                    self.apply_head(store, session, class, head);
                }
            }
        }
    }

    /// Keeps `head` as `session`'s player's head of `class` and shows it (module docs).
    fn apply_head(&mut self, store: &mut Store, session: SessionId, class: i64, head: CustomHead) {
        let Some(member) = self.members.get(&session) else {
            return;
        };
        let (account, own) = (member.account, member.entity);
        let mut heads: CustomHeads = member.heads.0.clone();
        heads.insert(class, head.clone());
        if let Err(error) = self.store_extra(store, account, HEADS_KEY, &heads) {
            warn!(%error, "a barbershop head was not stored; it is not shown");
            return;
        }
        if let Some(member) = self.members.get_mut(&session) {
            member.heads.0 = heads;
        }
        // The look its clients hold now has the head: later deltas start from it.
        let (_, change) = self.look_change(own);
        let update = match applied_head(class, &head) {
            Ok(delta) => {
                let mut run = libretrv_entity::UpdateBuilder::new();
                run.push_raw(crate::world::content::HEAD_COMPONENT, delta);
                if let Some(rig) = change.rig {
                    run.push_raw(crate::world::content::RIG_COMPONENT, rig);
                }
                entity_update(own.0, &[run.bytes()])
            }
            Err(error) => return warn!(%error, "a barbershop head's update could not be built"),
        };
        debug!(session = %session, class, "a barbershop head kept");
        self.deliver_frame(session, vec![update.clone()], Delivery::Reliable);
        self.deliver_to_mates(session, &[update], Delivery::Reliable);
    }
}
