use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub(super) fn current() -> io::Result<PathBuf> {
    let path = std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or_else(|| io::Error::other("missing AppImage path"))?;
    let directory = std::env::var_os("APPDIR")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("missing AppImage mount"))?;
    if directory.join("usr/bin/soular-app").canonicalize()? != std::env::current_exe()? {
        return Err(io::Error::other("unexpected AppImage executable"));
    }
    validate(&path)?;
    Ok(path)
}

pub(super) fn validate(path: &Path) -> io::Result<fs::Metadata> {
    let metadata = path.symlink_metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::other("expected an AppImage file"));
    }
    let mut header = [0; 11];
    fs::File::open(path)?.read_exact(&mut header)?;
    if &header[..4] != b"\x7fELF" || &header[8..] != b"AI\x02" {
        return Err(io::Error::other("expected a type 2 AppImage"));
    }
    Ok(metadata)
}

pub(super) fn prepare(payload: &Path, candidate: &Path) -> io::Result<()> {
    validate(payload)?;
    let mut output = fs::File::create_new(candidate)?;
    io::copy(&mut fs::File::open(payload)?, &mut output)?;
    output.set_permissions(fs::Permissions::from_mode(0o755))?;
    output.sync_all()
}

pub(super) fn command(image: &Path) -> Command {
    let mut command = Command::new(image);
    for name in ["APPDIR", "APPIMAGE", "ARGV0", "OWD", "TARGET_APPIMAGE"] {
        command.env_remove(name);
    }
    if std::env::var_os("APPDIR").is_some_and(|directory| is_extracted(Path::new(&directory))) {
        command
            .env("APPIMAGE_EXTRACT_AND_RUN", "1")
            .env("NO_CLEANUP", "1");
    }
    command
}

pub(super) fn launch(image: &Path) -> io::Result<()> {
    command(image)
        .env_remove("NO_CLEANUP")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()?;
    Ok(())
}

fn is_extracted(directory: &Path) -> bool {
    directory
        .file_name()
        .is_some_and(|name| name.as_encoded_bytes().starts_with(b"appimage_extracted_"))
}

#[cfg(test)]
mod tests {
    use soular_test_support::TestResult;

    use super::*;

    #[test]
    fn a_wrong_package_or_symlink_cannot_become_an_executable_update() -> TestResult {
        let scratch = tempfile::tempdir()?;
        let payload = scratch.path().join("download");
        let candidate = scratch.path().join("Soular");
        fs::write(&payload, b"an unrelated package")?;
        assert!(prepare(&payload, &candidate).is_err());
        assert!(!candidate.exists());
        let image = b"\x7fELF\x02\x01\x01\x00AI\x02";
        fs::write(&payload, image)?;
        let link = scratch.path().join("link");
        std::os::unix::fs::symlink(&payload, &link)?;
        assert!(prepare(&link, &candidate).is_err());
        assert!(!candidate.exists());
        prepare(&payload, &candidate)?;
        assert_eq!(fs::read(&candidate)?, image);
        assert_eq!(candidate.metadata()?.permissions().mode() & 0o777, 0o755);
        Ok(())
    }
}
