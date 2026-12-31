use super::*;

#[test]
fn layout_fingerprints_ignore_serializer_definition_order() -> TestResult {
    let mut send_tables = nested_send_tables();
    let original = send_tables.schema(&["CInner", NESTED_CLASS_NAME])?;
    send_tables.0.serializers.swap(0, 1);
    let reordered = send_tables.schema(&["CInner", NESTED_CLASS_NAME])?;
    assert_eq!(
        original.layout_fingerprint(),
        reordered.layout_fingerprint()
    );
    Ok(())
}

#[test]
fn layout_fingerprints_change_with_class_id_order() -> TestResult {
    let send_tables = nested_send_tables();
    let original = send_tables.schema(&["CInner", NESTED_CLASS_NAME])?;
    let reordered = send_tables.schema(&[NESTED_CLASS_NAME, "CInner"])?;
    assert_ne!(
        original.layout_fingerprint(),
        reordered.layout_fingerprint()
    );
    Ok(())
}

#[test]
fn layout_fingerprints_change_with_field_storage_types() -> TestResult {
    let mut send_tables = nested_send_tables();
    let original = send_tables.schema(&[NESTED_CLASS_NAME])?;
    send_tables.0.serializers[0].fields[0].field_type = "float32".to_owned();
    let changed = send_tables.schema(&[NESTED_CLASS_NAME])?;
    assert_ne!(original.layout_fingerprint(), changed.layout_fingerprint());
    Ok(())
}

#[test]
fn layout_fingerprints_change_with_field_names() -> TestResult {
    let mut send_tables = nested_send_tables();
    let original = send_tables.schema(&[NESTED_CLASS_NAME])?;
    send_tables.0.serializers[0].fields[0].name = "m_nRenamed".to_owned();
    let renamed = send_tables.schema(&[NESTED_CLASS_NAME])?;
    assert_ne!(original.layout_fingerprint(), renamed.layout_fingerprint());
    Ok(())
}
