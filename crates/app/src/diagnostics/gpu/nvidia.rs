use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use nvml_wrapper::Nvml;
use nvml_wrapper::struct_wrappers::device::ProcessUtilizationSample;

use super::AdapterUsage;

pub(super) struct Nvidia {
    driver: Nvml,
    adapters: Vec<Adapter>,
}

impl Nvidia {
    pub(super) fn new() -> Option<Self> {
        let driver = Nvml::init().ok()?;
        let since = u64::try_from(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_micros(),
        )
        .ok()?;
        let adapters = (0..driver.device_count().ok()?)
            .filter_map(|index| {
                let device = driver.device_by_index(index).ok()?;
                let pci = device.pci_info().ok()?.bus_id.to_ascii_lowercase();
                Some(Adapter {
                    index,
                    pci: pci.trim_start_matches('0').to_owned(),
                    name: device.name().ok()?,
                    since,
                })
            })
            .collect();
        Some(Self { driver, adapters })
    }

    pub(super) fn sample(&mut self) -> BTreeMap<String, AdapterUsage> {
        let pid = std::process::id();
        self.adapters
            .iter_mut()
            .map(|adapter| {
                let percent = self
                    .driver
                    .device_by_index(adapter.index)
                    .ok()
                    .and_then(|device| device.process_utilization_stats(adapter.since).ok())
                    .and_then(|samples| {
                        adapter.since = samples
                            .iter()
                            .map(|sample| sample.timestamp)
                            .max()
                            .unwrap_or(adapter.since);
                        process_usage(&samples, pid)
                    });
                (
                    adapter.pci.clone(),
                    AdapterUsage {
                        name: adapter.name.clone(),
                        percent: percent.map(f64::from),
                    },
                )
            })
            .collect()
    }
}

struct Adapter {
    index: u32,
    pci: String,
    name: String,
    since: u64,
}

fn process_usage(samples: &[ProcessUtilizationSample], pid: u32) -> Option<u32> {
    let latest = samples
        .iter()
        .filter(|s| s.pid == pid)
        .max_by_key(|s| s.timestamp);
    match latest {
        Some(sample) => [
            sample.sm_util,
            sample.mem_util,
            sample.enc_util,
            sample.dec_util,
        ]
        .into_iter()
        .filter(|&usage| usage <= 100)
        .max(),
        None => (!samples.is_empty()).then_some(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_usage_distinguishes_idle_missing_and_the_latest_pid_sample() {
        let sample = |pid, timestamp, sm_util, mem_util| ProcessUtilizationSample {
            pid,
            timestamp,
            sm_util,
            mem_util,
            enc_util: u32::MAX,
            dec_util: u32::MAX,
        };
        assert_eq!(process_usage(&[], 1), None);
        assert_eq!(process_usage(&[sample(2, 5, 99, 80)], 1), Some(0));
        assert_eq!(process_usage(&[sample(1, 5, u32::MAX, u32::MAX)], 1), None);
        let readings = [
            sample(1, 4, 10, 30),
            sample(2, 5, 100, 0),
            sample(1, 1, 92, 5),
        ];
        assert_eq!(process_usage(&readings, 1), Some(30));
    }
}
