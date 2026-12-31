use std::time::Duration;

use gpui_kit::{App, GpuSpecs, OperatingSystem, Window};

pub(crate) struct GraphicsInfo {
    pub(crate) adapter: Option<GpuSpecs>,
    pub(crate) renderer: &'static str,
    pub(crate) window_system: &'static str,
    pub(crate) scale: f32,
    pub(crate) refresh_interval: Option<Duration>,
}

impl GraphicsInfo {
    pub(crate) fn capture(window: &Window, cx: &App) -> Self {
        let session = cx.compositor_name();
        let (renderer, window_system) = match cx.platform_info().os {
            OperatingSystem::Linux if matches!(session, "X11" | "Wayland") => ("wgpu", session),
            OperatingSystem::Windows => ("Direct3D 11", "Win32"),
            OperatingSystem::Mac => ("Metal", "AppKit"),
            OperatingSystem::Linux
            | OperatingSystem::FreeBsd
            | OperatingSystem::Ios
            | OperatingSystem::Android
            | OperatingSystem::Unknown => ("", session),
        };
        Self {
            adapter: window.gpu_specs(),
            renderer,
            window_system,
            scale: window.scale_factor(),
            refresh_interval: window.refresh_interval(cx),
        }
    }
}
