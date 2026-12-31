mod appimage;
#[cfg(test)]
mod tests;

use std::fs::{self, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::{Mutex, mpsc};
use std::time::Duration;

use tempfile::{Builder, TempPath};

const STAGE_PREFIX: &str = ".soular-update-";
const FINISH_UPDATE: &str = "--finish-soular-update";
const HELPER_TIMEOUT: Duration = Duration::from_secs(30);
const READY: u8 = b'R';
const INSTALL: u8 = b'I';
static EXIT_SIGNAL: Mutex<Option<ChildStdin>> = Mutex::new(None);

pub(super) fn handoff(payload: TempPath) -> io::Result<()> {
    let mut signal = EXIT_SIGNAL
        .lock()
        .map_err(|_| io::Error::other("update lock unavailable"))?;
    if signal.is_some() {
        return Err(io::Error::other("update already in progress"));
    }
    let installed = appimage::current()?;
    let stage = Builder::new()
        .prefix(STAGE_PREFIX)
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in(parent(&installed)?)?;
    let candidate = stage
        .path()
        .join(installed.file_name().ok_or_else(invalid_path)?);
    appimage::prepare(&payload, &candidate)?;
    drop(payload);
    *signal = Some(start_helper(&mut appimage::command(&candidate))?);
    let _ = stage.keep();
    Ok(())
}

pub(super) fn finish_install() -> bool {
    if std::env::args_os()
        .nth(1)
        .is_none_or(|arg| arg != FINISH_UPDATE)
    {
        return false;
    }
    if let Err(error) = finish() {
        tracing::error!(event = "update.install_failed", reason = ?error.kind(), "update installation failed");
    }
    true
}

fn start_helper(command: &mut Command) -> io::Result<ChildStdin> {
    let mut child = command
        .arg(FINISH_UPDATE)
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut input = child
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("missing update pipe"))?;
    let mut output = child
        .stdout
        .take()
        .ok_or_else(|| io::Error::other("missing update pipe"))?;
    let (ready, response) = mpsc::channel();
    std::thread::Builder::new().spawn(move || {
        let mut marker = [0];
        if output.read_exact(&mut marker).is_ok() && marker == [READY] {
            let _ = ready.send(());
        }
    })?;
    if response.recv_timeout(HELPER_TIMEOUT).is_err() {
        let _ = child.kill();
        let _ = child.wait();
        return Err(io::Error::other("update helper did not start"));
    }
    input.write_all(&[INSTALL])?;
    Ok(input)
}

fn finish() -> io::Result<()> {
    let candidate = appimage::current()?;
    let installed = destination(&candidate)?;
    let original = appimage::validate(&installed)?;
    wait_for_shutdown(io::stdin().lock(), io::stdout().lock())?;
    let current = installed.symlink_metadata()?;
    if current.dev() != original.dev() || current.ino() != original.ino() {
        return Err(io::Error::other("installation changed during shutdown"));
    }
    let result = replace(&candidate, &installed, appimage::launch);
    result.and(fs::remove_dir(parent(&candidate)?))
}

fn wait_for_shutdown(mut input: impl Read, mut output: impl Write) -> io::Result<()> {
    output.write_all(&[READY])?;
    output.flush()?;
    let mut approval = [0];
    input.read_exact(&mut approval)?;
    if approval != [INSTALL] || input.read(&mut approval)? != 0 {
        return Err(io::Error::other("invalid update handoff"));
    }
    Ok(())
}

fn replace(
    candidate: &Path,
    installed: &Path,
    launch: impl Fn(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let backup = parent(candidate)?.join(".previous");
    if let Err(error) = fs::hard_link(installed, &backup) {
        launch(installed)?;
        return Err(error);
    }
    if let Err(error) = fs::rename(candidate, installed) {
        fs::remove_file(&backup)?;
        launch(installed)?;
        return Err(error);
    }
    if let Err(error) = launch(installed) {
        fs::rename(backup, installed)?;
        launch(installed)?;
        return Err(error);
    }
    fs::remove_file(backup)
}

fn destination(candidate: &Path) -> io::Result<PathBuf> {
    let stage = parent(candidate)?;
    let metadata = stage.symlink_metadata()?;
    if !metadata.is_dir()
        || metadata.mode() & 0o077 != 0
        || !stage
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|name| name.starts_with(STAGE_PREFIX))
    {
        return Err(invalid_path());
    }
    Ok(parent(stage)?.join(candidate.file_name().ok_or_else(invalid_path)?))
}

fn parent(path: &Path) -> io::Result<&Path> {
    path.parent().ok_or_else(invalid_path)
}

fn invalid_path() -> io::Error {
    io::Error::other("invalid installation path")
}
