CREATE TABLE workspace (
  id TEXT PRIMARY KEY, name TEXT NOT NULL, sort_key REAL NOT NULL,
  active_environment_id TEXT, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL
);

CREATE TABLE collection (
  id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  oauth_token_id TEXT REFERENCES oauth_token(id) ON DELETE SET NULL,
  doc TEXT NOT NULL,                 -- root of v2.1; "item" and "variable" are [] as position markers
  origin TEXT NOT NULL CHECK (origin IN ('local','import')),
  script_trust TEXT NOT NULL CHECK (script_trust IN ('trusted','untrusted')),
  sort_key REAL NOT NULL, rev INTEGER NOT NULL DEFAULT 1,
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER
);

CREATE TABLE node (                  -- folders and requests
  pk INTEGER PRIMARY KEY,            -- a fixed rowid, used by node_search
  id TEXT NOT NULL UNIQUE, collection_id TEXT NOT NULL REFERENCES collection(id) ON DELETE CASCADE,
  parent_id TEXT REFERENCES node(id) ON DELETE CASCADE,
  kind TEXT NOT NULL CHECK (kind IN ('folder','request')),
  protocol TEXT NOT NULL DEFAULT 'http',
  name TEXT, method TEXT, url_text TEXT,            -- copies for the sidebar and the search, may be NULL
  script_trust TEXT CHECK (script_trust IN ('trusted','untrusted')),   -- NULL: follows the collection
  oauth_token_id TEXT REFERENCES oauth_token(id) ON DELETE SET NULL,
  doc TEXT NOT NULL,                 -- item of v2.1; "item" and "response" are [] as position markers
  sort_key REAL NOT NULL, rev INTEGER NOT NULL DEFAULT 1,
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER
);
CREATE INDEX node_tree ON node(collection_id, parent_id, sort_key);
CREATE INDEX node_parent ON node(parent_id);

CREATE TABLE example (
  id TEXT PRIMARY KEY, node_id TEXT NOT NULL REFERENCES node(id) ON DELETE CASCADE,
  name TEXT, code INTEGER, doc TEXT NOT NULL, sort_key REAL NOT NULL, rev INTEGER NOT NULL DEFAULT 1,
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER
);
CREATE INDEX example_node ON example(node_id, sort_key);

CREATE TABLE environment (           -- also holds one row of globals per workspace
  id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
  scope TEXT NOT NULL CHECK (scope IN ('environment','globals')),
  name TEXT NOT NULL, color TEXT,
  doc TEXT NOT NULL,                 -- JSON of the export; "values" is [] as a position marker
  sort_key REAL NOT NULL,
  created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER
);
CREATE UNIQUE INDEX one_globals ON environment(workspace_id) WHERE scope = 'globals' AND deleted_at IS NULL;

CREATE TABLE variable (              -- belongs to a collection or an environment (globals too)
  id TEXT PRIMARY KEY,
  collection_id TEXT REFERENCES collection(id) ON DELETE CASCADE,
  environment_id TEXT REFERENCES environment(id) ON DELETE CASCADE,
  key TEXT,                          -- may be NULL: v2.1 allows a variable that has only an "id"
  doc TEXT NOT NULL,                 -- the original object; the shared value is in here, unless it is secret
  enabled INTEGER NOT NULL, is_secret INTEGER NOT NULL,
  shared_secret_id TEXT REFERENCES secret(id),
  local_state TEXT NOT NULL CHECK (local_state IN ('none','value','unset')),
  local_value TEXT,                  -- JSON; NULL if secret
  local_secret_id TEXT REFERENCES secret(id),
  from_script INTEGER NOT NULL DEFAULT 0,
  sort_key REAL NOT NULL, updated_at INTEGER NOT NULL,
  CHECK ((collection_id IS NULL) <> (environment_id IS NULL))
);
CREATE INDEX variable_collection ON variable(collection_id, sort_key);
CREATE INDEX variable_environment ON variable(environment_id, sort_key);
CREATE INDEX variable_shared_secret ON variable(shared_secret_id) WHERE shared_secret_id IS NOT NULL;
CREATE INDEX variable_local_secret ON variable(local_secret_id) WHERE local_secret_id IS NOT NULL;

CREATE TABLE secret (
  id TEXT PRIMARY KEY, key_id TEXT NOT NULL,      -- the key in the keychain that encrypts this row
  nonce BLOB NOT NULL, ciphertext BLOB NOT NULL, created_at INTEGER NOT NULL
);

CREATE TABLE tab (
  id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
  kind TEXT NOT NULL,                -- request, folder, collection, environment, globals, example, history
  target_id TEXT, base_rev INTEGER,  -- rev when the content was last loaded from the table
  is_preview INTEGER NOT NULL, is_active INTEGER NOT NULL,
  sort_key REAL NOT NULL, ui_state TEXT NOT NULL, closed_at INTEGER
);

CREATE TABLE draft (
  tab_id TEXT PRIMARY KEY REFERENCES tab(id) ON DELETE CASCADE,
  doc TEXT NOT NULL, oauth_token_id TEXT REFERENCES oauth_token(id) ON DELETE SET NULL,
  script_trust TEXT NOT NULL CHECK (script_trust IN ('trusted','untrusted')),
  updated_at INTEGER NOT NULL
);

CREATE TABLE history (
  id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
  at INTEGER NOT NULL, method TEXT NOT NULL, url_display TEXT NOT NULL,
  outcome TEXT NOT NULL, status INTEGER, duration_ms INTEGER, size_bytes INTEGER,
  node_id TEXT, environment_id TEXT, doc TEXT NOT NULL,   -- content of the draft at Send, before scripts and variables
  oauth_token_id TEXT REFERENCES oauth_token(id) ON DELETE SET NULL,
  script_trust TEXT NOT NULL CHECK (script_trust IN ('trusted','untrusted')),
  response TEXT,                     -- status, headers, time, size; NULL if saving responses is off
  body_id TEXT REFERENCES response_body(id)
);
CREATE INDEX history_time ON history(workspace_id, at DESC);
CREATE INDEX history_body ON history(body_id);

CREATE TABLE response_body (         -- the body itself is in a file, not in the database
  id TEXT PRIMARY KEY, path TEXT NOT NULL, mime TEXT, size_bytes INTEGER NOT NULL, created_at INTEGER NOT NULL
);

CREATE TABLE cookie (
  workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
  domain TEXT NOT NULL, path TEXT NOT NULL, name TEXT NOT NULL,
  attributes TEXT NOT NULL, value_secret_id TEXT NOT NULL REFERENCES secret(id), expires_at INTEGER,
  PRIMARY KEY (workspace_id, domain, path, name)
);
CREATE INDEX cookie_secret ON cookie(value_secret_id);
CREATE TABLE cookie_script_domain (
  workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE, domain TEXT NOT NULL,
  PRIMARY KEY (workspace_id, domain)
);

CREATE TABLE file_grant (            -- files that the user chose; written by the Store after the file dialog
  real_path TEXT NOT NULL,
  purpose TEXT NOT NULL CHECK (purpose IN ('attachment','certificate')),
  scope_id TEXT NOT NULL,            -- id of the collection, id of the tab for a request that is not saved yet, or 'settings'
  granted_at INTEGER NOT NULL,
  PRIMARY KEY (real_path, purpose, scope_id)
);

CREATE TABLE client_certificate (
  id TEXT PRIMARY KEY, host_pattern TEXT NOT NULL, port INTEGER,
  cert_path TEXT, key_path TEXT, pfx_path TEXT, passphrase_secret_id TEXT REFERENCES secret(id), enabled INTEGER NOT NULL
);

CREATE TABLE oauth_token (
  id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
  name TEXT NOT NULL, config TEXT NOT NULL,
  access_secret_id TEXT NOT NULL REFERENCES secret(id),
  refresh_secret_id TEXT REFERENCES secret(id), id_token_secret_id TEXT REFERENCES secret(id),
  token_type TEXT, scope TEXT, expires_at INTEGER, created_at INTEGER NOT NULL
);

CREATE TABLE setting (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE keybinding (command_id TEXT PRIMARY KEY, binding TEXT);

CREATE VIRTUAL TABLE node_search USING fts5(name, url_text, description, content='', contentless_delete=1);
