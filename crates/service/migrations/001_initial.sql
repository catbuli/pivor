CREATE TABLE settings (
  id INTEGER PRIMARY KEY CHECK(id = 1),
  data TEXT NOT NULL CHECK(json_valid(data) AND json_type(data) = 'object'),
  schema_version INTEGER NOT NULL DEFAULT 1 CHECK(schema_version >= 1)
);
CREATE TABLE tasks (
  sequence INTEGER PRIMARY KEY AUTOINCREMENT,
  id TEXT NOT NULL UNIQUE,
  idempotency_key TEXT UNIQUE,
  request TEXT NOT NULL CHECK(json_valid(request) AND json_type(request) = 'object'),
  data TEXT NOT NULL CHECK(json_valid(data) AND json_type(data) = 'object'),
  CHECK(json_extract(data, '$.id') IS id),
  CHECK(json_type(data, '$.session_id') IS 'text' AND length(json_extract(data, '$.session_id')) > 0),
  CHECK(json_type(data, '$.cli_id') IS 'text' AND length(json_extract(data, '$.cli_id')) > 0),
  CHECK(json_type(data, '$.state') IS 'text' AND length(json_extract(data, '$.state')) > 0)
);
CREATE INDEX tasks_session ON tasks(json_extract(data, '$.session_id'));
CREATE INDEX tasks_native_session ON tasks(json_extract(data, '$.cli_id'), json_extract(data, '$.provider_session_id'), sequence DESC);
CREATE TABLE removed_task_keys (key TEXT PRIMARY KEY NOT NULL);
CREATE TABLE task_processes (
  task_id TEXT PRIMARY KEY NOT NULL REFERENCES tasks(id) ON DELETE RESTRICT,
  pid INTEGER NOT NULL CHECK(pid > 0),
  pgid INTEGER,
  started_at_us INTEGER
);
CREATE TABLE mcp_evidence (
  kind TEXT NOT NULL,
  identity TEXT NOT NULL,
  config_key TEXT NOT NULL,
  data TEXT NOT NULL CHECK(json_valid(data) AND json_type(data) = 'object'),
  PRIMARY KEY(kind, identity)
);
PRAGMA application_id=1346983506;
PRAGMA user_version=1;
