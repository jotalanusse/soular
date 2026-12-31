use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};
use std::path::Path;
use std::process::Command;

use soular_game_data::{ArtworkFile, ArtworkFormat, PresentationKind, PresentationMember};
use soular_ids::Sha256;

use crate::error::{ProgramError, XtaskError};
use crate::files::{create_directory, read_bytes};
use crate::game_data::fetch_assets_command::invalid;

struct Image<'catalog> {
    member: &'catalog PresentationMember,
    source_extension: &'static str,
    format: ArtworkFormat,
}

impl<'catalog> Image<'catalog> {
    fn from_member(member: &'catalog PresentationMember) -> Result<Self, XtaskError> {
        let path = Path::new(&member.path);
        let (source_extension, format) = match member.kind {
            PresentationKind::Texture => ("vtex_c", ArtworkFormat::Png),
            PresentationKind::Vector => ("vsvg_c", ArtworkFormat::Svg),
            PresentationKind::Image => {
                let format = match path.extension().and_then(|extension| extension.to_str()) {
                    Some("jpeg") => Some(ArtworkFormat::Jpg),
                    extension => extension.and_then(ArtworkFormat::from_extension),
                }
                .ok_or_else(|| invalid(path, "unsupported standalone image format"))?;
                (format.extension(), format)
            }
            PresentationKind::Material
            | PresentationKind::Layout
            | PresentationKind::Style
            | PresentationKind::Script
            | PresentationKind::DynamicImages
            | PresentationKind::Map
            | PresentationKind::MapEntities
            | PresentationKind::Definition => return Err(invalid(path, "expected an image")),
        };
        Ok(Self {
            member,
            source_extension,
            format,
        })
    }

    fn source_file(&self) -> String {
        format!("{}.{}", self.member.payload_sha256, self.source_extension)
    }

    fn decoded_file(&self) -> String {
        format!("{}.{}", self.member.payload_sha256, self.format.extension())
    }
}

pub(super) fn export(
    root: &Path,
    converter: &Path,
    scratch: &Path,
    candidate: &Path,
    assets: &BTreeMap<String, PresentationMember>,
) -> Result<BTreeMap<String, ArtworkFile>, XtaskError> {
    let input = scratch.join("compiled");
    let decoded = scratch.join("decoded");
    create_directory(&input)?;
    create_directory(&decoded)?;
    let images: BTreeMap<_, _> = assets
        .iter()
        .map(|(key, member)| Ok((key, Image::from_member(member)?)))
        .collect::<Result<_, XtaskError>>()?;
    let mut sources = BTreeSet::new();
    let mut needs_converter = false;
    for image in images.values() {
        let file = image.source_file();
        if !sources.insert((file.clone(), image.member.path.as_str())) {
            continue;
        }
        let bytes = image
            .member
            .read(root)
            .map_err(|error| invalid(Path::new(&image.member.path), error.to_string()))?;
        let directory = if image.source_extension == image.format.extension() {
            &decoded
        } else {
            needs_converter = true;
            &input
        };
        soular_store::write_once(&directory.join(file), &bytes)?;
    }
    if needs_converter {
        run_converter(converter, scratch, &input, &decoded)?;
    }

    let mut digests = BTreeMap::new();
    let mut files = BTreeMap::new();
    for (key, image) in images {
        let binding = |sha256| ArtworkFile {
            format: image.format,
            sha256,
            source_path: image.member.path.clone(),
            source_sha256: image.member.payload_sha256,
        };
        let path = decoded.join(image.decoded_file());
        let file = match digests.entry(path) {
            Entry::Occupied(entry) => binding(*entry.get()),
            Entry::Vacant(entry) => {
                let bytes = read_bytes(entry.key())?;
                if !image.format.matches_bytes(&bytes) {
                    return Err(invalid(
                        entry.key(),
                        format!(
                            "converter did not produce a valid {} image for {key}",
                            image.format.extension()
                        ),
                    ));
                }
                let hash = Sha256::from_content(&bytes);
                let file = binding(hash);
                soular_store::write_once(&file.path(candidate), &bytes)?;
                entry.insert(hash);
                file
            }
        };
        files.insert(key.clone(), file);
    }
    Ok(files)
}

pub(super) fn run_converter(
    converter: &Path,
    scratch: &Path,
    input: &Path,
    decoded: &Path,
) -> Result<(), XtaskError> {
    let program = converter.display().to_string();
    let unavailable = |source| ProgramError::ProgramUnavailable {
        program: program.clone(),
        source,
    };
    let executable = if converter.file_name() == Some(converter.as_os_str()) {
        converter.to_path_buf()
    } else {
        std::path::absolute(converter).map_err(unavailable)?
    };
    let output = Command::new(executable)
        .current_dir(scratch)
        .arg("--input")
        .arg(input)
        .arg("--output")
        .arg(decoded)
        .args(["--recursive", "--decompile", "--quiet"])
        .output()
        .map_err(unavailable)?;
    if !output.status.success() {
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(invalid(
            converter,
            format!(
                "conversion failed ({})\n{}\n{}",
                output.status,
                stdout.trim(),
                stderr.trim()
            )
            .trim_end(),
        ));
    }
    Ok(())
}
