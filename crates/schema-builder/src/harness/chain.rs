pub(super) mod oracle;

use std::ffi::{CStr, c_char};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use soular_definitions::{ClassTypes, QuantizedFloatAlias};
use soular_definitions::{CoordinateSettings, DeclaredTypes};

use super::host;
use super::loader::{LoadedLibrary, check_steam_libraries, set_library_directory};
use super::valve::{
    LiveMemory, SerializerEntry, alias_at, alias_count, build_entity_networking, connect,
    connect_with_host_factory, coordinate_encoding, create_entity_system, create_interface, init,
    install_schema_bindings, run_alias_registration, write_send_tables,
};
use crate::address::Address;
use crate::anchors::{NetworkSystemAnchors, ServerAnchors, VtableSlot};
use crate::codegen_reader::{CodegenLayouts, find_codegen_layout};
use crate::declared_types::{ScannedLibrary, declared_types};
use crate::entity_classes::{BuiltClass, EntityClasses};
use crate::error::{SchemaBuilderError, SchemaBuilderLimitKind, ValveCall, ValveData};
use crate::image::LibraryImage;
use crate::library::{GameLibrary, STEAM_LIBRARY_NAMES};
use crate::messages::{class_info, send_tables};
use crate::native_layout::{EntityClassLink, NetworkFieldNames, SchemaClassSource};
use crate::valve_names::{
    ALIAS_COUNT_EXPORT, ALIAS_EXPORT, CREATE_INTERFACE_EXPORT, CVAR_INTERFACE, DECLARED_CLASS_TYPE,
    ENTITY_SYSTEM_NAME, FLATTENED_SERIALIZERS_INTERFACE, INSTALL_SCHEMA_BINDINGS_EXPORT,
    NETWORK_MESSAGES_INTERFACE, NETWORK_SYSTEM_INTERFACES, SCHEMA_SYSTEM_INTERFACE,
    SERVER_CONFIG_INTERFACE, SERVER_INTERFACE,
};

pub use oracle::run_native_oracle;

const INIT_OK: i32 = 1;
const MAX_ALIASES: usize = 256;
const COORDINATE_INTEGER_BITS_INDEX: usize = 0;
const COORDINATE_FRACTIONAL_BITS_INDEX: usize = 1;
const MULTIPLAYER_INTEGER_BITS_INDEX: usize = 4;
const MULTIPLAYER_FRACTIONAL_BITS_INDEX: usize = 5;
const NORMAL_FRACTIONAL_BITS_INDEX: usize = 8;
const ANGLE_BITS_INDEX: usize = 11;
const USABLE_COORDINATE_BITS: std::ops::RangeInclusive<i32> = 1..=32;

#[derive(Debug, Clone)]
pub struct BuildOutputs {
    pub send_tables: Vec<u8>,
    pub class_info: Vec<u8>,
    pub aliases: Vec<QuantizedFloatAlias>,
    pub field_types: Vec<ClassTypes>,
    pub types: DeclaredTypes,
}

struct Images {
    tier0: LibraryImage,
    schema_system: LibraryImage,
    animation_system: LibraryImage,
    network_system: LibraryImage,
    server: LibraryImage,
}

impl Images {
    fn open(game_root: &Path) -> Result<Self, SchemaBuilderError> {
        let open =
            |library: GameLibrary| LibraryImage::open(&game_root.join(library.relative_path()));
        Ok(Self {
            tier0: open(GameLibrary::Tier0)?,
            schema_system: open(GameLibrary::SchemaSystem)?,
            animation_system: open(GameLibrary::AnimationSystem)?,
            network_system: open(GameLibrary::NetworkSystem)?,
            server: open(GameLibrary::Server)?,
        })
    }

    fn get(&self, library: GameLibrary) -> Result<&LibraryImage, SchemaBuilderError> {
        Ok(match library {
            GameLibrary::Tier0 => &self.tier0,
            GameLibrary::SchemaSystem => &self.schema_system,
            GameLibrary::AnimationSystem => &self.animation_system,
            GameLibrary::NetworkSystem => &self.network_system,
            GameLibrary::Server => &self.server,
            GameLibrary::Engine => return Err(SchemaBuilderError::LibraryNotLoaded { library }),
        })
    }
}

struct Libraries {
    tier0: LoadedLibrary,
    schema_system: LoadedLibrary,
    animation_system: LoadedLibrary,
    network_system: LoadedLibrary,
    server: LoadedLibrary,
}

impl Libraries {
    fn all(&self) -> [(GameLibrary, &LoadedLibrary); 5] {
        [
            (GameLibrary::Tier0, &self.tier0),
            (GameLibrary::SchemaSystem, &self.schema_system),
            (GameLibrary::AnimationSystem, &self.animation_system),
            (GameLibrary::NetworkSystem, &self.network_system),
            (GameLibrary::Server, &self.server),
        ]
    }
}

struct Interfaces {
    network_messages: usize,
    flattened_serializers: usize,
}

struct Log<'log>(&'log mut dyn std::io::Write);

impl Log<'_> {
    fn line(&mut self, text: std::fmt::Arguments<'_>) {
        let _ = writeln!(self.0, "{text}");
    }
}

pub fn build(
    game_root: &Path,
    stub_directory: &Path,
    log: &mut dyn std::io::Write,
) -> Result<BuildOutputs, SchemaBuilderError> {
    let mut log = Log(log);
    let images = Images::open(game_root)?;
    let server_anchors = ServerAnchors::find(&images.server)?;
    let network_system_anchors = NetworkSystemAnchors::find(&images.network_system)?;
    log.line(format_args!(
        "anchors found: {server_anchors:x?} {network_system_anchors:x?}"
    ));
    let libraries = load_libraries(game_root, stub_directory, &mut log)?;
    host::prepare_inert_objects()?;
    let interfaces = connect_systems(&libraries, &mut log)?;
    let coordinate_settings =
        read_coordinate_settings(&network_system_anchors, &interfaces, &mut log)?;
    let class_link = EntityClassLink::find(&images.server, server_anchors.entity_class_list)?;
    let field_names = NetworkFieldNames::find(&images.network_system)?;
    log.line(format_args!(
        "native layout roles: {class_link:x?} {field_names:x?}"
    ));
    let classes = EntityClasses::find(
        &LiveMemory,
        Address(libraries.server.base.get()),
        &server_anchors,
        class_link.next_offset_bytes,
    )?;
    log_classes(&classes, &mut log);
    let codegen_layout =
        find_codegen_layout(&LiveMemory, &classes.named_networked(), &field_names)?;
    let built = build_serializers(&classes, &libraries, &server_anchors, &mut log)?;
    let message = write_message(&built, &libraries, &interfaces, &network_system_anchors)?;
    log.line(format_args!("send tables message: {} bytes", message.len()));
    let aliases = register_aliases(&libraries, &server_anchors)?;
    log.line(format_args!("quantized-float aliases: {}", aliases.len()));
    let field_types = read_field_types(&codegen_layout, &built, &mut log)?;
    let types = schema_types(&images, &libraries, &mut log)?;
    check_steam_libraries(stub_directory)?;
    Ok(BuildOutputs {
        send_tables: send_tables(message, coordinate_settings),
        class_info: class_info(built.iter().map(|class| class.class.class_name.as_str())),
        aliases,
        field_types,
        types,
    })
}

fn read_coordinate_settings(
    anchors: &NetworkSystemAnchors,
    interfaces: &Interfaces,
    log: &mut Log<'_>,
) -> Result<Option<CoordinateSettings>, SchemaBuilderError> {
    let settings = anchors
        .coordinate_encoding
        .map(|getter| coordinate_settings(interfaces.network_messages, getter))
        .transpose()?;
    log.line(format_args!("coordinate parameters: {settings:?}"));
    Ok(settings)
}

fn log_classes(classes: &EntityClasses, log: &mut Log<'_>) {
    log.line(format_args!(
        "entity classes: {} ({:x?}), network registrations: {} ({:x?}), networked: {}",
        classes.all.len(),
        classes.layout,
        classes.registration_count,
        classes.names,
        classes.networked.len()
    ));
}

fn build_serializers<'classes>(
    classes: &'classes EntityClasses,
    libraries: &Libraries,
    anchors: &ServerAnchors,
    log: &mut Log<'_>,
) -> Result<Vec<BuiltClass<'classes>>, SchemaBuilderError> {
    let server = &libraries.server;
    create_entity_system(server.at(anchors.create_entity_system), ENTITY_SYSTEM_NAME);
    let before = classes.snapshot(&LiveMemory)?;
    let networked: Vec<usize> = classes
        .networked
        .iter()
        .map(|class| class.node.address.0)
        .collect();
    build_entity_networking(server.at(anchors.build_entity_networking), &networked)?;
    let after = classes.snapshot(&LiveMemory)?;
    let (serializer_offset_bytes, built) = classes.built(&LiveMemory, &before, &after)?;
    log.line(format_args!(
        "classes built: {} (flattened serializer at {serializer_offset_bytes:#x})",
        built.len()
    ));
    Ok(built)
}

fn write_message(
    built: &[BuiltClass<'_>],
    libraries: &Libraries,
    interfaces: &Interfaces,
    anchors: &NetworkSystemAnchors,
) -> Result<Vec<u8>, SchemaBuilderError> {
    let entries: Vec<SerializerEntry> = built
        .iter()
        .map(|class| SerializerEntry {
            name: class.class.name_pointer.0 as *const c_char,
            symbol: class.symbol,
            handle: class.handle,
        })
        .collect();
    write_send_tables(
        interfaces.flattened_serializers,
        anchors.write_serializer_infos,
        libraries
            .network_system
            .at(anchors.flattened_serializer_vtable)
            .get(),
        &entries,
    )
}

fn register_aliases(
    libraries: &Libraries,
    anchors: &ServerAnchors,
) -> Result<Vec<QuantizedFloatAlias>, SchemaBuilderError> {
    for registration in &anchors.alias_registrations {
        run_alias_registration(libraries.server.at(*registration));
    }
    if anchors.alias_registrations.is_empty() {
        Ok(Vec::new())
    } else {
        aliases(&libraries.tier0)
    }
}

fn read_field_types(
    codegen_layout: &CodegenLayouts,
    built: &[BuiltClass<'_>],
    log: &mut Log<'_>,
) -> Result<Vec<ClassTypes>, SchemaBuilderError> {
    let nodes = built
        .iter()
        .map(|class| class.class.node)
        .collect::<Vec<_>>();
    let field_types = codegen_layout.field_types(&LiveMemory, &nodes)?;
    log.line(format_args!(
        "classes with field types: {} ({:x?})",
        field_types.len(),
        codegen_layout.selected
    ));
    Ok(field_types)
}

fn schema_types(
    images: &Images,
    libraries: &Libraries,
    log: &mut Log<'_>,
) -> Result<DeclaredTypes, SchemaBuilderError> {
    let mut scanned = Vec::new();
    for (library, loaded) in libraries.all() {
        if let Some(data_section) = images.get(library)?.data_section() {
            scanned.push(ScannedLibrary {
                library,
                data_start: Address(loaded.at(data_section.start).get()),
                data_size_bytes: data_section.size_bytes,
            });
        }
    }
    let declared_class_vtables: Vec<Address> = images
        .schema_system
        .rtti_vtables(DECLARED_CLASS_TYPE)
        .into_iter()
        .map(|vtable| Address(libraries.schema_system.at(vtable).get()))
        .collect();
    let source = SchemaClassSource::find(&images.schema_system)?;
    log.line(format_args!("native schema class role: {source:x?}"));
    let (layout, types) = declared_types(
        &LiveMemory,
        &scanned,
        &declared_class_vtables,
        (
            source.declared_type_offset_bytes,
            source.declared_type_back_offset_bytes,
        ),
    )?;
    log.line(format_args!(
        "schema types: {} enums, {} wrapper types ({layout:x?})",
        types.enums.len(),
        types.wrappers.len()
    ));
    Ok(types)
}

fn load_libraries(
    game_root: &Path,
    stub_directory: &Path,
    log: &mut Log<'_>,
) -> Result<Libraries, SchemaBuilderError> {
    for stub_name in STEAM_LIBRARY_NAMES {
        LoadedLibrary::load(&stub_directory.join(stub_name))?;
    }
    check_steam_libraries(stub_directory)?;
    let library_directory: PathBuf = GameLibrary::Tier0.directories().iter().collect();
    let library_directory = game_root.join(library_directory);
    set_library_directory(&library_directory)?;
    std::env::set_current_dir(&library_directory).map_err(|source| {
        SchemaBuilderError::FileUnreadable {
            path: library_directory.clone(),
            source,
        }
    })?;
    let mut load = |library: GameLibrary| -> Result<LoadedLibrary, SchemaBuilderError> {
        let loaded = LoadedLibrary::load(&game_root.join(library.relative_path()))?;
        check_steam_libraries(stub_directory)?;
        log.line(format_args!(
            "loaded {} at {:#x}",
            loaded.path.display(),
            loaded.base
        ));
        Ok(loaded)
    };
    Ok(Libraries {
        tier0: load(GameLibrary::Tier0)?,
        schema_system: load(GameLibrary::SchemaSystem)?,
        animation_system: load(GameLibrary::AnimationSystem)?,
        network_system: load(GameLibrary::NetworkSystem)?,
        server: load(GameLibrary::Server)?,
    })
}

fn connect_systems(
    libraries: &Libraries,
    log: &mut Log<'_>,
) -> Result<Interfaces, SchemaBuilderError> {
    let cvar_connected = connect_schema_system(libraries)?;
    connect_server(libraries)?;
    log.line(format_args!(
        "connected: cvar {cvar_connected}, server with {} inert interfaces",
        host::inert_interface_names().len()
    ));
    Ok(Interfaces {
        network_messages: host::interface(NETWORK_MESSAGES_INTERFACE),
        flattened_serializers: host::interface(FLATTENED_SERIALIZERS_INTERFACE),
    })
}

fn connect_schema_system(libraries: &Libraries) -> Result<bool, SchemaBuilderError> {
    let tier0_factory = factory(&libraries.tier0, GameLibrary::Tier0)?;
    let schema_system_factory = factory(&libraries.schema_system, GameLibrary::SchemaSystem)?;

    let cvar = required(GameLibrary::Tier0, tier0_factory, CVAR_INTERFACE)?;
    let cvar_connected = connect(cvar, tier0_factory)?;
    host::offer(CVAR_INTERFACE, cvar);
    let schema_system = required(
        GameLibrary::SchemaSystem,
        schema_system_factory,
        SCHEMA_SYSTEM_INTERFACE,
    )?;
    host::offer(SCHEMA_SYSTEM_INTERFACE, schema_system);
    if !connect_with_host_factory(schema_system)? {
        return Err(SchemaBuilderError::CallFailed {
            call: ValveCall::SchemaSystemConnect,
        });
    }
    if init(schema_system)? != INIT_OK {
        return Err(SchemaBuilderError::CallFailed {
            call: ValveCall::SchemaSystemInit,
        });
    }
    for (_, library) in libraries.all() {
        if let Some(install) = library.export(INSTALL_SCHEMA_BINDINGS_EXPORT) {
            install_schema_bindings(install, SCHEMA_SYSTEM_INTERFACE, schema_system);
        }
    }
    Ok(cvar_connected)
}

fn connect_server(libraries: &Libraries) -> Result<(), SchemaBuilderError> {
    let network_system_factory = factory(&libraries.network_system, GameLibrary::NetworkSystem)?;
    let server_factory = factory(&libraries.server, GameLibrary::Server)?;
    for name in NETWORK_SYSTEM_INTERFACES {
        host::offer(
            name,
            required(GameLibrary::NetworkSystem, network_system_factory, name)?,
        );
    }
    let server = required(GameLibrary::Server, server_factory, SERVER_INTERFACE)?;
    host::offer(SERVER_INTERFACE, server);
    host::offer(
        SERVER_CONFIG_INTERFACE,
        required(GameLibrary::Server, server_factory, SERVER_CONFIG_INTERFACE)?,
    );
    host::answer_unknown_with_inert_objects();
    if !connect_with_host_factory(server)? {
        return Err(SchemaBuilderError::CallFailed {
            call: ValveCall::ServerConnect,
        });
    }
    Ok(())
}

fn coordinate_settings(
    network_messages: usize,
    getter: VtableSlot,
) -> Result<CoordinateSettings, SchemaBuilderError> {
    let state = coordinate_encoding(network_messages, getter)?;
    let bits = |index: usize| {
        let value = state[index];
        if USABLE_COORDINATE_BITS.contains(&value) {
            Ok(value)
        } else {
            Err(SchemaBuilderError::UnexpectedData {
                data: ValveData::CoordinateEncoding,
                address: Address(network_messages),
            })
        }
    };
    Ok(CoordinateSettings {
        coordinate_integer_bits: bits(COORDINATE_INTEGER_BITS_INDEX)?,
        coordinate_fractional_bits: bits(COORDINATE_FRACTIONAL_BITS_INDEX)?,
        multiplayer_integer_bits: bits(MULTIPLAYER_INTEGER_BITS_INDEX)?,
        multiplayer_fractional_bits: bits(MULTIPLAYER_FRACTIONAL_BITS_INDEX)?,
        normal_fractional_bits: bits(NORMAL_FRACTIONAL_BITS_INDEX)?,
        angle_bits: bits(ANGLE_BITS_INDEX)?,
    })
}

fn aliases(tier0: &LoadedLibrary) -> Result<Vec<QuantizedFloatAlias>, SchemaBuilderError> {
    let raw_alias_count =
        alias_count(tier0.required_export(GameLibrary::Tier0, ALIAS_COUNT_EXPORT)?);
    let alias_count =
        usize::try_from(raw_alias_count).map_err(|_| SchemaBuilderError::UnexpectedData {
            data: ValveData::QuantizedFloatAlias,
            address: Address(tier0.base.get()),
        })?;
    if alias_count > MAX_ALIASES {
        return Err(SchemaBuilderError::LimitExceeded {
            kind: SchemaBuilderLimitKind::Aliases,
            value: alias_count,
            limit: MAX_ALIASES,
        });
    }
    let getter = tier0.required_export(GameLibrary::Tier0, ALIAS_EXPORT)?;
    let mut aliases = Vec::with_capacity(alias_count);
    for index in (0_i32..).take(alias_count) {
        let (name, parameters) = alias_at(getter, index)?;
        aliases.push(QuantizedFloatAlias {
            name,
            width_bits: parameters.width_bits,
            encode_flags: parameters.encode_flags,
            low: parameters.low,
            high: parameters.high,
            is_range_checked: parameters.validate != 0,
        });
    }
    aliases.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(aliases)
}

fn factory(library: &LoadedLibrary, name: GameLibrary) -> Result<NonZeroUsize, SchemaBuilderError> {
    library.required_export(name, CREATE_INTERFACE_EXPORT)
}

fn required(
    library: GameLibrary,
    factory: NonZeroUsize,
    name: &'static CStr,
) -> Result<usize, SchemaBuilderError> {
    create_interface(factory, name).ok_or_else(|| SchemaBuilderError::MissingInterface {
        library,
        name: name.to_str().unwrap_or_default(),
    })
}
