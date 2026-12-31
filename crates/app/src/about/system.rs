#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use crate::diagnostics::{MemoryModule, SystemInfo};
use crate::format::{MISSING, OrMissing, memory_size};

pub(super) fn rows(system: Option<&SystemInfo>) -> [(&'static str, String); 9] {
    let row = |label, value: fn(&SystemInfo) -> String| {
        (label, system.map_or_else(|| "…".to_owned(), value))
    };
    [
        row("Operating system", |s| value(s.os.as_deref())),
        row("Kernel", |s| value(s.kernel.as_deref())),
        row("Architecture", |s| s.architecture.clone()),
        row("Computer model", |s| value(s.computer.as_deref())),
        row("Processor", |s| value(s.processor.as_deref())),
        row("CPU cores", |s| match (s.cores, s.logical_processors) {
            (Some(cores), logical) if logical > 0 => {
                format!("{cores} physical / {logical} logical")
            }
            (_, logical) if logical > 0 => format!("{logical} logical"),
            (Some(cores), _) => format!("{cores} physical"),
            _ => MISSING.to_owned(),
        }),
        row("Motherboard", |s| value(s.board.as_deref())),
        row("RAM available to the OS", |s| {
            OrMissing(s.usable_memory.map(memory_size)).to_string()
        }),
        row("Installed memory modules", |s| {
            installed_memory(&s.installed_memory())
        }),
    ]
}

fn value(text: Option<&str>) -> String {
    text.unwrap_or(MISSING).to_owned()
}

fn installed_memory(groups: &BTreeMap<&MemoryModule, usize>) -> String {
    if groups.is_empty() {
        return MISSING.into();
    }
    groups
        .iter()
        .map(|(module, &quantity)| {
            let model = module.model.as_deref().unwrap_or("Model unavailable");
            let name = module.bytes.map_or_else(
                || model.to_owned(),
                |bytes| format!("{} {model}", memory_size(bytes)),
            );
            if quantity == 1 {
                name
            } else {
                format!("{quantity} × {name}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}
