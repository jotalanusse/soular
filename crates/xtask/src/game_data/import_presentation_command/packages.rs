use std::collections::BTreeMap;
use std::fs::File;
use std::path::Path;

use soular_game_data::{PackageDirectory, PackageMember};
use soular_game_data::{
    PresentationKind, PresentationMember, PresentationPackage, payload_directory, payload_path,
};
use soular_ids::Sha256;

use crate::error::XtaskError;
use crate::game_data::fetch_assets_command::invalid;

use super::source::{BuildSources, SourceFile, locale_for_index, shard_path};
use super::write_object;

#[derive(Default)]
pub(super) struct PackageCache {
    members: BTreeMap<MemberExtent, Sha256>,
    packages: BTreeMap<(String, Sha256, Vec<Sha256>), Sha256>,
}

impl PackageCache {
    pub(super) fn extract(
        &mut self,
        root: &Path,
        build: &BuildSources,
        index_name: &str,
    ) -> Result<Sha256, XtaskError> {
        let index = &build.files[index_name];
        let index_hash = index.source.sha256;
        let tree = PackageDirectory::read_index(index.open()?)
            .map_err(|problem| invalid(&index.path, problem.to_string()))?;
        let directory = PackageDirectory::read_tree(&tree, index.source.size_bytes)
            .map_err(|problem| invalid(&index.path, problem.to_string()))?;
        let mut archives = BTreeMap::new();
        for (path, member) in directory.members() {
            if let Some(number) = member.archive_index
                && presentation_kind(path).is_some()
                && !archives.contains_key(&number)
            {
                let shard = shard_path(index_name, number);
                let source = build.files.get(&shard).ok_or_else(|| {
                    invalid(
                        &index.path,
                        format!("{path} requires missing shard {shard}"),
                    )
                })?;
                archives.insert(number, source);
            }
        }
        let key = (
            index_name.to_owned(),
            index_hash,
            archives.values().map(|file| file.source.sha256).collect(),
        );
        if let Some(&hash) = self.packages.get(&key) {
            return Ok(hash);
        }

        let mut files = BTreeMap::new();
        for (&number, source) in &archives {
            files.insert(number, source.open()?);
        }
        let mut inline = index.open()?;
        let mut members = BTreeMap::new();
        for (path, member) in directory.members() {
            let Some(kind) = presentation_kind(path) else {
                continue;
            };
            let (source, file) = if let Some(number) = member.archive_index {
                (
                    &archives[&number].source,
                    files.get_mut(&number).ok_or_else(|| {
                        invalid(&index.path, format!("{path}: missing archive {number}"))
                    })?,
                )
            } else {
                (&index.source, &mut inline)
            };
            let extent = MemberExtent {
                path: path.to_owned(),
                source: source.sha256,
                offset_bytes: member.offset_bytes,
                size_bytes: member.size_bytes,
                crc32: member.crc32,
                preload: member.preload.to_vec(),
            };
            let payload_sha256 = match self.members.entry(extent) {
                std::collections::btree_map::Entry::Occupied(entry) => *entry.get(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    *entry.insert(store_member(root, index, path, member, file)?)
                }
            };
            members.insert(
                path.to_owned(),
                PresentationMember {
                    path: path.to_owned(),
                    kind,
                    payload_sha256,
                    archive_sha256: source.sha256,
                    archive_index: member.archive_index,
                    offset_bytes: member.offset_bytes,
                    archive_size_bytes: member.size_bytes,
                    preload_size_bytes: member
                        .preload
                        .len()
                        .try_into()
                        .map_err(|_| invalid(&index.path, "VPK member preload exceeds u16"))?,
                    crc32: member.crc32,
                },
            );
        }
        let hash = write_object(
            &PresentationPackage {
                index_sha256: index_hash,
                locale: locale_for_index(index_name).map(str::to_owned),
                members,
            },
            |hash| super::package_path(root, index_name, hash),
        )?;
        self.packages.insert(key, hash);
        Ok(hash)
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct MemberExtent {
    path: String,
    source: Sha256,
    offset_bytes: u64,
    size_bytes: u32,
    crc32: u32,
    preload: Vec<u8>,
}

pub(super) fn presentation_kind(path: &str) -> Option<PresentationKind> {
    let (stem, extension) = path.rsplit_once('.')?;
    if path.starts_with("panorama/images/") || path.starts_with("materials/minimap/") {
        match extension {
            "vtex_c" => return Some(PresentationKind::Texture),
            "vsvg_c" => return Some(PresentationKind::Vector),
            "png" | "jpg" | "jpeg" | "webp" | "svg" | "gif" | "tga" | "dds" => {
                return Some(PresentationKind::Image);
            }
            "vmat_c" => return Some(PresentationKind::Material),
            _ => {}
        }
    }
    if path.starts_with("panorama/") {
        match extension {
            "vxml_c" => return Some(PresentationKind::Layout),
            "vcss_c" => return Some(PresentationKind::Style),
            "vjs_c" => return Some(PresentationKind::Script),
            "vpdi_c" => return Some(PresentationKind::DynamicImages),
            _ => {}
        }
    }
    if path.starts_with("maps/") {
        match extension {
            "vmap_c" => return Some(PresentationKind::Map),
            "vents_c" => return Some(PresentationKind::MapEntities),
            _ => {}
        }
    }
    (extension == "vdata_c"
        && matches!(
            stem,
            "scripts/heroes" | "scripts/abilities" | "scripts/misc" | "scripts/npc_units"
        ))
    .then_some(PresentationKind::Definition)
}

fn store_member(
    root: &Path,
    index: &SourceFile,
    path: &str,
    member: &PackageMember<'_>,
    file: &mut File,
) -> Result<Sha256, XtaskError> {
    let mut partial = soular_store::PartialFile::create(&payload_directory(root, path)?)?;
    let hash = member
        .copy_verified(file, &mut partial)
        .map_err(|problem| invalid(&index.path, format!("{path}: {problem}")))?;
    let target = payload_path(root, path, hash)?;
    if !partial.store(&target)? {
        soular_store::verify_file(
            &target,
            hash,
            Some(member.preload.len() as u64 + u64::from(member.size_bytes)),
        )?;
    }
    Ok(hash)
}
