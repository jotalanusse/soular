use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroUsize;
use std::path::Path;

use serde::Deserialize;
use soular_definitions::{
    NativeMessageCandidate, NativeMessagePayload, NativeMessageSource, NativeOracleCase,
    NativeOracleOutput, NativeOracleRequest, ProtoPayloadWitness,
};

use crate::error::{NativeOracleProblem, SchemaBuilderError};
use crate::library::GameLibrary;
use crate::native_oracle::{problem, request_problem, validate_request};
use crate::native_oracle_pilot::{PILOT, read_pilot};
use crate::{NativeOraclePilot, extract_native_messages, extract_proto_library};

use super::super::loader::check_steam_libraries;
use super::super::valve::oracle::{LeafCodecs, observe, observe_leaf_codecs};
use super::{Images, Libraries, Log, connect_systems, host, load_libraries};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::harness) struct Profile {
    #[serde(flatten)]
    pilot: NativeOraclePilot,
    factory_lifecycle_consumer_rva: u32,
    pub(in crate::harness) deleting_destructor_slot: usize,
    pub(in crate::harness) deleting_destructor_flags: u32,
    leaf_codecs: LeafCodecs,
}

pub(in crate::harness) struct BoundCase<'source> {
    pub(in crate::harness) case: &'source NativeOracleCase,
    pub(in crate::harness) candidate: &'source NativeMessageCandidate,
    pub(in crate::harness) payload: &'source ProtoPayloadWitness,
    pub(in crate::harness) factory_rva: u32,
    library: GameLibrary,
}

pub fn run_native_oracle(
    game_root: &Path,
    stubs: &Path,
    request: &NativeOracleRequest,
    log: &mut dyn std::io::Write,
) -> Result<NativeOracleOutput, SchemaBuilderError> {
    validate_request(request)?;
    let profile: Profile = read_pilot(PILOT)?;
    let images = Images::open(game_root)?;
    let actual = GameLibrary::SCHEMA
        .into_iter()
        .map(|library| {
            Ok((
                library.file_name().to_owned(),
                images.get(library)?.source_sha256(),
            ))
        })
        .collect::<Result<BTreeMap<_, _>, SchemaBuilderError>>()?;
    if actual != request.libraries {
        return Err(request_problem(NativeOracleProblem::SourceMismatch));
    }
    if actual != profile.pilot.libraries {
        return Err(request_problem(NativeOracleProblem::MissingOracleProfile));
    }
    profile.leaf_codecs.validate(&images.network_system)?;
    let network = extract(&images, GameLibrary::NetworkSystem)?;
    let server = extract(&images, GameLibrary::Server)?;
    let transport = network
        .transport
        .as_ref()
        .ok_or_else(|| request_problem(NativeOracleProblem::MissingTransport))?;
    let bound = request
        .cases
        .iter()
        .map(|case| bind(case, &server, &network))
        .collect::<Result<Vec<_>, _>>()?;
    let mut log = Log(log);
    log.line(format_args!(
        "oracle source {} depot {} lifecycle {:#x}",
        profile.pilot.qualification_game_version,
        profile.pilot.library_manifest_id,
        profile.factory_lifecycle_consumer_rva
    ));
    let libraries = load_libraries(game_root, stubs, &mut log)?;
    host::prepare_inert_objects()?;
    connect_systems(&libraries, &mut log)?;
    let mut cases = Vec::with_capacity(bound.len());
    for case in bound {
        let base = library_base(&libraries, case.library);
        cases.push(observe(
            &case,
            request.mode,
            transport,
            libraries.network_system.base,
            &profile,
            base,
        )?);
    }
    let leaf_codecs = if request.mode == soular_definitions::NativeOracleMode::CanonicalWire {
        observe_leaf_codecs(&profile.leaf_codecs, libraries.network_system.base)?
    } else {
        Vec::new()
    };
    check_steam_libraries(stubs)?;
    Ok(NativeOracleOutput {
        mode: request.mode,
        libraries: actual,
        source_family_sha256: network.family_source_sha256,
        cases,
        leaf_codecs,
    })
}

fn extract(
    images: &Images,
    library: GameLibrary,
) -> Result<NativeMessageSource, SchemaBuilderError> {
    let image = images.get(library)?;
    let library_name = library.file_name();
    let descriptor = extract_proto_library(library_name, image).map_err(|source| {
        SchemaBuilderError::NativeOracleDescriptors {
            library_name: library_name.to_owned(),
            source: Box::new(source),
        }
    })?;
    extract_native_messages(library_name, image, &descriptor.source).map_err(|source| {
        SchemaBuilderError::NativeOracleMessages {
            library_name: library_name.to_owned(),
            source: Box::new(source),
        }
    })
}

fn bind<'source>(
    case: &'source NativeOracleCase,
    server: &'source NativeMessageSource,
    network: &'source NativeMessageSource,
) -> Result<BoundCase<'source>, SchemaBuilderError> {
    let (source, library) = if case.library_name == server.library_name {
        (server, GameLibrary::Server)
    } else {
        (network, GameLibrary::NetworkSystem)
    };
    let candidates = source
        .candidates
        .iter()
        .filter_map(|candidate| {
            if candidate.message_id != case.message_id {
                return None;
            }
            let payload = match &candidate.payload {
                NativeMessagePayload::Protobuf(payload) => payload,
                NativeMessagePayload::Adapter { underlying, .. } => underlying,
                NativeMessagePayload::Unresolved { .. } => return None,
            };
            (payload.type_name == case.payload_type).then_some((candidate, payload))
        })
        .collect::<Vec<_>>();
    let [(candidate, payload)] = candidates.as_slice() else {
        return Err(problem(
            &case.name,
            NativeOracleProblem::Candidates {
                candidate_count: candidates.len(),
            },
        ));
    };
    let factories = payload
        .factory_rvas
        .iter()
        .copied()
        .collect::<BTreeSet<_>>();
    let factory_rva = factories
        .first()
        .copied()
        .filter(|_| factories.len() == 1)
        .ok_or_else(|| {
            problem(
                &case.name,
                NativeOracleProblem::Factories {
                    factory_count: factories.len(),
                },
            )
        })?;
    Ok(BoundCase {
        case,
        candidate,
        payload,
        factory_rva,
        library,
    })
}

fn library_base(libraries: &Libraries, library: GameLibrary) -> NonZeroUsize {
    if library == GameLibrary::Server {
        libraries.server.base
    } else {
        libraries.network_system.base
    }
}
