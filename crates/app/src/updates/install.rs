#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "windows")]
mod windows;

use tempfile::TempPath;

#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(target_os = "windows")]
use windows as platform;

pub(crate) fn finish_install() -> bool {
    super::is_packaged() && platform::finish_install()
}

pub(super) fn handoff(payload: TempPath) -> Result<(), String> {
    if !payload.symlink_metadata().is_ok_and(|meta| meta.is_file()) {
        return Err("The downloaded update is unavailable.".to_owned());
    }
    platform::handoff(payload).map_err(|error| {
        tracing::warn!(
            event = "update.handoff_failed",
            reason = ?error.kind(),
            "could not prepare the verified update"
        );
        "Could not install the update. Check the app location and its write permissions.".to_owned()
    })
}
