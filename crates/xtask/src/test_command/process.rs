#[cfg(unix)]
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use crate::error::{FileError, ProgramError, TestError, XtaskError};
use crate::files::{create_directory, read_bytes};

const TIMEOUT: Duration = Duration::from_mins(30);
const POLL_INTERVAL: Duration = Duration::from_millis(20);
static CANCELLED: AtomicBool = AtomicBool::new(false);

pub(super) fn initialize() -> Result<(), XtaskError> {
    static HANDLER: OnceLock<Result<(), Arc<ctrlc::Error>>> = OnceLock::new();
    if let Err(source) = HANDLER.get_or_init(|| {
        ctrlc::set_handler(|| CANCELLED.store(true, Ordering::SeqCst)).map_err(Arc::new)
    }) {
        return Err(TestError::TestCancellationHandler {
            source: Arc::clone(source),
        }
        .into());
    }
    check_cancelled()
}

pub(super) fn check_cancelled() -> Result<(), XtaskError> {
    ensure_running(&CANCELLED)
}

#[cfg(test)]
pub(super) fn run(command: &mut Command, program: &str) -> Result<ExitStatus, XtaskError> {
    run_with_timeout(command, program, TIMEOUT)
}

pub(super) fn run_with_timeout(
    command: &mut Command,
    program: &str,
    timeout: Duration,
) -> Result<ExitStatus, XtaskError> {
    let mut child = spawn(command, program, &CANCELLED)?;
    wait(&mut child, program, timeout, &CANCELLED)
}

pub(super) fn capture(
    command: &mut Command,
    root: &Path,
    program: &str,
) -> Result<Vec<u8>, XtaskError> {
    capture_with_timeout(command, root, program, TIMEOUT)
}

pub(super) fn capture_with_timeout(
    command: &mut Command,
    root: &Path,
    program: &str,
    timeout: Duration,
) -> Result<Vec<u8>, XtaskError> {
    let directory = root.join("target/xtask/tests");
    create_directory(&directory)?;
    let unwritable = |source| FileError::FileUnwritable {
        path: directory.clone(),
        source,
    };
    let output = tempfile::Builder::new()
        .suffix(".jsonl")
        .tempfile_in(&directory)
        .map_err(unwritable)?;
    command.stdout(Stdio::from(
        output.as_file().try_clone().map_err(unwritable)?,
    ));
    let status = run_with_timeout(command, program, timeout)?;
    if !status.success() {
        let (_, path) = output.keep().map_err(|error| unwritable(error.error))?;
        return Err(ProgramError::CapturedProgramFailed {
            program: program.to_owned(),
            status,
            path,
        }
        .into());
    }
    Ok(read_bytes(output.path())?)
}

pub(super) fn require_success(program: &str, status: ExitStatus) -> Result<(), XtaskError> {
    if status.success() {
        Ok(())
    } else {
        Err(ProgramError::ProgramFailed {
            program: program.to_owned(),
            status,
        }
        .into())
    }
}

fn ensure_running(cancelled: &AtomicBool) -> Result<(), XtaskError> {
    if cancelled.load(Ordering::SeqCst) {
        Err(XtaskError::Test(TestError::TestInterrupted))
    } else {
        Ok(())
    }
}

fn spawn(
    command: &mut Command,
    program: &str,
    cancelled: &AtomicBool,
) -> Result<Child, XtaskError> {
    ensure_running(cancelled)?;
    #[cfg(unix)]
    command.process_group(0);
    #[cfg(any(unix, windows))]
    {
        command
            .spawn()
            .map_err(|source| unavailable(program, source))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = command;
        Err(unavailable(
            program,
            std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "test process-tree cleanup requires Unix or Windows",
            ),
        ))
    }
}

fn wait(
    child: &mut Child,
    program: &str,
    timeout: Duration,
    cancelled: &AtomicBool,
) -> Result<ExitStatus, XtaskError> {
    let started = Instant::now();
    loop {
        if cancelled.load(Ordering::SeqCst) {
            stop(child, program)?;
            return Err(XtaskError::Test(TestError::TestInterrupted));
        }
        if let Some(status) = child
            .try_wait()
            .map_err(|source| unavailable(program, source))?
        {
            return Ok(status);
        }
        if started.elapsed() >= timeout {
            stop(child, program)?;
            return Err(TestError::TestTimeout {
                program: program.to_owned(),
                timeout_seconds: timeout.as_secs(),
            }
            .into());
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

fn stop(child: &mut Child, program: &str) -> Result<(), XtaskError> {
    let cleanup = terminate_group(child);
    if cleanup.is_err() {
        let _ = child.kill();
    }
    child
        .wait()
        .map_err(|source| unavailable(program, source))?;
    cleanup
}

fn terminate_group(child: &Child) -> Result<(), XtaskError> {
    #[cfg(unix)]
    let mut command = {
        let mut command = Command::new("/bin/kill");
        command.args(["-KILL", "--", &format!("-{}", child.id())]);
        command
    };
    #[cfg(windows)]
    let mut command = {
        let mut command = Command::new("taskkill.exe");
        command.args(["/T", "/F", "/PID", &child.id().to_string()]);
        command
    };
    #[cfg(any(unix, windows))]
    {
        let program = format!("terminate test process group {}", child.id());
        let status = command
            .status()
            .map_err(|source| unavailable(&program, source))?;
        require_success(&program, status)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = child;
        Err(unavailable(
            "terminate test process group",
            std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "test process-tree cleanup requires Unix or Windows",
            ),
        ))
    }
}

fn unavailable(program: &str, source: std::io::Error) -> XtaskError {
    ProgramError::ProgramUnavailable {
        program: program.to_owned(),
        source,
    }
    .into()
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::*;
    #[cfg(unix)]
    use soular_test_support::{TemporaryDirectory, TestResult};

    #[cfg(unix)]
    #[test]
    fn capture_accepts_output_larger_than_a_pipe_buffer() -> TestResult {
        let directory = TemporaryDirectory::new("test-runner-capture")?;
        let bytes = capture(
            Command::new("head").args(["-c", "262144", "/dev/zero"]),
            directory.path(),
            "head",
        )?;
        assert_eq!(bytes, vec![0; 262_144]);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_child_past_its_deadline_is_killed_and_reaped() -> TestResult {
        let mut child = spawn(
            Command::new("sleep").arg("10"),
            "sleep",
            &AtomicBool::new(false),
        )?;
        assert!(matches!(
            wait(
                &mut child,
                "sleep",
                Duration::from_millis(1),
                &AtomicBool::new(false)
            ),
            Err(XtaskError::Test(TestError::TestTimeout { .. }))
        ));
        assert!(child.try_wait()?.is_some());
        Ok(())
    }

    #[cfg(unix)]
    fn descendant_process(directory: &Path) -> TestResult<(Child, std::path::PathBuf)> {
        let marker = directory.join("survived");
        let ready = directory.join("ready");
        let mut command = Command::new("sh");
        command
            .args([
                "-c",
                "(printf ready > \"$2\"; sleep 1; printf survived > \"$1\") & wait",
                "test-cleanup",
            ])
            .arg(&marker)
            .arg(&ready);
        let mut child = spawn(
            &mut command,
            "descendant cleanup test",
            &AtomicBool::new(false),
        )?;
        let started = Instant::now();
        while !ready.is_file() && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(POLL_INTERVAL);
        }
        if !ready.is_file() {
            stop(&mut child, "descendant cleanup test")?;
            return Err("the descendant did not start".into());
        }
        Ok((child, marker))
    }

    #[cfg(unix)]
    #[test]
    fn timeout_kills_descendants_before_they_can_write_a_marker() -> TestResult {
        let directory = TemporaryDirectory::new("test-runner-descendant-timeout")?;
        let (mut child, marker) = descendant_process(directory.path())?;
        assert!(matches!(
            wait(
                &mut child,
                "descendant timeout test",
                Duration::from_millis(1),
                &AtomicBool::new(false)
            ),
            Err(XtaskError::Test(TestError::TestTimeout { .. }))
        ));
        std::thread::sleep(Duration::from_millis(1100));
        assert!(!marker.exists(), "a descendant survived the timeout");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn cancellation_kills_descendants_before_they_can_write_a_marker() -> TestResult {
        let directory = TemporaryDirectory::new("test-runner-descendant-cancel")?;
        let (mut child, marker) = descendant_process(directory.path())?;
        let cancelled = AtomicBool::new(false);
        let outcome = std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(POLL_INTERVAL);
                cancelled.store(true, Ordering::SeqCst);
            });
            wait(
                &mut child,
                "descendant cancellation test",
                Duration::from_secs(5),
                &cancelled,
            )
        });
        assert!(matches!(
            outcome,
            Err(XtaskError::Test(TestError::TestInterrupted))
        ));
        assert!(child.try_wait()?.is_some());
        std::thread::sleep(Duration::from_millis(1100));
        assert!(!marker.exists(), "a descendant survived cancellation");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn cancellation_prevents_starting_a_new_child() -> TestResult {
        let directory = TemporaryDirectory::new("test-runner-cancel-before-spawn")?;
        let marker = directory.path().join("started");
        let mut command = Command::new("sh");
        command
            .args(["-c", "printf started > \"$1\"", "cancelled-child"])
            .arg(&marker);
        assert!(matches!(
            spawn(&mut command, "cancelled child", &AtomicBool::new(true)),
            Err(XtaskError::Test(TestError::TestInterrupted))
        ));
        assert!(!marker.exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_capture_does_not_return_successful_output() -> TestResult {
        let directory = TemporaryDirectory::new("test-runner-failed-capture")?;
        let result = capture(
            Command::new("sh").args(["-c", "printf kept; exit 7"]),
            directory.path(),
            "sh",
        );
        let Err(XtaskError::Program(ProgramError::CapturedProgramFailed { path, .. })) = result
        else {
            return Err(format!("{result:?}").into());
        };
        assert_eq!(std::fs::read_to_string(path)?, "kept");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_successful_capture_leaves_no_file() -> TestResult {
        let directory = TemporaryDirectory::new("test-runner-capture-cleanup")?;
        capture(&mut Command::new("true"), directory.path(), "true")?;
        let captures = std::fs::read_dir(directory.path().join("target/xtask/tests"))?;
        assert_eq!(captures.count(), 0);
        Ok(())
    }
}
