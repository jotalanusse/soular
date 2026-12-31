#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use super::AdapterUsage;

#[derive(Default)]
pub(super) struct Drm {
    previous: Option<(Instant, Clients)>,
}

impl Drm {
    pub(super) fn sample(&mut self, readings: BTreeMap<String, AdapterUsage>) -> Vec<AdapterUsage> {
        self.update(Instant::now(), clients(), readings)
    }

    fn update(
        &mut self,
        now: Instant,
        mut current: Clients,
        mut readings: BTreeMap<String, AdapterUsage>,
    ) -> Vec<AdapterUsage> {
        let mut engines = BTreeMap::new();
        for ((pci, id), client) in &mut current {
            let key = pci.trim_start_matches('0');
            readings
                .entry(key.to_owned())
                .or_insert_with(|| AdapterUsage {
                    name: format!("{} · {pci}", client.driver),
                    percent: None,
                });
            let Some((start, previous)) = &self.previous else {
                continue;
            };
            let elapsed = now.duration_since(*start).as_secs_f64();
            let Some(old) = previous.get(&(pci.clone(), *id)) else {
                continue;
            };
            for (engine, ns) in &mut client.engines {
                if let Some(prior) = old.engines.get(engine)
                    && elapsed > 0.
                {
                    *ns = (*ns).max(*prior);
                    let delta = *ns - prior;
                    let capacity = client.capacity.get(engine).copied().unwrap_or(1).max(1);
                    *engines.entry((key, engine)).or_insert(0.) += 100.
                        * Duration::from_nanos(delta).as_secs_f64()
                        / elapsed
                        / f64::from(capacity);
                }
            }
        }
        for ((key, _), pct) in engines {
            if let Some(row) = readings.get_mut(key) {
                row.percent = Some(row.percent.unwrap_or_default().max(pct.min(100.)));
            }
        }
        self.previous = Some((now, current));
        readings.into_values().collect()
    }
}

#[derive(Default)]
struct Client {
    driver: String,
    engines: BTreeMap<String, u64>,
    capacity: BTreeMap<String, u32>,
}

type Clients = BTreeMap<(String, u64), Client>;

fn client_info(info: &str) -> Option<((String, u64), Client)> {
    let mut pci = None;
    let mut id = None;
    let mut client = Client::default();
    for (key, value) in info.lines().filter_map(|line| line.split_once(':')) {
        let value = value.trim();
        match key {
            "drm-pdev" => pci = Some(value.to_ascii_lowercase()),
            "drm-client-id" => id = value.parse().ok(),
            "drm-driver" => value.clone_into(&mut client.driver),
            _ => {
                if let Some(engine) = key.strip_prefix("drm-engine-capacity-") {
                    if let Ok(capacity) = value.parse() {
                        client.capacity.insert(engine.to_owned(), capacity);
                    }
                } else if let Some(engine) = key.strip_prefix("drm-engine-")
                    && let Some(ns) = value.strip_suffix(" ns").and_then(|n| n.parse().ok())
                {
                    client.engines.insert(engine.to_owned(), ns);
                }
            }
        }
    }
    Some(((pci?, id?), client))
}

fn clients() -> Clients {
    let mut clients = Clients::new();
    if let Ok(files) = fs::read_dir("/proc/self/fd") {
        for fd in files.flatten() {
            if fs::read_link(fd.path()).is_ok_and(|path| path.starts_with("/dev/dri"))
                && let Ok(info) =
                    fs::read_to_string(Path::new("/proc/self/fdinfo").join(fd.file_name()))
                && let Some((key, client)) = client_info(&info)
            {
                clients.entry(key).or_insert(client);
            }
        }
    }
    clients
}
