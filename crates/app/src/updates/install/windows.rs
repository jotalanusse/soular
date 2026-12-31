use std::fs;
use std::io;
use std::path::Path;
use std::process::Command;

use tempfile::TempPath;

use super::super::staging_directory;

const INSTALLER: &str = "soular-update.exe";

pub(super) fn handoff(payload: TempPath) -> io::Result<()> {
    let directory = staging_directory().map_err(io::Error::other)?;
    if !directory.symlink_metadata()?.is_dir() || payload.parent() != Some(directory.as_path()) {
        return Err(io::Error::other("invalid installer location"));
    }
    cleanup(&directory);
    let setup = directory.join(INSTALLER);
    payload.persist_noclobber(&setup)?;
    let result = Command::new(&setup)
        .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-"])
        .arg(format!("/SOULARUPDATE={}", std::process::id()))
        .spawn();
    if let Err(error) = result {
        cleanup(&directory);
        return Err(error);
    }
    Ok(())
}

pub(super) fn finish_install() -> bool {
    if let Ok(directory) = staging_directory() {
        cleanup(&directory);
    }
    false
}

fn cleanup(directory: &Path) {
    let setup = directory.join(INSTALLER);
    if directory.symlink_metadata().is_ok_and(|meta| meta.is_dir())
        && setup.symlink_metadata().is_ok_and(|meta| meta.is_file())
    {
        let _ = fs::remove_file(setup);
    }
}

#[cfg(test)]
mod tests {
    use soular_test_support::TestResult;

    use super::*;

    #[test]
    fn startup_only_removes_the_reserved_installer() -> TestResult {
        let scratch = tempfile::tempdir()?;
        let setup = scratch.path().join(INSTALLER);
        let unrelated = scratch.path().join("soular-other.exe");
        fs::write(&setup, b"completed")?;
        fs::write(&unrelated, b"other")?;
        cleanup(scratch.path());
        assert!(!setup.exists());
        assert_eq!(fs::read(unrelated)?, b"other");
        Ok(())
    }
}
