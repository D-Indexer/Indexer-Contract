-- Canonical relational projection for tools/replay events.
CREATE TABLE IF NOT EXISTS indexer_cursor (id boolean PRIMARY KEY DEFAULT true, ledger BIGINT NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS event_log (
  ledger BIGINT NOT NULL, tx_index INTEGER NOT NULL, event_index INTEGER NOT NULL,
  topic TEXT NOT NULL, payload JSONB NOT NULL, PRIMARY KEY (ledger, tx_index, event_index)
);
CREATE TABLE IF NOT EXISTS folders (name TEXT PRIMARY KEY, owner TEXT, expires_at BIGINT, state TEXT);
CREATE TABLE IF NOT EXISTS portfolios (owner TEXT NOT NULL, template_id INTEGER NOT NULL, cid TEXT NOT NULL,
  updated_ledger BIGINT NOT NULL DEFAULT 0, PRIMARY KEY (owner, template_id));
CREATE TABLE IF NOT EXISTS admins (address TEXT PRIMARY KEY);
CREATE TABLE IF NOT EXISTS guardians (owner TEXT NOT NULL, guardian TEXT NOT NULL, PRIMARY KEY (owner, guardian));
CREATE TABLE IF NOT EXISTS fee_events (ledger BIGINT NOT NULL, tx_index INTEGER NOT NULL, event_index INTEGER NOT NULL,
  token TEXT NOT NULL, amount NUMERIC NOT NULL, PRIMARY KEY (ledger, tx_index, event_index));
