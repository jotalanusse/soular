use std::io::Write as _;

#[cfg(windows)]
use std::io::Read as _;
#[cfg(windows)]
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[cfg(windows)]
use clap::Parser;

use soular_definitions::ErrorChain;
#[cfg(windows)]
use soular_definitions::{
    ALIASES_FILE_NAME, CLASS_INFO_FILE_NAME, FIELD_TYPES_FILE_NAME,
    MAX_NATIVE_ORACLE_REQUEST_SIZE_BYTES, NATIVE_ORACLE_FILE_NAME, SEND_TABLES_FILE_NAME,
    TYPES_FILE_NAME,
};
use soular_schema_builder::SchemaBuilderError;

#[cfg(windows)]
#[derive(Debug, Parser)]
#[command(
    name = "soular-schema-builder",
    about = "Build a game version's entity schema from its libraries with Valve's builder"
)]
struct Arguments {
    #[arg(
        long,
        help = "Game root directory, holding game/bin/win64 and game/citadel"
    )]
    game_root: PathBuf,
    #[arg(long, help = "Directory holding soular's two Steam stubs")]
    stubs: PathBuf,
    #[arg(long, help = "Directory the outputs are written to")]
    output: PathBuf,
    #[arg(
        long,
        help = "Bounded synthetic fixture request for the native protobuf oracle"
    )]
    oracle_request: Option<PathBuf>,
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            report_error(&error);
            ExitCode::FAILURE
        }
    }
}

#[cfg(windows)]
fn run() -> Result<(), SchemaBuilderError> {
    let arguments = Arguments::parse();
    let mut log = std::io::stderr().lock();
    std::fs::create_dir_all(&arguments.output).map_err(|source| {
        SchemaBuilderError::FileUnwritable {
            path: arguments.output.clone(),
            source,
        }
    })?;
    if let Some(path) = &arguments.oracle_request {
        let request = read_oracle_request(path)?;
        let output = soular_schema_builder::run_native_oracle(
            &arguments.game_root,
            &arguments.stubs,
            &request,
            &mut log,
        )?;
        return write_json(&arguments.output.join(NATIVE_ORACLE_FILE_NAME), &output);
    }
    let outputs = soular_schema_builder::build(&arguments.game_root, &arguments.stubs, &mut log)?;
    write_bytes(
        &arguments.output.join(SEND_TABLES_FILE_NAME),
        &outputs.send_tables,
    )?;
    write_bytes(
        &arguments.output.join(CLASS_INFO_FILE_NAME),
        &outputs.class_info,
    )?;
    write_json(&arguments.output.join(ALIASES_FILE_NAME), &outputs.aliases)?;
    write_json(
        &arguments.output.join(FIELD_TYPES_FILE_NAME),
        &outputs.field_types,
    )?;
    write_json(&arguments.output.join(TYPES_FILE_NAME), &outputs.types)?;
    Ok(())
}

#[cfg(windows)]
fn read_oracle_request(
    path: &Path,
) -> Result<soular_definitions::NativeOracleRequest, SchemaBuilderError> {
    let error = |source| SchemaBuilderError::FileUnreadable {
        path: path.to_path_buf(),
        source,
    };
    let file = std::fs::File::open(path).map_err(error)?;
    let mut bytes = Vec::new();
    file.take(MAX_NATIVE_ORACLE_REQUEST_SIZE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(error)?;
    if bytes.len() > MAX_NATIVE_ORACLE_REQUEST_SIZE_BYTES {
        return Err(SchemaBuilderError::LimitExceeded {
            kind: soular_schema_builder::SchemaBuilderLimitKind::OracleBytes,
            value: bytes.len(),
            limit: MAX_NATIVE_ORACLE_REQUEST_SIZE_BYTES,
        });
    }
    serde_json::from_slice(&bytes).map_err(|source| SchemaBuilderError::JsonUnreadable {
        path: path.to_path_buf(),
        source,
    })
}

#[cfg(windows)]
fn write_bytes(path: &Path, bytes: &[u8]) -> Result<(), SchemaBuilderError> {
    std::fs::write(path, bytes).map_err(|source| SchemaBuilderError::FileUnwritable {
        path: path.to_path_buf(),
        source,
    })
}

#[cfg(windows)]
fn write_json<Value: serde::Serialize>(
    path: &Path,
    value: &Value,
) -> Result<(), SchemaBuilderError> {
    let mut text = serde_json::to_string_pretty(value).map_err(|source| {
        SchemaBuilderError::JsonUnwritable {
            path: path.to_path_buf(),
            source,
        }
    })?;
    text.push('\n');
    write_bytes(path, text.as_bytes())
}

#[cfg(not(windows))]
fn run() -> Result<(), SchemaBuilderError> {
    Err(SchemaBuilderError::NotWindows)
}

fn report_error(error: &SchemaBuilderError) {
    let _ = writeln!(std::io::stderr().lock(), "error: {}", ErrorChain(error));
}
