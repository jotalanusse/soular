use std::path::Path;

const MEMORY_INFORMATION_PATH: &str = "/proc/meminfo";
const PROCESS_CONTROL_GROUP_PATH: &str = "/proc/self/cgroup";
const CONTROL_GROUP_ROOT: &str = "/sys/fs/cgroup";
const BYTES_PER_KIBIBYTE: u64 = 1 << 10;

pub(super) fn available_memory_bytes() -> Option<u64> {
    let system = parse_available_memory(&read(Path::new(MEMORY_INFORMATION_PATH))?)?;
    Some(control_group_headroom_bytes().map_or(system, |headroom| headroom.min(system)))
}

fn control_group_headroom_bytes() -> Option<u64> {
    let membership = read(Path::new(PROCESS_CONTROL_GROUP_PATH))?;
    let group = Path::new(CONTROL_GROUP_ROOT).join(unified_group_path(&membership)?);
    group
        .ancestors()
        .take_while(|directory| directory.starts_with(CONTROL_GROUP_ROOT))
        .filter_map(|directory| {
            headroom_bytes(
                &read(&directory.join("memory.max"))?,
                &read(&directory.join("memory.current"))?,
            )
        })
        .min()
}

fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

fn parse_available_memory(memory_information: &str) -> Option<u64> {
    let value = memory_information
        .lines()
        .find_map(|line| line.strip_prefix("MemAvailable:"))?;
    let size_kibibytes: u64 = value.trim().strip_suffix("kB")?.trim().parse().ok()?;
    size_kibibytes.checked_mul(BYTES_PER_KIBIBYTE)
}

fn unified_group_path(membership: &str) -> Option<&str> {
    membership
        .lines()
        .find_map(|line| line.strip_prefix("0::/"))
}

fn headroom_bytes(maximum: &str, current: &str) -> Option<u64> {
    let maximum: u64 = maximum.trim().parse().ok()?;
    let current: u64 = current.trim().parse().ok()?;
    Some(maximum.saturating_sub(current))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn available_memory_is_read_in_kibibytes_from_its_own_line() {
        let memory_information = "MemTotal:       32015372 kB\nMemFree:          812340 kB\nMemAvailable:   20971520 kB\nBuffers:          123456 kB\n";
        assert_eq!(parse_available_memory(memory_information), Some(20 << 30));
    }

    #[test]
    fn a_missing_or_malformed_available_line_gives_no_reading() {
        for memory_information in [
            "",
            "MemTotal: 1 kB\nMemFree: 1 kB\n",
            "MemAvailable: many kB\n",
            "MemAvailable: 12\n",
            "MemAvailable: 18014398509481984 kB\n",
        ] {
            assert_eq!(
                parse_available_memory(memory_information),
                None,
                "{memory_information:?}"
            );
        }
    }

    #[test]
    fn the_unified_hierarchy_line_names_the_group() {
        assert_eq!(
            unified_group_path("1:net_cls:/\n0::/user.slice/user-1000.slice/session.scope\n"),
            Some("user.slice/user-1000.slice/session.scope")
        );
        assert_eq!(unified_group_path("0::/\n"), Some(""));
        assert_eq!(unified_group_path("1:memory:/legacy\n"), None);
    }

    #[test]
    fn headroom_is_the_limit_less_the_use_and_an_unlimited_group_has_none() {
        assert_eq!(
            headroom_bytes("12884901888\n", "4294967296\n"),
            Some(8 << 30)
        );
        assert_eq!(headroom_bytes("1000\n", "4000\n"), Some(0));
        assert_eq!(headroom_bytes("max\n", "4294967296\n"), None);
        assert_eq!(headroom_bytes("12884901888\n", ""), None);
    }

    #[test]
    fn this_machine_reports_available_memory() {
        assert!(available_memory_bytes().is_some_and(|available| available > 0));
    }
}
