-- A value can get the id of its secret while the keychain has not answered yet. The row of the
-- secret follows later, so these columns can't be foreign keys (data model section 5).

CREATE TABLE variable_new (
  id TEXT PRIMARY KEY,
  collection_id TEXT REFERENCES collection(id) ON DELETE CASCADE,
  environment_id TEXT REFERENCES environment(id) ON DELETE CASCADE,
  key TEXT,
  doc TEXT NOT NULL,
  enabled INTEGER NOT NULL, is_secret INTEGER NOT NULL,
  shared_secret_id TEXT,
  local_state TEXT NOT NULL CHECK (local_state IN ('none','value','unset')),
  local_value TEXT,
  local_secret_id TEXT,
  from_script INTEGER NOT NULL DEFAULT 0,
  sort_key REAL NOT NULL, updated_at INTEGER NOT NULL,
  removed INTEGER NOT NULL DEFAULT 0,  -- for Undo; the next start deletes the row
  CHECK ((collection_id IS NULL) <> (environment_id IS NULL))
);
INSERT INTO variable_new SELECT id, collection_id, environment_id, key, doc, enabled, is_secret,
  shared_secret_id, local_state, local_value, local_secret_id, from_script, sort_key, updated_at, 0
  FROM variable;
DROP TABLE variable;
ALTER TABLE variable_new RENAME TO variable;
CREATE INDEX variable_collection ON variable(collection_id, sort_key);
CREATE INDEX variable_environment ON variable(environment_id, sort_key);
CREATE INDEX variable_shared_secret ON variable(shared_secret_id) WHERE shared_secret_id IS NOT NULL;
CREATE INDEX variable_local_secret ON variable(local_secret_id) WHERE local_secret_id IS NOT NULL;

CREATE TABLE client_certificate_new (
  id TEXT PRIMARY KEY, host_pattern TEXT NOT NULL, port INTEGER,
  cert_path TEXT, key_path TEXT, pfx_path TEXT, passphrase_secret_id TEXT, enabled INTEGER NOT NULL
);
INSERT INTO client_certificate_new SELECT id, host_pattern, port, cert_path, key_path, pfx_path,
  passphrase_secret_id, enabled FROM client_certificate;
DROP TABLE client_certificate;
ALTER TABLE client_certificate_new RENAME TO client_certificate;

CREATE TABLE oauth_token_new (
  id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
  name TEXT NOT NULL, config TEXT NOT NULL,
  access_secret_id TEXT NOT NULL,
  refresh_secret_id TEXT, id_token_secret_id TEXT,
  token_type TEXT, scope TEXT, expires_at INTEGER, created_at INTEGER NOT NULL
);
INSERT INTO oauth_token_new SELECT id, workspace_id, name, config, access_secret_id,
  refresh_secret_id, id_token_secret_id, token_type, scope, expires_at, created_at FROM oauth_token;
DROP TABLE oauth_token;
ALTER TABLE oauth_token_new RENAME TO oauth_token;
