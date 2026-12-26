//! Worker records and the messages sent to them, kept in the memory database.

use hamnava_agent::teamwork::WorkerReport;
use hamnava_agent::AgentError;
use rusqlite::{params, Connection};

use super::{WorkerRecord, WorkerStatus};

fn storage<E: std::fmt::Display>(e: E) -> AgentError {
    AgentError::Storage(e.to_string())
}

fn report_json(report: Option<&WorkerReport>) -> Result<Option<String>, AgentError> {
    report
        .map(serde_json::to_string)
        .transpose()
        .map_err(storage)
}

/// Records a newly spawned worker.
///
/// # Errors
/// [`AgentError::Storage`] when the database read or write fails.
pub fn insert_worker(conn: &Connection, record: &WorkerRecord) -> Result<(), AgentError> {
    conn.execute(
        "INSERT INTO agent_workers \
         (run_id, parent_run_id, name, brief, status, report_json, created_at, ended_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            record.run_id,
            record.parent_run_id,
            record.name,
            record.brief,
            record.status.as_str(),
            report_json(record.report.as_ref())?,
            record.created_at,
            record.ended_at,
        ],
    )
    .map_err(storage)?;
    Ok(())
}

/// Updates a worker's status, and its report and end time when given.
/// `None` leaves a stored report or end time as it was, except that a
/// worker set back to a live status loses its end time.
///
/// # Errors
/// [`AgentError::Storage`] when the database read or write fails.
pub fn set_status(
    conn: &Connection,
    run_id: &str,
    status: WorkerStatus,
    report: Option<&WorkerReport>,
    ended_at: Option<i64>,
) -> Result<(), AgentError> {
    let changed = conn
        .execute(
            "UPDATE agent_workers SET status = ?2, \
             report_json = COALESCE(?3, report_json), \
             ended_at = CASE WHEN ?5 THEN NULL ELSE COALESCE(?4, ended_at) END \
             WHERE run_id = ?1",
            params![
                run_id,
                status.as_str(),
                report_json(report)?,
                ended_at,
                status.is_live(),
            ],
        )
        .map_err(storage)?;
    if changed == 0 {
        return Err(AgentError::Storage(format!(
            "no worker with run id {run_id}"
        )));
    }
    Ok(())
}

/// Stores a message sent to a worker, numbered after the last one.
///
/// # Errors
/// [`AgentError::Storage`] when the database read or write fails.
pub fn append_message(
    conn: &Connection,
    run_id: &str,
    text: &str,
    at: i64,
) -> Result<(), AgentError> {
    conn.execute(
        "INSERT INTO agent_worker_messages (run_id, seq, text, at) \
         VALUES (?1, COALESCE((SELECT MAX(seq) FROM agent_worker_messages WHERE run_id = ?1), 0) + 1, ?2, ?3)",
        params![run_id, text, at],
    )
    .map_err(storage)?;
    Ok(())
}

/// The most recent workers, newest first.
///
/// # Errors
/// [`AgentError::Storage`] when the database read or write fails.
pub fn list_workers(conn: &Connection, limit: u32) -> Result<Vec<WorkerRecord>, AgentError> {
    let mut stmt = conn
        .prepare(
            "SELECT run_id, parent_run_id, name, brief, status, report_json, created_at, ended_at \
             FROM agent_workers ORDER BY created_at DESC, rowid DESC LIMIT ?1",
        )
        .map_err(storage)?;
    let rows = stmt
        .query_map([limit], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, Option<String>>(5)?,
                row.get::<_, i64>(6)?,
                row.get::<_, Option<i64>>(7)?,
            ))
        })
        .map_err(storage)?;
    rows.map(|row| {
        let (run_id, parent_run_id, name, brief, status, report, created_at, ended_at) =
            row.map_err(storage)?;
        Ok(WorkerRecord {
            run_id,
            parent_run_id,
            name,
            brief,
            status: status.parse().map_err(storage)?,
            report: report
                .map(|json| serde_json::from_str(&json))
                .transpose()
                .map_err(storage)?,
            created_at,
            ended_at,
        })
    })
    .collect()
}

/// The messages sent to a worker, oldest first.
///
/// # Errors
/// [`AgentError::Storage`] when the database read or write fails.
// Read by the worker history view (task 12); tests until then.
#[allow(dead_code)]
pub fn messages(conn: &Connection, run_id: &str) -> Result<Vec<String>, AgentError> {
    let mut stmt = conn
        .prepare("SELECT text FROM agent_worker_messages WHERE run_id = ?1 ORDER BY seq")
        .map_err(storage)?;
    let rows = stmt
        .query_map([run_id], |row| row.get(0))
        .map_err(storage)?;
    rows.collect::<Result<_, _>>().map_err(storage)
}

#[cfg(test)]
mod tests {
    use super::{append_message, insert_worker, list_workers, messages, set_status};
    use crate::agents::{WorkerRecord, WorkerStatus};
    use hamnava_agent::teamwork::{ReportStatus, WorkerReport};
    use hamnava_memory::SqliteSchemaMigrator;
    use rusqlite::Connection;

    fn migrated() -> Connection {
        let mut conn = Connection::open_in_memory().expect("in-memory db");
        SqliteSchemaMigrator
            .migrate_to_latest(&mut conn)
            .expect("migrate");
        conn
    }

    fn record(run_id: &str, created_at: i64) -> WorkerRecord {
        WorkerRecord {
            run_id: run_id.to_string(),
            parent_run_id: "parent".to_string(),
            name: format!("worker {run_id}"),
            brief: "tidy the notes".to_string(),
            status: WorkerStatus::Working,
            report: None,
            created_at,
            ended_at: None,
        }
    }

    fn report() -> WorkerReport {
        WorkerReport {
            status: ReportStatus::Done,
            summary: "all tidy".to_string(),
            artifacts: vec!["notes.md".to_string()],
            open_points: vec!["which folder?".to_string()],
        }
    }

    #[test]
    fn an_inserted_worker_is_listed_newest_first() {
        let conn = migrated();
        insert_worker(&conn, &record("old", 10)).expect("insert old");
        insert_worker(&conn, &record("new", 20)).expect("insert new");

        let all = list_workers(&conn, 10).expect("list");
        let ids: Vec<&str> = all.iter().map(|w| w.run_id.as_str()).collect();
        assert_eq!(ids, ["new", "old"]);
        assert_eq!(all[0].parent_run_id, "parent");
        assert_eq!(all[0].brief, "tidy the notes");
        assert_eq!(all[0].created_at, 20);

        let one = list_workers(&conn, 1).expect("list one");
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].run_id, "new");
    }

    #[test]
    fn set_status_round_trips_the_report_and_end_time() {
        let conn = migrated();
        insert_worker(&conn, &record("w1", 5)).expect("insert");

        let rep = report();
        set_status(&conn, "w1", WorkerStatus::Done, Some(&rep), Some(99)).expect("set status");

        let got = list_workers(&conn, 10).expect("list").remove(0);
        assert_eq!(got.status, WorkerStatus::Done);
        assert_eq!(got.ended_at, Some(99));
        let got_report = got.report.expect("report stored");
        assert_eq!(got_report.status, ReportStatus::Done);
        assert_eq!(got_report.summary, "all tidy");
        assert_eq!(got_report.artifacts, ["notes.md"]);
        assert_eq!(got_report.open_points, ["which folder?"]);
    }

    #[test]
    fn messages_are_numbered_in_order() {
        let conn = migrated();
        insert_worker(&conn, &record("w1", 5)).expect("insert");
        append_message(&conn, "w1", "first", 100).expect("append 1");
        append_message(&conn, "w1", "second", 101).expect("append 2");

        assert_eq!(
            messages(&conn, "w1").expect("messages"),
            ["first", "second"]
        );

        let mut stmt = conn
            .prepare("SELECT seq FROM agent_worker_messages WHERE run_id = ?1 ORDER BY seq")
            .expect("prepare");
        let seqs: Vec<i64> = stmt
            .query_map(["w1"], |r| r.get(0))
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("rows");
        assert_eq!(seqs, [1, 2]);
    }

    #[test]
    fn migrating_twice_is_a_no_op() {
        let mut conn = migrated();
        SqliteSchemaMigrator
            .migrate_to_latest(&mut conn)
            .expect("second migrate");

        for table in ["agent_workers", "agent_worker_messages"] {
            let count: i64 = conn
                .query_row(
                    "SELECT count(*) FROM sqlite_master WHERE type='table' AND name = ?1",
                    [table],
                    |r| r.get(0),
                )
                .expect("query");
            assert_eq!(count, 1, "expected table `{table}`");
        }
    }

    #[test]
    fn worker_status_round_trips_through_its_text() {
        let all = [
            (WorkerStatus::Working, "working"),
            (WorkerStatus::WaitingApproval, "waiting_approval"),
            (WorkerStatus::Parked, "parked"),
            (WorkerStatus::Done, "done"),
            (WorkerStatus::Blocked, "blocked"),
            (WorkerStatus::Stopped, "stopped"),
            (WorkerStatus::Failed, "failed"),
        ];
        for (status, text) in all {
            assert_eq!(status.as_str(), text);
            assert_eq!(text.parse::<WorkerStatus>().ok(), Some(status));
        }
        assert_eq!(
            serde_json::to_string(&WorkerStatus::WaitingApproval).expect("json"),
            "\"waiting_approval\""
        );
    }
}
