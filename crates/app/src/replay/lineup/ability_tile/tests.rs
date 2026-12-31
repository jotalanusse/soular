use gpui::{
    AppContext as _, Context, IntoElement, ParentElement as _, Render, Styled as _,
    VisualTestContext, Window, div,
};

use soular_analysis::LobbyPlayerSlot;
use soular_test_support::TestResult;

use super::{AbilityTile, tile};
use crate::artwork::Tone;
use crate::test_support::{bounds, open_window, test_context};
use crate::theme::size::MIN_LINEUP_TILE;

struct MissingArtwork;

impl Render for MissingArtwork {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tile = AbilityTile {
            name: None,
            image: None,
            has_cooldown: true,
        };
        div()
            .flex()
            .children(
                [Some(0.), Some(123.), None]
                    .into_iter()
                    .enumerate()
                    .map(|(i, remaining)| {
                        div().size(MIN_LINEUP_TILE).child(tile.render(
                            LobbyPlayerSlot(1),
                            i + 1,
                            remaining,
                            tile::TileStyle {
                                side: MIN_LINEUP_TILE,
                                tone: Tone::Original,
                            },
                            cx,
                        ))
                    }),
            )
    }
}

#[test]
fn a_missing_ability_image_shows_only_the_slot_countdown_or_unknown_mark() -> TestResult {
    let mut cx = test_context();
    let (window, _) = open_window(&mut cx, |_, app| app.new(|_| MissingArtwork))?;
    let mut visual = VisualTestContext::from_window(window, &cx);
    for (frame, expected) in [
        ("lineup-ability-1-1", 1),
        ("lineup-ability-1-2", 3),
        ("lineup-ability-1-3", 1),
    ] {
        let tile = bounds(&mut visual, frame)?;
        visual.update(|window, _| {
            let frame_bounds = window.pixel_snap_bounds(tile).scale(window.scale_factor());
            let scene = window.rendered_scene();
            let glyphs = scene
                .monochrome_sprites
                .iter()
                .map(|sprite| sprite.bounds)
                .chain(scene.subpixel_sprites.iter().map(|sprite| sprite.bounds))
                .filter(|glyph| frame_bounds.contains(&glyph.center()))
                .collect::<Vec<_>>();
            assert_eq!(glyphs.len(), expected, "{frame}");
            assert!(
                glyphs
                    .iter()
                    .all(|glyph| glyph.left() >= frame_bounds.left()
                        && glyph.right() <= frame_bounds.right()),
                "{frame} text exceeds the tile"
            );
        });
    }
    Ok(())
}
