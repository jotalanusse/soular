use std::collections::BTreeMap;

use smbioslib::{MemorySize, MemorySizeExtended, SMBiosMemoryDevice};

use super::{field, with_vendor};

#[derive(Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct MemoryModule {
    pub(crate) model: Option<String>,
    pub(crate) bytes: Option<u64>,
}

pub(super) fn modules() -> Vec<MemoryModule> {
    #[cfg(target_os = "linux")]
    if let Ok(output) = std::process::Command::new("udevadm")
        .args([
            "info",
            "--query=property",
            "--path=/sys/devices/virtual/dmi/id",
        ])
        .output()
        && output.status.success()
    {
        let modules = udev_modules(&String::from_utf8_lossy(&output.stdout));
        if !modules.is_empty() {
            return modules;
        }
    }
    smbioslib::table_load_from_device()
        .map_or_else(|_| Vec::new(), |table| firmware_modules(&table))
}

pub(super) fn firmware_modules(table: &smbioslib::SMBiosData) -> Vec<MemoryModule> {
    table
        .defined_struct_iter::<SMBiosMemoryDevice>()
        .filter_map(|device| {
            let bytes = match device.size()? {
                MemorySize::NotInstalled => return None,
                MemorySize::Unknown => None,
                MemorySize::Kilobytes(kb) => Some(u64::from(kb) << 10),
                MemorySize::Megabytes(mb) => Some(u64::from(mb) << 20),
                MemorySize::SeeExtendedSize => match device.extended_size() {
                    Some(MemorySizeExtended::Megabytes(mb)) => Some(u64::from(mb) << 20),
                    Some(MemorySizeExtended::SeeSize) | None => None,
                },
            }
            .filter(|&bytes| bytes > 0);
            let model = device
                .part_number()
                .to_utf8_lossy()
                .as_deref()
                .and_then(field)
                .map(|part| with_vendor(&part, device.manufacturer().to_utf8_lossy().as_deref()));
            Some(MemoryModule { model, bytes })
        })
        .collect()
}

pub(super) fn groups(modules: &[MemoryModule]) -> BTreeMap<&MemoryModule, usize> {
    let mut groups = BTreeMap::new();
    for module in modules {
        *groups.entry(module).or_insert(0) += 1;
    }
    groups
}

#[cfg(target_os = "linux")]
pub(super) fn udev_modules(properties: &str) -> Vec<MemoryModule> {
    #[derive(Default)]
    struct Slot<'a> {
        present: Option<bool>,
        bytes: Option<u64>,
        part: Option<&'a str>,
        vendor: Option<&'a str>,
    }
    let mut slots = BTreeMap::<usize, Slot>::new();
    for line in properties.lines() {
        let Some((key, value)) = line
            .strip_prefix("MEMORY_DEVICE_")
            .and_then(|s| s.split_once('='))
        else {
            continue;
        };
        let Some((index, key)) = key.split_once('_') else {
            continue;
        };
        let Ok(index) = index.parse() else { continue };
        let slot = slots.entry(index).or_default();
        match key {
            "PRESENT" => slot.present = Some(value == "1"),
            "SIZE" => slot.bytes = value.parse().ok().filter(|&bytes| bytes > 0),
            "PART_NUMBER" => slot.part = Some(value),
            "MANUFACTURER" => slot.vendor = Some(value),
            _ => {}
        }
    }
    slots
        .into_values()
        .filter_map(|slot| {
            let model = slot
                .part
                .and_then(field)
                .map(|part| with_vendor(&part, slot.vendor));
            (slot.present != Some(false) && (slot.bytes.is_some() || model.is_some())).then_some(
                MemoryModule {
                    model,
                    bytes: slot.bytes,
                },
            )
        })
        .collect()
}
