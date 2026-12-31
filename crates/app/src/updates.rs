mod install;

use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

use directories::ProjectDirs;
use soular_release::{FEED_NAME, Manifest, Package, package_name};

pub(crate) use install::finish_install;

const RELEASES: &str = "https://github.com/jotalanusse/soular/releases";
const KEY: Option<&str> = option_env!("SOULAR_UPDATE_PUBLIC_KEY");
const TARGET: &str = env!("SOULAR_TARGET");
const VERSION: &str = env!("SOULAR_VERSION");
const CHECK_TIMEOUT: Duration = Duration::from_secs(15);
const TRANSPORT_TIMEOUT: Duration = Duration::from_secs(30);
const INSTALL_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Update {
    pub(crate) version: String,
    package: Package,
}

impl Update {
    #[cfg(test)]
    pub(crate) fn for_test(version: &str) -> Self {
        Self {
            version: version.to_owned(),
            package: Package {
                size_bytes: 1,
                sha256: soular_ids::Sha256::from_content(&[0]),
            },
        }
    }
}

pub(crate) fn is_packaged() -> bool {
    !cfg!(test) && KEY.is_some()
}

pub(crate) fn check() -> Result<Option<Update>, String> {
    let key = KEY.ok_or("Missing update key")?;
    let feed = fetch(
        &format!("{RELEASES}/latest/download/{FEED_NAME}"),
        CHECK_TIMEOUT,
    )?;
    let mut manifest = Manifest::verify(feed, key).map_err(|error| error.to_string())?;
    if !manifest
        .is_newer_than(VERSION)
        .map_err(|error| error.to_string())?
    {
        return Ok(None);
    }
    let package = manifest.packages.remove(TARGET).ok_or("Missing platform")?;
    Ok(Some(Update {
        version: manifest.version,
        package,
    }))
}

pub(crate) fn install(update: &Update) -> Result<(), String> {
    let name = package_name(&update.version, TARGET).map_err(|error| error.to_string())?;
    let url = format!("{RELEASES}/download/v{}/{name}", update.version);
    let stream = fetch(&url, INSTALL_TIMEOUT)?;
    let (_, extension) = name.rsplit_once('.').ok_or("Missing extension")?;
    let mut staged = tempfile::Builder::new()
        .prefix("soular-")
        .suffix(&format!(".{extension}"))
        .tempfile_in(staging_directory()?)
        .map_err(|error| error.to_string())?;
    update
        .package
        .download(stream, &mut staged)
        .map_err(|error| error.to_string())?;
    staged
        .as_file()
        .sync_all()
        .map_err(|error| error.to_string())?;
    install::handoff(staged.into_temp_path())
}

fn fetch(url: &str, timeout: Duration) -> Result<impl Read + use<>, String> {
    let client = ureq::Agent::config_builder()
        .https_only(true)
        .timeout_global(Some(timeout))
        .timeout_connect(Some(TRANSPORT_TIMEOUT))
        .timeout_per_read(Some(TRANSPORT_TIMEOUT))
        .timeout_per_write(Some(TRANSPORT_TIMEOUT))
        .user_agent(concat!("Soular/", env!("SOULAR_VERSION")))
        .build()
        .new_agent();
    let response = client.get(url).call().map_err(|_| "Release unavailable")?;
    if !response.status().is_success() {
        return Err("Release unavailable".to_owned());
    }
    Ok(response.into_body().into_reader())
}

fn staging_directory() -> Result<PathBuf, String> {
    let project = ProjectDirs::from("", "", "Soular").ok_or("No application cache")?;
    let directory = project.cache_dir().join("updates");
    fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    if !directory
        .symlink_metadata()
        .is_ok_and(|metadata| metadata.is_dir())
    {
        return Err("Invalid update directory".to_owned());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))
            .map_err(|error| error.to_string())?;
    }
    Ok(directory)
}
