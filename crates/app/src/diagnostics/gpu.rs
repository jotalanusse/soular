#[cfg(target_os = "linux")]
mod drm;
mod nvidia;

#[derive(Clone, Debug)]
pub(crate) struct AdapterUsage {
    pub(crate) name: String,
    pub(crate) percent: Option<f64>,
}

pub(super) struct GpuMonitor {
    nvidia: Option<nvidia::Nvidia>,
    #[cfg(target_os = "linux")]
    drm: drm::Drm,
}

impl GpuMonitor {
    pub(super) fn new() -> Self {
        Self {
            nvidia: nvidia::Nvidia::new(),
            #[cfg(target_os = "linux")]
            drm: drm::Drm::default(),
        }
    }

    pub(super) fn sample(&mut self) -> Vec<AdapterUsage> {
        let readings = self.nvidia.as_mut().map_or_default(nvidia::Nvidia::sample);
        #[cfg(target_os = "linux")]
        {
            self.drm.sample(readings)
        }
        #[cfg(target_os = "windows")]
        {
            readings.into_values().collect()
        }
    }
}
