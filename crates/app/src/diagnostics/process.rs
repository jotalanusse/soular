use sysinfo::{CpuRefreshKind, Pid, ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System};

use super::gpu::{AdapterUsage, GpuMonitor};

pub(super) struct ProcessSample {
    pub(super) ram: Option<u64>,
    pub(super) cpu: Option<f64>,
    pub(super) adapters: Vec<AdapterUsage>,
}

pub(super) struct ProcessMonitor {
    system: Option<System>,
    pid: Pid,
    cpu_count: f64,
    has_baseline: bool,
    gpu: GpuMonitor,
}

impl ProcessMonitor {
    pub(super) fn new() -> Self {
        let system =
            System::new_with_specifics(RefreshKind::nothing().with_cpu(CpuRefreshKind::nothing()))
                .ok();
        if system.is_none() {
            tracing::warn!(
                event = "diagnostics.process_unavailable",
                "process monitor initialization failed"
            );
        }
        let cpu_count = system.as_ref().map_or_default(|system| system.cpus().len());
        Self {
            cpu_count: f64::from(crate::theme::layout_count(cpu_count)),
            system,
            pid: Pid::from_u32(std::process::id()),
            has_baseline: false,
            gpu: GpuMonitor::new(),
        }
    }

    pub(super) fn sample(&mut self) -> ProcessSample {
        let pid = self.pid;
        let process = self.system.as_mut().and_then(|system| {
            let updated = system.refresh_processes_specifics(
                ProcessesToUpdate::Some(&[pid]),
                true,
                ProcessRefreshKind::nothing()
                    .without_tasks()
                    .with_cpu()
                    .with_memory(),
            );
            system.process(pid).filter(|_| updated > 0)
        });
        let ram = process.map(sysinfo::Process::memory);
        let cpu = process
            .filter(|_| self.has_baseline && self.cpu_count > 0.)
            .map(|p| (f64::from(p.cpu_usage()) / self.cpu_count).clamp(0., 100.));
        self.has_baseline = process.is_some();
        ProcessSample {
            ram,
            cpu,
            adapters: self.gpu.sample(),
        }
    }
}
