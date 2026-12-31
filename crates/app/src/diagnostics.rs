pub(crate) mod frame_rate;
mod gpu;
pub(crate) mod graphics;
mod memory;
pub(crate) mod performance;
mod process;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};

use sysinfo::{CpuRefreshKind, MemoryRefreshKind, Motherboard, Product, RefreshKind, System};

pub(crate) use self::memory::MemoryModule;

#[cfg(test)]
pub(crate) const GIBIBYTE: u64 = 1 << 30;

pub(crate) struct SystemInfo {
    pub(crate) os: Option<String>,
    pub(crate) kernel: Option<String>,
    pub(crate) architecture: String,
    pub(crate) computer: Option<String>,
    pub(crate) processor: Option<String>,
    pub(crate) cores: Option<usize>,
    pub(crate) logical_processors: usize,
    pub(crate) board: Option<String>,
    pub(crate) usable_memory: Option<u64>,
    modules: Vec<MemoryModule>,
}

impl SystemInfo {
    pub(crate) fn collect() -> Self {
        let system = System::new_with_specifics(
            RefreshKind::nothing()
                .with_cpu(CpuRefreshKind::nothing())
                .with_memory(MemoryRefreshKind::nothing().with_ram()),
        )
        .ok();
        let cpus = system.as_ref().map_or_default(System::cpus);
        let brands: BTreeSet<_> = cpus.iter().filter_map(|cpu| field(cpu.brand())).collect();
        let board = Motherboard::new().ok().and_then(|board| {
            let name = field(&board.name()?)?;
            Some(with_vendor(&name, board.vendor_name().as_deref()))
        });
        Self {
            os: System::long_os_version().ok(),
            kernel: System::kernel_version().ok(),
            architecture: System::cpu_arch(),
            computer: Product::name().ok().and_then(|name| field(&name)),
            processor: (!brands.is_empty())
                .then(|| brands.into_iter().collect::<Vec<_>>().join(" / ")),
            cores: System::physical_core_count().ok(),
            logical_processors: cpus.len(),
            board,
            usable_memory: system
                .as_ref()
                .map(System::total_memory)
                .filter(|&bytes| bytes > 0),
            modules: memory::modules(),
        }
    }

    #[cfg(test)]
    pub(crate) fn sample() -> Self {
        let module = || MemoryModule {
            model: Some("Sample DDR5 module".into()),
            bytes: Some(16 * GIBIBYTE),
        };
        Self {
            os: Some("Sample OS 1.0".into()),
            kernel: Some("1.0.0".into()),
            architecture: "x86_64".into(),
            computer: Some("Sample desktop".into()),
            processor: Some("Sample 8-core processor".into()),
            cores: Some(8),
            logical_processors: 16,
            board: Some("Sample board".into()),
            usable_memory: Some(31 * GIBIBYTE),
            modules: vec![module(), module()],
        }
    }

    pub(crate) fn installed_memory(&self) -> BTreeMap<&MemoryModule, usize> {
        memory::groups(&self.modules)
    }
}

fn field(raw: &str) -> Option<String> {
    let text = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let placeholder = matches!(
        text.to_ascii_lowercase().as_str(),
        "" | "unknown"
            | "none"
            | "n/a"
            | "not specified"
            | "not available"
            | "default string"
            | "system product name"
            | "to be filled by o.e.m."
            | "to be filled by oem"
    );
    (!placeholder).then_some(text)
}

fn with_vendor(model: &str, vendor: Option<&str>) -> String {
    vendor
        .and_then(field)
        .filter(|v| {
            !model
                .to_ascii_lowercase()
                .starts_with(&v.to_ascii_lowercase())
        })
        .map_or_else(|| model.to_owned(), |v| format!("{v} {model}"))
}
