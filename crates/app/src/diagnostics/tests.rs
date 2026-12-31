use super::memory::{self, MemoryModule};
use super::{GIBIBYTE, field, with_vendor};

#[test]
fn matching_dimms_keep_their_quantity_and_missing_models_keep_their_size() {
    let dimm = || MemoryModule {
        bytes: Some(16 * GIBIBYTE),
        model: Some("Vendor DDR5-6000".into()),
    };
    let modules = [
        dimm(),
        dimm(),
        MemoryModule {
            bytes: Some(8 * GIBIBYTE),
            model: None,
        },
    ];
    assert_eq!(
        memory::groups(&modules).into_iter().collect::<Vec<_>>(),
        [(&modules[2], 1), (&modules[0], 2)]
    );
}

#[cfg(target_os = "linux")]
#[test]
fn linux_memory_inventory_ignores_empty_slots_and_private_firmware_fields() {
    let lines = "MEMORY_DEVICE_0_PRESENT=0\nMEMORY_DEVICE_0_PART_NUMBER=Empty slot\nMEMORY_DEVICE_2_PART_NUMBER=  DIMM-42  \nMEMORY_DEVICE_2_MANUFACTURER=Acme\nMEMORY_DEVICE_2_SIZE=17179869184\nMEMORY_DEVICE_2_SERIAL_NUMBER=private\nMEMORY_DEVICE_1_SIZE=8589934592\nMEMORY_DEVICE_1_PART_NUMBER=Unknown";
    assert_eq!(
        memory::udev_modules(lines),
        [
            MemoryModule {
                model: None,
                bytes: Some(8 * GIBIBYTE),
            },
            MemoryModule {
                model: Some("Acme DIMM-42".into()),
                bytes: Some(16 * GIBIBYTE),
            },
        ]
    );
}

#[test]
fn firmware_fields_drop_placeholders_and_join_whitespace() {
    assert_eq!(
        field("  Acme   Board\n X1 ").as_deref(),
        Some("Acme Board X1")
    );
    for placeholder in [
        "",
        "  ",
        "Unknown",
        "N/A",
        "To Be Filled By O.E.M.",
        "Default string",
    ] {
        assert_eq!(field(placeholder), None, "{placeholder:?}");
    }
}

#[test]
fn a_vendor_prefixes_a_model_that_does_not_already_name_it() {
    assert_eq!(with_vendor("X1", Some("Acme")), "Acme X1");
    assert_eq!(with_vendor("ACME X1", Some("Acme")), "ACME X1");
    assert_eq!(with_vendor("X1", Some("Unknown")), "X1");
    assert_eq!(with_vendor("X1", None), "X1");
}

#[test]
fn firmware_inventory_decodes_extended_dimm_capacity_and_excludes_serial_numbers() {
    let mut dimm = vec![0_u8; 32];
    dimm[..4].copy_from_slice(&[17, 32, 1, 0]);
    dimm[12..14].copy_from_slice(&0x7fff_u16.to_le_bytes());
    dimm[23..27].copy_from_slice(&[1, 2, 0, 3]);
    dimm[28..32].copy_from_slice(&65536_u32.to_le_bytes());
    dimm.extend_from_slice(b"Acme\0fake-private-serial\0Part-42\0\0");
    let table = smbioslib::SMBiosData::from_vec_and_version(dimm, None);
    assert_eq!(
        memory::firmware_modules(&table),
        [MemoryModule {
            model: Some("Acme Part-42".into()),
            bytes: Some(64 * GIBIBYTE),
        }]
    );
}
