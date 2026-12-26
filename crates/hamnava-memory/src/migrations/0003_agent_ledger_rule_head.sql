-- 0003_agent_ledger_rule_head.sql
--
-- M6 follow-up to 0002. The ledger hash covers the winning policy rule id
-- (SEC-33 traceability), so the row must store it to be re-verifiable.
-- `agent_ledger_head` records each run's chain end (row count + last
-- hash) outside the ledger table itself: that is what makes a truncated
-- tail detectable, which a self-consistent chain alone cannot show.

ALTER TABLE agent_ledger ADD COLUMN rule_id TEXT;

CREATE TABLE IF NOT EXISTS agent_ledger_head (
    run_id TEXT PRIMARY KEY,
    len    INTEGER NOT NULL,
    hash   BLOB NOT NULL
);
