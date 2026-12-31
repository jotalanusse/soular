use soular_schema_builder::{GameLibrary, NetworkSystemAnchors, Rva, ServerAnchors, VtableSlot};
use soular_test_support::TestResult;

use crate::support::InstalledGame;

const KNOWN_GAME_VERSION: u32 = 6860;

#[test]
fn every_anchor_is_found_once_in_the_installed_libraries() -> TestResult {
    let Some(game) = InstalledGame::find()? else {
        return Ok(());
    };
    let server = ServerAnchors::find(&game.image(GameLibrary::Server)?)?;
    let network_system = NetworkSystemAnchors::find(&game.image(GameLibrary::NetworkSystem)?)?;
    if game.game_version == Some(KNOWN_GAME_VERSION) {
        assert_eq!(
            server,
            ServerAnchors {
                entity_class_list: Rva(0x44c_1428),
                network_class_list: Rva(0x39d_41a0),
                create_entity_system: Rva(0x24c_45f0),
                build_entity_networking: Rva(0x24b_b7f0),
                alias_registrations: vec![
                    Rva(0x024_eb30),
                    Rva(0x10e_f830),
                    Rva(0x1c3_7bf0),
                    Rva(0x1c3_7e30),
                ],
            }
        );
        assert_eq!(
            network_system,
            NetworkSystemAnchors {
                flattened_serializer_vtable: Rva(0x022_63f8),
                write_serializer_infos: VtableSlot(31),
                coordinate_encoding: Some(VtableSlot(34)),
            }
        );
    }
    Ok(())
}
