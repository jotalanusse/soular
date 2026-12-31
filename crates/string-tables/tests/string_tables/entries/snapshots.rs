use super::*;

#[test]
fn a_snapshot_replaces_the_rows_of_the_tables_it_names() -> TestResult {
    let mut tables = tables_with_names()?;
    let snapshot = StringTableSnapshot {
        tables: vec![SnapshotTable {
            name: "names".to_owned(),
            rows: vec![
                SnapshotRow {
                    key: Some("x".to_owned()),
                    value: Some(vec![1]),
                },
                SnapshotRow {
                    key: None,
                    value: None,
                },
            ],
        }],
    };
    tables.restore(&snapshot)?;
    assert_eq!(keys(&tables, "names"), [Some("x".to_owned()), None]);
    assert_eq!(values(&tables, "names"), [Some(vec![1]), None]);
    Ok(())
}

#[test]
fn a_snapshot_of_an_unknown_table_is_an_error_and_changes_nothing() -> TestResult {
    let mut tables = tables_with_names()?;
    let snapshot = StringTableSnapshot {
        tables: vec![
            SnapshotTable {
                name: "names".to_owned(),
                rows: Vec::new(),
            },
            SnapshotTable {
                name: "missing".to_owned(),
                rows: Vec::new(),
            },
        ],
    };
    assert!(matches!(
        tables.restore(&snapshot),
        Err(StringTableError::UnknownSnapshotTable { table_name }) if table_name == "missing"
    ));
    assert_eq!(keys(&tables, "names"), [Some("a".to_owned())]);
    Ok(())
}
