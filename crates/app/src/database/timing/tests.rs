use diesel::connection::{DefaultLoadingMode, SimpleConnection as _};
use diesel::sql_types::{Integer, Text};
use diesel::{QueryableByName, RunQueryDsl as _, sql_query};
use serde_json::json;
use soular_test_support::{TemporaryDirectory, TestResult};

use super::*;
use crate::database::{Database, DatabaseError};
use crate::logging::capture::events;

#[derive(QueryableByName)]
struct Row {
    #[diesel(sql_type = Integer)]
    value: i32,
}

#[test]
fn statement_timings_follow_the_request_without_exposing_sql_or_values() -> TestResult {
    let mut connection = SqliteConnection::establish(":memory:")?;
    let logs = events(|| {
        install(&mut connection);
        let result = Request::new("write").run(|| {
            connection.immediate_transaction(|db| {
                db.batch_execute("CREATE TABLE private_table (secret TEXT); SELECT 1;")?;
                sql_query("INSERT INTO private_table VALUES (?)")
                    .bind::<Text, _>("private_value")
                    .execute(named(db, "insert"))?;
                sql_query("INSERT INTO missing_table VALUES ('private_literal')")
                    .execute(named(db, "missing"))?;
                Ok(())
            })
        });
        assert_eq!(result, Err(DatabaseError::Query));
        Request::new("read")
            .run(|| {
                let mut rows =
                    sql_query("SELECT 1 AS value UNION ALL SELECT 2")
                        .load_iter::<Row, DefaultLoadingMode>(named(&mut connection, "numbers"))?;
                assert_eq!(rows.next().unwrap()?.value, 1);
                Ok(())
            })
            .unwrap();
    });
    let [begin, batch, insert, failed, rollback, write, numbers, read] = logs.as_slice() else {
        panic!("unexpected database events: {logs:?}");
    };
    for (index, entry) in [begin, batch, insert, failed, rollback].iter().enumerate() {
        assert_eq!(entry["operation"], "write");
        assert_eq!(entry["request_id"], write["request_id"]);
        assert_eq!(entry["query_index"], index + 1);
        assert!(entry["elapsed_us"].is_u64());
        assert_eq!(entry["success"], index != 3);
    }
    assert_eq!(insert["query"], "insert");
    assert_eq!(failed["query"], "missing");
    assert!(rollback.get("query").is_none());
    assert_eq!(write["query_count"], 5);
    assert_eq!(write["success"], false);
    assert_ne!(write["request_id"], read["request_id"]);
    assert_eq!(numbers["query"], "numbers");
    assert_eq!(numbers["request_id"], read["request_id"]);
    assert_eq!(numbers["query_index"], 1);
    assert_eq!(read["query_count"], 1);
    assert_eq!(read["success"], true);
    let output = serde_json::to_string(&logs)?;
    for private in [
        "private_",
        "missing_table",
        "INSERT",
        "SELECT",
        "no such table",
    ] {
        assert!(!output.contains(private));
    }
    Ok(())
}

#[test]
fn setup_and_snapshot_connections_report_to_their_enclosing_request() -> TestResult {
    let directory = TemporaryDirectory::new("private_location")?;
    let path = directory.path().join("private_backup");
    let logs = events(|| {
        let mut db = Request::new("open")
            .run(|| Database::open(directory.path()))
            .unwrap();
        Request::new("backup").run(|| db.export(&path)).unwrap();
    });
    let backup = logs.last().unwrap();
    assert_eq!(backup["operation"], "backup");
    let statements = logs
        .iter()
        .filter(|log| log["operation"] == "backup" && log["query_index"].is_number())
        .collect::<Vec<_>>();
    assert_eq!(backup["query_count"], statements.len());
    assert!(
        statements
            .iter()
            .all(|log| log["request_id"] == backup["request_id"])
    );
    assert_eq!(
        statements
            .iter()
            .filter_map(|log| log["query"].as_str())
            .collect::<Vec<_>>(),
        [
            "snapshot",
            "connection_settings",
            "database_identity",
            "verify_database"
        ]
    );
    assert!(!serde_json::to_string(&logs)?.contains("private_"));
    Ok(())
}

#[test]
fn slow_thresholds_include_queue_delay_and_emit_one_event_at_the_boundary() {
    let below = Duration::from_micros(1);
    let logs = events(|| {
        finish_query(Some("first"), SLOW_QUERY.saturating_sub(below), None);
        finish_query(Some("second"), SLOW_QUERY, None);
        let operation = Operation::new("test", 1);
        operation.finish(Duration::ZERO, SLOW_REQUEST.saturating_sub(below), &Ok(()));
        operation.finish(SLOW_REQUEST.saturating_sub(below), below, &Ok(()));
    });
    let [fast, slow, completed, delayed] = logs.as_slice() else {
        panic!("unexpected timing events: {logs:?}");
    };
    assert_eq!(fast["level"], "TRACE");
    assert_eq!(fast["event"], "storage.query");
    assert_eq!(slow["level"], "WARN");
    assert_eq!(slow["event"], "storage.query_slow");
    assert_eq!(slow["elapsed_us"], json!(SLOW_QUERY.as_micros()));
    assert_eq!(completed["event"], "storage.completed");
    assert_eq!(completed["level"], "DEBUG");
    assert_eq!(delayed["event"], "storage.slow");
    assert_eq!(delayed["level"], "WARN");
    assert_eq!(delayed["total_us"], json!(SLOW_REQUEST.as_micros()));
    assert_eq!(
        delayed["queue_us"],
        json!((SLOW_REQUEST.saturating_sub(below)).as_micros())
    );
    assert_eq!(delayed["execution_us"], json!(below.as_micros()));
}

#[test]
fn disabled_logging_skips_timers_and_runs_the_requested_work() {
    tracing::subscriber::with_default(tracing::subscriber::NoSubscriber::default(), || {
        let mut connection = SqliteConnection::establish(":memory:").unwrap();
        install(&mut connection);
        assert!(!connection.instrumentation().as_any().is::<QueryTimer>());
        let request = Request::new("test");
        assert!(request.queued.is_none());
        let read = request.run(|| {
            Ok(sql_query("SELECT 1 AS value")
                .get_result::<Row>(named(&mut connection, "read"))?
                .value)
        });
        assert_eq!(read, Ok(1));
    });
}
