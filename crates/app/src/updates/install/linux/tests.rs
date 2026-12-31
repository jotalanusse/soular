use std::cell::Cell;

use soular_test_support::TestResult;

use super::*;

#[test]
fn installing_an_executable_preserves_its_name_and_launches_from_the_final_path() -> TestResult {
    let scratch = tempfile::tempdir()?;
    let installed = scratch.path().join("Soular's & data");
    let stage = Builder::new()
        .prefix(STAGE_PREFIX)
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in(scratch.path())?;
    let candidate = stage.path().join("Soular's & data");
    fs::copy("/usr/bin/false", &installed)?;
    fs::copy("/usr/bin/true", &candidate)?;
    assert_eq!(destination(&candidate)?, installed);
    replace(&candidate, &installed, |path| {
        assert_eq!(path, installed);
        assert!(Command::new(path).status()?.success());
        Ok(())
    })?;
    assert_eq!(fs::read_dir(stage.path())?.count(), 0);
    assert!(Command::new(installed).status()?.success());
    Ok(())
}

#[test]
fn a_failed_launch_restores_and_restarts_the_previous_executable() -> TestResult {
    let scratch = tempfile::tempdir()?;
    let installed = scratch.path().join("soular.appimage");
    let stage = tempfile::tempdir_in(scratch.path())?;
    let candidate = stage.path().join("soular.appimage");
    fs::copy("/usr/bin/true", &installed)?;
    fs::copy("/usr/bin/false", &candidate)?;
    fs::set_permissions(&candidate, Permissions::from_mode(0o644))?;
    let original = installed.metadata()?.ino();
    let relaunched = Cell::new(false);
    let result = replace(&candidate, &installed, |path| {
        assert_eq!(path, installed);
        assert!(Command::new(path).status()?.success());
        relaunched.set(true);
        Ok(())
    });
    assert!(matches!(result, Err(error) if error.kind() == io::ErrorKind::PermissionDenied));
    assert!(relaunched.get());
    assert_eq!(installed.metadata()?.ino(), original);
    assert_eq!(fs::read_dir(stage.path())?.count(), 0);
    Ok(())
}

#[test]
fn a_helper_outside_its_private_staging_directory_cannot_replace_an_installation() -> TestResult {
    let scratch = tempfile::tempdir()?;
    assert!(destination(&scratch.path().join("Soular")).is_err());
    let directory = scratch.path().join(format!("{STAGE_PREFIX}shared"));
    fs::create_dir(&directory)?;
    fs::set_permissions(&directory, Permissions::from_mode(0o755))?;
    assert!(destination(&directory.join("Soular")).is_err());
    let link = scratch.path().join(format!("{STAGE_PREFIX}link"));
    std::os::unix::fs::symlink(scratch.path(), &link)?;
    assert!(destination(&link.join("Soular")).is_err());
    Ok(())
}

#[test]
fn a_child_that_exits_before_receiving_handoff_never_authorizes_shutdown() {
    assert!(start_helper(&mut Command::new("/usr/bin/false")).is_err());
}

#[test]
fn installation_requires_explicit_approval_followed_by_the_parent_closing_its_pipe() -> TestResult {
    for bytes in [b"".as_slice(), &[READY], &[INSTALL, INSTALL]] {
        assert!(wait_for_shutdown(bytes, io::sink()).is_err());
    }
    let mut marker = Vec::new();
    wait_for_shutdown([INSTALL].as_slice(), &mut marker)?;
    assert_eq!(marker, [READY]);
    Ok(())
}

#[test]
fn a_missing_candidate_leaves_the_installed_executable_in_place_and_restarts_it() -> TestResult {
    let scratch = tempfile::tempdir()?;
    let installed = scratch.path().join("soular.appimage");
    fs::copy("/usr/bin/true", &installed)?;
    let original = installed.metadata()?.ino();
    let stage = tempfile::tempdir_in(scratch.path())?;
    let candidate = stage.path().join("soular.appimage");
    let relaunched = Cell::new(false);
    let result = replace(&candidate, &installed, |path| {
        assert_eq!(path.metadata()?.ino(), original);
        assert!(Command::new(path).status()?.success());
        relaunched.set(true);
        Ok(())
    });
    assert!(matches!(result, Err(error) if error.kind() == io::ErrorKind::NotFound));
    assert!(relaunched.get());
    assert_eq!(installed.metadata()?.ino(), original);
    assert_eq!(fs::read_dir(stage.path())?.count(), 0);
    Ok(())
}
