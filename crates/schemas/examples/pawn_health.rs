use std::io::{self, Write};

use soular_demo::Demo;
use soular_demo::entities::{ClassFilter, EntityOptions, EntityView};
use soular_demo::ids::GameTick;
use soular_schemas::{ViewClass, ViewSet, with_view_set};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args_os().skip(1);
    let path = arguments.next().ok_or("expected a replay path")?;
    let tick = arguments.next().ok_or("expected a game tick")?;
    let tick = GameTick(tick.to_str().ok_or("expected a game tick")?.parse()?);
    let demo = Demo::open(path)?;
    let view_set = ViewSet::from_game_version(demo.info().game_version)
        .ok_or("no views for this game version")?;
    let mut output = io::stdout().lock();
    writeln!(output, "entity_index serial_number health")?;
    with_view_set!(view_set, views => {
        let mut reader = demo.into_entity_reader(EntityOptions {
            classes: ClassFilter::only([views::classes::CCitadelPlayerPawn::NAME]),
            ..EntityOptions::default()
        });
        reader.seek(tick)?;
        let entities = reader.entities().ok_or("no entity state at this tick")?;
        for entity in entities.iter().filter(EntityView::is_visible) {
            if let Some(pawn) = views::CCitadelPlayerPawn::from_entity(entity) {
                writeln!(
                    output,
                    "{} {} {}",
                    entity.entity_index(),
                    entity.serial_number(),
                    pawn.m_iHealth()
                )?;
            }
        }
    });
    Ok(())
}
