use std::io::Write;

use soular_game_data::PackageDirectory;

use super::fetch_assets_command::invalid;
use super::import_gameplay_command::{
    compare_reference, decode_member, oracle_values, volume_path,
};
use crate::cli::VerifyVdataArguments;
use crate::error::XtaskError;
use crate::files::{read_bytes, write_line};
use crate::schema_builder::refuse_if_steam_runs;

pub(crate) fn verify_vdata(
    arguments: &VerifyVdataArguments,
    output: &mut impl Write,
) -> Result<(), XtaskError> {
    refuse_if_steam_runs()?;
    let index_path = &arguments.index;
    let index = read_bytes(index_path)?;
    let package = PackageDirectory::read_extension(&index, "vdata_c")
        .map_err(|source| invalid(index_path, source.to_string()))?;
    if package.members().next().is_none() {
        return Err(invalid(index_path, "package contains no VData files"));
    }
    let mut reference = oracle_values(
        &arguments.gameplay_oracle,
        index_path,
        package.members().map(|(path, _)| path),
    )?;
    let mut resource_count = 0;
    for (path, member) in package.members() {
        let source_path = member.archive_index.map_or_else(
            || Ok(index_path.clone()),
            |archive_index| volume_path(index_path, archive_index),
        )?;
        let resource = decode_member(&source_path, path, member)?;
        compare_reference(index_path, path, &resource, &mut reference)?;
        resource_count += 1;
    }
    if !reference.is_empty() {
        return Err(invalid(
            index_path,
            "oracle returned unexpected resource paths",
        ));
    }
    write_line(
        output,
        &format!(
            "verified {resource_count} VData files in {}",
            index_path.display()
        ),
    )
}
