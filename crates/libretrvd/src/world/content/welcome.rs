//! data/welcome.yaml: the tiles of the Welcome screen's featured panel, which the client reads from
//! the player's own 0x354.

use std::sync::LazyLock;

use libretrv_entity::{Body, BuildError, Obj, Val};
use serde::Deserialize;

const WELCOME_YAML: &str = include_str!("../../../../../data/welcome.yaml");

/// The Welcome screen's component.
pub(super) const WELCOME_COMPONENT: u64 = 0x354;

/// A section's end.
const END: u8 = 0x1e;

/// data/welcome.yaml.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WelcomeData {
    /// The tiles, in order.
    tiles: Vec<Tile>,
}

/// A tile of the featured panel.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Tile {
    title: String,
    subtitle: String,
    text: String,
    picture: String,
}

impl WelcomeData {
    /// The data file built into the binary.
    pub(super) fn builtin() -> &'static Self {
        static DATA: LazyLock<WelcomeData> = LazyLock::new(|| {
            serde_norway::from_str(WELCOME_YAML).expect("data/welcome.yaml reads")
        });
        &DATA
    }

    /// The own 0x354: f0 the tiles, each a `WelcomeFeaturedDisplayInfo` of the normal type (f8 left
    /// at 0) in the featured panel (f12, `FUN_1403a3160`). Its button's text (f6) is left empty,
    /// which hides the button. Its second section is left at the client's defaults, its END alone.
    pub(super) fn body(&self) -> Result<Vec<u8>, BuildError> {
        let tile = |tile: &Tile| {
            let texts = [
                (0, &tile.title),
                (1, &tile.subtitle),
                (3, &tile.picture),
                (4, &tile.text),
            ];
            let shown = (texts.into_iter()).fold(Obj::new(), |obj, (num, text)| {
                obj.with(num, Val::Str(text.clone()))
            });
            Val::Obj(shown.with(12, Val::Bool(true)))
        };
        let mut body = Body::new(WELCOME_COMPONENT)?;
        body.set(0, Val::List(self.tiles.iter().map(tile).collect()))?;
        let mut bytes = body.encode();
        bytes.push(END);
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use libretrv_entity::{ComponentView, Note};

    use super::*;

    #[test]
    fn tiles_read_as_the_client_does() {
        let body = WelcomeData::builtin().body().unwrap();
        let view = ComponentView::parse(WELCOME_COMPONENT, &body).unwrap();
        // The schema knows the first section alone.
        assert_eq!(view.notes(), [Note::ExtraSection(1)]);
        let Some(Val::List(tiles)) = view.field(0) else {
            panic!("no tiles: {view:?}");
        };
        assert!(!tiles.is_empty());
        for tile in tiles {
            let Val::Obj(tile) = tile else {
                panic!("not a tile: {tile:?}");
            };
            assert_eq!(tile.get(0, 12), Some(&Val::Bool(true)));
            for text in [0, 1, 3, 4] {
                assert!(matches!(tile.get(0, text), Some(Val::Str(text)) if !text.is_empty()));
            }
        }
    }
}
