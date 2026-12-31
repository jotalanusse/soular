use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use soular_game_data::{
    ARTWORK_RELEASE_PATH, ArtworkFile, ArtworkFormat, ArtworkManifest, ArtworkRelease,
    DESKTOP_ARTWORK_PATH, replay_catalog_path,
};
use soular_ids::StringToken;
use soular_store::Stores;

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo::rerun-if-env-changed=SOULAR_VERSION");
    println!("cargo::rerun-if-env-changed=SOULAR_UPDATE_PUBLIC_KEY");
    if std::env::var("CARGO_CFG_TARGET_ARCH")? != "x86_64"
        || !matches!(
            std::env::var("CARGO_CFG_TARGET_OS")?.as_str(),
            "linux" | "windows"
        )
    {
        return Err("Soular requires x64 Linux or Windows".into());
    }
    let version =
        std::env::var("SOULAR_VERSION").unwrap_or_else(|_| env!("CARGO_PKG_VERSION").to_owned());
    soular_release::stable_version(&version)?;
    let target = std::env::var("TARGET")?;
    if let Ok(key) = std::env::var("SOULAR_UPDATE_PUBLIC_KEY") {
        soular_release::public_key(&key)?;
        soular_release::package_name(&version, &target)?;
        println!("cargo::rustc-env=SOULAR_UPDATE_PUBLIC_KEY={key}");
    }
    println!("cargo::rustc-env=SOULAR_TARGET={target}");
    println!("cargo::rustc-env=SOULAR_VERSION={version}");
    println!("cargo::rerun-if-changed=migrations");
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for directory in [
        workspace.join(DESKTOP_ARTWORK_PATH),
        workspace.join(ARTWORK_RELEASE_PATH),
        Stores::in_workspace(&workspace).versions(),
    ] {
        println!("cargo::rerun-if-changed={}", directory.display());
    }

    let (release, bundle) = ArtworkRelease::open(&workspace)?;
    println!(
        "cargo::rustc-env=SOULAR_ARTWORK_SHA256={}",
        release.manifest_sha256
    );
    println!(
        "cargo::rustc-env=SOULAR_PORTRAIT_GAME_VERSION={}",
        bundle.game_version
    );
    let mut code = String::new();
    write_images(&workspace, &bundle, &mut code)?;
    write_catalogs(&workspace, &release, &bundle, &mut code)?;
    write_portrait_layouts(&workspace, &bundle, &mut code)?;
    let output = PathBuf::from(std::env::var_os("OUT_DIR").ok_or("Cargo did not set OUT_DIR")?);
    let output = output.join("artwork.rs");
    if !fs::read_to_string(&output).is_ok_and(|current| current == code) {
        fs::write(output, code)?;
    }
    Ok(())
}

fn image_path(asset: &ArtworkFile) -> String {
    format!("artwork/images/{}.{}", asset.sha256, asset.extension())
}

fn write_images(
    workspace: &Path,
    bundle: &ArtworkManifest,
    code: &mut String,
) -> Result<(), Box<dyn Error>> {
    let mut paths = BTreeMap::new();
    let mut images = BTreeMap::new();
    for (key, asset) in &bundle.assets {
        let next = images.len();
        let index = *images.entry(asset.sha256).or_insert(next);
        if index == next {
            let path = image_path(asset);
            if paths.insert(path.clone(), index).is_some() {
                return Err(format!("duplicate artwork path {path}").into());
            }
            let is_vector = asset.format == ArtworkFormat::Svg;
            let file = asset.path(workspace);
            let file = file.to_str().ok_or("artwork paths must be UTF-8")?;
            writeln!(
                code,
                "static IMAGE_{index}: EmbeddedArtwork = EmbeddedArtwork {{ path: {path:?}, is_vector: {is_vector}, bytes: include_bytes!({file:?}) }};"
            )?;
        }
        if paths.insert(format!("artwork/{key}"), index).is_some() {
            return Err(format!("duplicate artwork key {key}").into());
        }
    }
    code.push_str("static ARTWORK: &[(&str, &EmbeddedArtwork)] = &[\n");
    for (path, index) in paths {
        writeln!(code, "({path:?}, &IMAGE_{index}),")?;
    }
    code.push_str("];\n");
    Ok(())
}

fn write_catalogs(
    workspace: &Path,
    release: &ArtworkRelease,
    bundle: &ArtworkManifest,
    code: &mut String,
) -> Result<(), Box<dyn Error>> {
    let mut catalogs = BTreeMap::new();
    let mut versions = BTreeMap::new();
    for (build, digest) in release.catalogs() {
        let next = catalogs.len();
        let index = *catalogs.entry(digest).or_insert(next);
        versions.insert(build, index);
        if index != next {
            continue;
        }
        let mut ids = BTreeSet::new();
        for name in bundle.shop_items[&build].keys() {
            if !ids.insert(StringToken::from_name(name)) {
                return Err(format!("shop item ID collision in build {build}: {name}").into());
            }
        }
        let path = replay_catalog_path(workspace, digest);
        let path = path.to_str().ok_or("catalog paths must be UTF-8")?;
        writeln!(
            code,
            "static CATALOG_{index}: Catalog = LazyLock::new(|| ReplayArtwork::read(include_bytes!({path:?})));"
        )?;
    }
    code.push_str("static REPLAY_CATALOGS: &[(GameVersion, &Catalog)] = &[\n");
    for (build, index) in versions {
        writeln!(code, "(GameVersion({build}), &CATALOG_{index}),")?;
    }
    code.push_str("];\n");
    Ok(())
}

fn write_portrait_layouts(
    workspace: &Path,
    bundle: &ArtworkManifest,
    code: &mut String,
) -> Result<(), Box<dyn Error>> {
    code.push_str("static PORTRAITS: &[((HeroId, HeroArt), PortraitArtwork)] = &[\n");
    for (hero, roles) in &bundle.hero_art {
        for (role, key) in roles {
            if !role.needs_portrait_layout() {
                continue;
            }
            let asset = bundle
                .assets
                .get(key)
                .ok_or_else(|| format!("hero {hero} role {role:?} has no bundled asset {key}"))?;
            let file = asset.path(workspace);
            let path = image_path(asset);
            let (width, height) = portrait_dimensions(&file, asset.format)
                .map_err(|error| io::Error::other(format!("{}: {error}", file.display())))?;
            writeln!(
                code,
                "    ((HeroId({}), HeroArt::{role:?}), PortraitArtwork::new({path:?}, {width:?}, {height:?})),",
                hero.0
            )?;
        }
    }
    code.push_str("];\n");
    Ok(())
}

fn portrait_dimensions(path: &Path, format: ArtworkFormat) -> Result<(f64, f64), Box<dyn Error>> {
    if format == ArtworkFormat::Svg {
        let size = usvg::Tree::from_data(&fs::read(path)?, &usvg::Options::default())?.size();
        return Ok((f64::from(size.width()), f64::from(size.height())));
    }
    let (width, height) = image::ImageReader::open(path)?
        .with_guessed_format()?
        .into_dimensions()?;
    Ok((f64::from(width), f64::from(height)))
}
