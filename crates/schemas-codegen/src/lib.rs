mod catalog;
mod collect;
mod error;
mod input;
mod model;
mod parsed_type;
mod plan;
mod render;
mod stored;
mod tables;
mod valve_names;

use std::fmt;
use std::num::NonZeroUsize;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use soular_definitions::GameData;

pub use error::{GeneratedNumber, SchemasCodegenError};
pub use plan::{ViewSetPlan, plan_view_sets};

#[derive(Debug, Clone)]
pub struct GeneratedViews {
    /// The Rust code, included at the root of `soular-schemas`.
    pub code: String,
    /// The data, `tables.bin`.
    pub tables: Vec<u8>,
    /// `verify.bin`, the verify tables as data, when [`ViewsOptions::should_generate_verify_tables`]
    /// asked for them.
    pub verify: Option<Vec<u8>>,
    pub report: ViewsReport,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ViewsReport {
    pub module_count: usize,
    /// The number of networked classes, over every module.
    pub class_count: usize,
    pub block_count: usize,
    pub nested_count: usize,
    /// The number of distinct class rows in the data.
    pub row_count: usize,
    pub family_count: usize,
    pub code_size_bytes: usize,
    pub tables_size_bytes: usize,
    /// Size of the verify tables in bytes; `None` without them.
    pub verify_size_bytes: Option<usize>,
}

impl fmt::Display for ViewsReport {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "modules {}, classes {}, blocks {}, nested views {}, rows {}, families {}, code {} bytes, data {} bytes",
            self.module_count,
            self.class_count,
            self.block_count,
            self.nested_count,
            self.row_count,
            self.family_count,
            self.code_size_bytes,
            self.tables_size_bytes,
        )?;
        match self.verify_size_bytes {
            Some(size_bytes) => write!(formatter, ", verify tables {size_bytes} bytes"),
            None => Ok(()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewsOptions {
    /// Whether to generate the verify tables, `verify.bin`, which only
    /// `soular-schemas`' `verify` feature reads.
    pub should_generate_verify_tables: bool,
    /// The path the code names the type sets by: `soular_types` by default.
    pub types_path: &'static str,
}

impl Default for ViewsOptions {
    fn default() -> Self {
        Self {
            should_generate_verify_tables: false,
            types_path: "soular_types",
        }
    }
}

pub fn generate_views(
    game_data_root: &Path,
    options: ViewsOptions,
) -> Result<GeneratedViews, SchemasCodegenError> {
    let game_data = GameData::from_directory(game_data_root)?;
    let stored = stored::StoredViewsData::read(&game_data)?;
    let plans = plan::plan_view_sets_of(&game_data, &stored);
    let mut catalog = catalog::Catalog {
        types_path: options.types_path,
        ..catalog::Catalog::default()
    };
    let inputs = map_in_parallel(&plans, |plan| plan.input(&game_data, &stored));
    let mut layouts = Vec::with_capacity(plans.len());
    for (plan, input) in plans.iter().zip(inputs) {
        layouts.push(collect::collect_module(plan, &input?, &mut catalog)?);
    }
    let rendered = render::render(&catalog, &layouts, options)?;
    let report = ViewsReport {
        module_count: layouts.len(),
        class_count: layouts.iter().map(|layout| layout.classes.len()).sum(),
        block_count: catalog.blocks.len(),
        nested_count: catalog.nested.len(),
        row_count: rendered.row_count,
        family_count: catalog.families.len(),
        code_size_bytes: rendered.code.len(),
        tables_size_bytes: rendered.tables.len(),
        verify_size_bytes: rendered.verify.as_ref().map(Vec::len),
    };
    Ok(GeneratedViews {
        code: rendered.code,
        tables: rendered.tables,
        verify: rendered.verify,
        report,
    })
}

fn map_in_parallel<Item: Sync, Output: Send>(
    items: &[Item],
    task: impl Fn(&Item) -> Output + Sync,
) -> Vec<Output> {
    let thread_count = job_count(std::env::var("NUM_JOBS").ok().as_deref());
    let next_position = AtomicUsize::new(0);
    let work = || {
        let mut outputs = Vec::new();
        loop {
            let position = next_position.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(position) else {
                return outputs;
            };
            outputs.push((position, task(item)));
        }
    };
    let mut outputs: Vec<_> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..thread_count.min(items.len()))
            .map(|_| scope.spawn(work))
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| {
                worker
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    });
    outputs.sort_unstable_by_key(|(position, _)| *position);
    outputs.into_iter().map(|(_, output)| output).collect()
}

fn job_count(cargo_jobs: Option<&str>) -> usize {
    cargo_jobs
        .and_then(|jobs| jobs.parse().ok())
        .or_else(|| std::thread::available_parallelism().ok())
        .map_or(1, NonZeroUsize::get)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_views_build_takes_the_job_count_cargo_gives_its_build_script() {
        assert_eq!(job_count(Some("3")), 3);
        assert_eq!(job_count(Some("0")), job_count(None));
        assert!(job_count(None) >= 1);
    }
}
