use super::*;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn release() -> Manifest {
    Manifest {
        version: "0.6.10".to_owned(),
        commit: "a".repeat(40),
        packages: TARGETS
            .into_iter()
            .map(|target| {
                (
                    target.to_owned(),
                    Package {
                        size_bytes: target.len() as u64,
                        sha256: Sha256::from_content(target.as_bytes()),
                    },
                )
            })
            .collect(),
    }
}

#[test]
fn package_names_match_the_downloads_for_each_native_target() -> TestResult {
    let downloads = [
        ("x86_64-pc-windows-msvc", "soular-windows-x64-0.6.10.exe"),
        (
            "x86_64-unknown-linux-gnu",
            "soular-linux-x64-0.6.10.appimage",
        ),
    ];
    assert_eq!(downloads.len(), TARGETS.len());
    for (target, name) in downloads {
        assert!(TARGETS.contains(&target));
        assert_eq!(package_name("0.6.10", target)?, name);
    }
    Ok(())
}

#[test]
fn signature_covers_version_commit_and_each_native_package() -> TestResult {
    let private = generate_key()?;
    let key = verification_key(&private)?;
    let manifest = release();
    let signed = manifest.sign(&private)?;
    assert_eq!(Manifest::verify(signed.as_slice(), &key)?, manifest);
    assert!(matches!(
        Manifest::verify(signed.as_slice(), &verification_key(&generate_key()?)?),
        Err(ReleaseError::Signature)
    ));
    let encoded = String::from_utf8(signed)?;
    for field in [
        &manifest.version,
        &manifest.commit,
        &manifest.packages[WINDOWS_X64].sha256.to_string(),
        &manifest.packages[LINUX_X64].sha256.to_string(),
    ] {
        let tampered = encoded.replace(field, "different");
        assert!(matches!(
            Manifest::verify(tampered.as_bytes(), &key),
            Err(ReleaseError::Signature)
        ));
    }
    assert!(Manifest::verify(io::repeat(b' '), &key).is_err());
    Ok(())
}

#[test]
fn upgrades_require_a_newer_stable_version() -> TestResult {
    let manifest = release();
    assert!(manifest.is_newer_than("0.6.9")?);
    assert!(!manifest.is_newer_than("0.6.10")?);
    assert!(!manifest.is_newer_than("0.7.0")?);
    assert!(package_name("0.6.10", "x86_64-pc-windows-msvc/../../bad").is_err());
    for version in ["0.6.10-rc.1", "0.6.10+build", "0.6", "0.6.10/other"] {
        assert!(package_name(version, WINDOWS_X64).is_err());
    }
    Ok(())
}

#[test]
fn signing_requires_exactly_the_supported_desktop_targets() -> TestResult {
    let key = generate_key()?;
    for target in TARGETS {
        let mut manifest = release();
        manifest.packages.remove(target);
        assert!(matches!(manifest.sign(&key), Err(ReleaseError::Packages)));
    }
    let mut manifest = release();
    let other = "i686-pc-windows-msvc";
    assert!(matches!(
        package_name(&manifest.version, other),
        Err(ReleaseError::Target)
    ));
    manifest
        .packages
        .insert(other.to_owned(), manifest.packages[WINDOWS_X64].clone());
    assert!(matches!(manifest.sign(&key), Err(ReleaseError::Packages)));
    manifest.packages.remove(WINDOWS_X64);
    assert!(matches!(manifest.sign(&key), Err(ReleaseError::Packages)));
    Ok(())
}

#[test]
fn streaming_rejects_corruption_truncation_overruns_and_other_platforms() -> TestResult {
    let manifest = release();
    let package = &manifest.packages[WINDOWS_X64];
    let mut output = Vec::new();
    package.download(WINDOWS_X64.as_bytes(), &mut output)?;
    assert_eq!(output, WINDOWS_X64.as_bytes());
    for invalid in [&output[1..], LINUX_X64.as_bytes(), &vec![0; output.len()]] {
        assert!(matches!(
            package.download(invalid, io::sink()),
            Err(ReleaseError::Content)
        ));
    }
    output.clear();
    assert!(package.download(io::repeat(0), &mut output).is_err());
    assert_eq!(output.len(), WINDOWS_X64.len() + 1);
    Ok(())
}
