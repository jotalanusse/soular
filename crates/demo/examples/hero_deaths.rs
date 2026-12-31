use std::io::{self, Write};

use soular_demo::Demo;
use soular_demo::events::{Event, MessageSelection};
use soular_demo::ids::EntityIndex;
use soular_demo::protos::with_proto_set;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os().nth(1).ok_or("expected a replay path")?;
    let demo = Demo::open(path)?;
    let proto_set = demo.info().proto_set;
    let selection = MessageSelection::new(["CCitadelUserMsg_HeroKilled"])?;
    let mut reader = demo.into_event_reader(selection);
    let mut output = io::stdout().lock();
    writeln!(output, "tick victim_entity_index")?;
    while let Some(timed) = reader.next_event()? {
        let Event::Message { message, .. } = timed.event else {
            continue;
        };
        let victim = with_proto_set!(proto_set, protos => {
            let Ok(protos::Message::CCitadelUserMsgHeroKilled(kill)) =
                protos::Message::try_from(message)
            else {
                return Err("unexpected message for a hero death".into());
            };
            kill.entindex_victim.and_then(EntityIndex::from_signed)
        });
        match victim {
            Some(index) => writeln!(output, "{} {index}", timed.tick)?,
            None => writeln!(output, "{} unknown", timed.tick)?,
        }
    }
    Ok(())
}
