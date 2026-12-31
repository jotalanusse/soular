use std::sync::OnceLock;

use soular_corpus::{Corpus, CorpusDemo, DemoSelection, try_in_parallel};
use soular_demo::Demo;
use soular_demo::entities::EntityOptions;
use soular_schemas::ViewSet;
use soular_test_support::TestResult;

use crate::{accessors, typed_reads};

pub(crate) const CHECK_EVERY_HEADERS: usize = 20_000;
pub(crate) const REPORTED_MISMATCH_COUNT: usize = 20;

pub(super) struct Report {
    pub(super) name: String,
    pub(super) accessors: accessors::Counts,
    pub(super) verify: typed_reads::Counts,
}

pub(super) fn reports() -> TestResult<&'static [Report]> {
    static REPORTS: OnceLock<Result<Vec<Report>, String>> = OnceLock::new();
    REPORTS
        .get_or_init(|| {
            let collect = || -> TestResult<Vec<Report>> {
                let demos = Corpus::open_workspace()?.present_demos(DemoSelection::All)?;
                try_in_parallel(&demos, |demo| {
                    check_demo(demo)
                        .map_err(|error| format!("{}: {error}", demo.file_name()).into())
                })
            };
            collect().map_err(|error| error.to_string())
        })
        .as_ref()
        .map(Vec::as_slice)
        .map_err(|error| error.clone().into())
}

fn check_demo(demo: &CorpusDemo) -> TestResult<Report> {
    let view_set =
        ViewSet::from_game_version(demo.manifest_entry.game_version).ok_or("no view set")?;
    let mut reader = Demo::open(&demo.path)?.into_entity_reader(EntityOptions::default());
    let mut accessor_state = accessors::State::default();
    let mut verify = typed_reads::Counts::default();
    let mut header_count = 0_usize;
    loop {
        let header = reader.next_header()?;
        header_count += 1;
        let is_end = header.is_none();
        if (is_end || header_count.is_multiple_of(CHECK_EVERY_HEADERS))
            && let Some(entities) = reader.entities()
        {
            accessors::check_state(view_set, entities, &mut accessor_state)?;
            typed_reads::check_state(view_set, entities, &mut verify)?;
        }
        if is_end {
            return Ok(Report {
                name: demo.file_name(),
                accessors: accessor_state.counts,
                verify,
            });
        }
    }
}
