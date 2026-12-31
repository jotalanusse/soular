use std::fs::File;
use std::io::{BufReader, Seek};
use std::time::Duration;

use criterion::{Criterion, criterion_group, criterion_main};
use soular_corpus::Corpus;
use soular_demo::Demo;
use soular_demo::events::MessageSelection;
use soular_demo::frames::{CommandKind, CommandStatistics};
use soular_demo::tables::StringTableOptions;
use soular_test_support::valve_names::BENCH_EVENT_TYPES;

type PassResult = Result<usize, Box<dyn std::error::Error>>;
type Pass = fn(&File) -> PassResult;

fn open_demo(file: &File) -> Result<Demo<BufReader<File>>, Box<dyn std::error::Error>> {
    let mut input = file.try_clone()?;
    input.rewind()?;
    Ok(Demo::from_file(input)?)
}

fn succeed<T, E: std::fmt::Display>(result: Result<T, E>) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("demo benchmark failed: {error}"),
    }
}

fn demo_info_pass(file: &File) -> PassResult {
    Ok(usize::from(open_demo(file)?.info().server_info.is_some()))
}

fn frame_statistics_pass(file: &File) -> PassResult {
    let statistics = CommandStatistics::collect(&mut open_demo(file)?.into_frame_reader())?;
    Ok(statistics.frame_count)
}

fn frame_bodies_pass(file: &File) -> PassResult {
    let mut reader = open_demo(file)?.into_frame_reader();
    let mut body_size_bytes = 0;
    while let Some(frame) = reader.next_frame()? {
        if matches!(frame.kind, CommandKind::Packet | CommandKind::SignonPacket) {
            body_size_bytes += reader.read_body()?.len();
        }
    }
    Ok(body_size_bytes)
}

fn message_pass(file: &File) -> PassResult {
    let mut reader = open_demo(file)?.into_message_reader();
    let mut body_size_bytes = 0;
    while let Some(message) = reader.next_message()? {
        body_size_bytes += message.body.len();
    }
    Ok(body_size_bytes)
}

fn string_table_pass(file: &File) -> PassResult {
    let mut reader = open_demo(file)?.into_string_table_reader(StringTableOptions::default());
    let mut row_change_count = 0;
    while reader.next_message()?.is_some() {
        row_change_count += reader.row_changes().len();
    }
    Ok(row_change_count)
}

fn modifier_change_pass(file: &File) -> PassResult {
    let mut reader = open_demo(file)?.into_string_table_reader(StringTableOptions::default());
    let mut modifier_change_count = 0;
    while reader.next_message()?.is_some() {
        modifier_change_count += reader
            .string_tables()
            .modifier_changes(reader.row_changes())?
            .len();
    }
    Ok(modifier_change_count)
}

fn event_pass(file: &File, type_names: &[&str]) -> PassResult {
    let mut reader =
        open_demo(file)?.into_event_reader(MessageSelection::new(type_names.iter().copied())?);
    let mut event_count = 0;
    while reader.next_event()?.is_some() {
        event_count += 1;
    }
    Ok(event_count)
}

#[expect(
    clippy::print_stderr,
    reason = "a benchmark says on the terminal why it measured nothing"
)]
fn demo_passes(criterion: &mut Criterion) {
    let corpus = succeed(Corpus::open_workspace());
    let Some(demo) = succeed(corpus.newest_tracked_demo()) else {
        eprintln!("no tracked demo present; skipping");
        return;
    };
    let file = succeed(soular_replay_file::open(&demo.path));
    let mut group = criterion.benchmark_group("demo_passes");
    group
        .sample_size(10)
        .measurement_time(Duration::from_secs(20));
    let passes: [(&str, Pass); 6] = [
        ("demo_info", demo_info_pass),
        ("frame_statistics", frame_statistics_pass),
        ("frame_bodies", frame_bodies_pass),
        ("message_pass", message_pass),
        ("string_table_pass", string_table_pass),
        ("modifier_change_pass", modifier_change_pass),
    ];
    for (name, pass) in passes {
        group.bench_function(name, |bencher| bencher.iter(|| succeed(pass(&file))));
    }
    group.bench_function("hero_kill_events", |bencher| {
        bencher.iter(|| succeed(event_pass(&file, &["CCitadelUserMsg_HeroKilled"])));
    });
    group.bench_function("all_events", |bencher| {
        bencher.iter(|| succeed(event_pass(&file, &BENCH_EVENT_TYPES)));
    });
    group.finish();
}

criterion_group!(benches, demo_passes);
criterion_main!(benches);
