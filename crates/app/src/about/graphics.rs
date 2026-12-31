use crate::diagnostics::graphics::GraphicsInfo;
use crate::format::{FramesPerSecond, Hertz, MISSING, OrMissing, Percent};

pub(super) fn rows(
    graphics: &GraphicsInfo,
    playback_fps: Option<f64>,
) -> [(&'static str, String); 9] {
    let adapter = graphics.adapter.as_ref();
    let reported = |value: Option<&str>| {
        value
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .unwrap_or(MISSING)
            .to_owned()
    };
    [
        (
            "Graphics adapter",
            reported(adapter.map(|gpu| gpu.device_name.as_str())),
        ),
        ("Renderer", reported(Some(graphics.renderer))),
        (
            "Rendering mode",
            reported(adapter.map(|gpu| {
                if gpu.is_software_emulated {
                    "Software"
                } else {
                    "Hardware"
                }
            })),
        ),
        (
            "Driver",
            reported(adapter.map(|gpu| gpu.driver_name.as_str())),
        ),
        (
            "Driver details",
            reported(adapter.map(|gpu| gpu.driver_info.as_str())),
        ),
        ("Window system", reported(Some(graphics.window_system))),
        (
            "Last replay playback frame rate",
            OrMissing(playback_fps.map(FramesPerSecond)).to_string(),
        ),
        (
            "Display refresh rate",
            graphics
                .refresh_interval
                .filter(|interval| !interval.is_zero())
                .map(|interval| Hertz(1. / interval.as_secs_f64()))
                .map_or_else(|| MISSING.to_owned(), |rate| rate.to_string()),
        ),
        (
            "Display scale",
            Percent {
                percent: f64::from(graphics.scale) * 100.,
                decimals: 0,
            }
            .to_string(),
        ),
    ]
}
