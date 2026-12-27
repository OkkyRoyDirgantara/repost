# Data model

Status: approved for work · 24 December 2026 · Revised for Rust + iced · Updated with the spike results, 25 December 2026

Related documents: [PRD](prd.md) · [UI specification](ui-spec.md) · [Architecture](architecture.md) · [Roadmap](roadmap.md)

## 1. Principles

1. **The original JSON is the source of truth.** Every collection, folder, request, and example stores its own piece of the v2.1 JSON as it is. Sending uses our own Rust types, which are made from that JSON. The objects of the Postman SDK exist only inside `script-host`.
2. **What we do not know is still stored.** The v2.1 schema allows additional fields at every level, and real files do contain them.
3. **Different forms stay different.** A missing `auth` means "inherit from the parent", `noauth` means "no auth", and `null` is stored as `null`. Text and object, `?a` and `?a=`, are kept apart too.
4. **Local values are separate from shared values.** An export contains only what is shared.
5. **Secrets are never written as plain text** in the database, with the limits that section 5 explains.

## 2. Relations between the data

```mermaid
erDiagram
  WORKSPACE ||--o{ COLLECTION : contains
  WORKSPACE ||--o{ ENVIRONMENT : contains
  WORKSPACE ||--o{ TAB : opens
  WORKSPACE ||--o{ HISTORY : records
  WORKSPACE ||--o{ COOKIE : stores
  COLLECTION ||--o{ NODE : contains
  NODE ||--o{ NODE : "folder contains"
  NODE ||--o{ EXAMPLE : has
  COLLECTION ||--o{ VARIABLE : has
  ENVIRONMENT ||--o{ VARIABLE : has
  TAB ||--o| DRAFT : "not saved yet"
  VARIABLE |o--o| SECRET : "encrypted value"
```

## 3. SQLite tables

Every `id` is a UUID made by the application. Times are stored as Unix milliseconds. `doc` holds JSON. `sort_key` is a fractional number with an initial spacing of 1000, the same as `order` in the v3 format.

```sql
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
  shared_secret_id TEXT,
  local_state TEXT NOT NULL CHECK (local_state IN ('none','value','unset')),
  local_value TEXT,                  -- JSON; NULL if secret
  local_secret_id TEXT,
  from_script INTEGER NOT NULL DEFAULT 0,
  sort_key REAL NOT NULL, updated_at INTEGER NOT NULL,
  removed INTEGER NOT NULL DEFAULT 0, -- deleted, but Undo still works; the row goes when the app is opened again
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
  cert_path TEXT, key_path TEXT, pfx_path TEXT, passphrase_secret_id TEXT, enabled INTEGER NOT NULL
);

CREATE TABLE oauth_token (
  id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
  name TEXT NOT NULL, config TEXT NOT NULL,
  access_secret_id TEXT NOT NULL,
  refresh_secret_id TEXT, id_token_secret_id TEXT,
  token_type TEXT, scope TEXT, expires_at INTEGER, created_at INTEGER NOT NULL
);

CREATE TABLE setting (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE keybinding (command_id TEXT PRIMARY KEY, binding TEXT);

CREATE VIRTUAL TABLE node_search USING fts5(name, url_text, description, content='', contentless_delete=1);
```

Notes on the design:

- **Position markers.** `"item": []` and the like stay in `doc`, so the order of the original fields survives an export. Their content is replaced by the rows of the child tables.
- **Rev.** `tab.base_rev` is set every time a tab loads its content from the table. If `rev` in the table is different by the time of saving, the UI shows a conflict. `rev` goes up when the content of `doc` changes, not when the item is moved or renamed. Renaming, from the sidebar or from the breadcrumb, is saved at once and also updates the name in a draft that is open.
- **Row ids.** For an item that is made in the application, the row id is the same as the `id` in its document (`_postman_id` for a collection). An imported item gets a new row id, and the `id` from the file stays stored in `doc`.
- **Tabs and deleted items.** The tabs of a folder and a collection are closed when their item is deleted, with a `closed_at` equal to the `deleted_at` of that item. Undo opens exactly those tabs again. The tab of a request stays open and behaves like a request that was never saved. The list of closed tabs keeps 20 entries, plus every closed tab that still has a draft.
- **Preview tab.** The Store replaces only a preview tab that is open and has no unsaved content. No other tab is ever replaced: a preview that was edited becomes a permanent tab, the new tab opens next to it, and the Store sends the event `TabsChanged`.
- **A draft for an unknown tab.** The UI sends drafts only between the opening and the closing of a tab. A draft for a tab that the Store does not know is kept and tried again without limit, and every failure is reported. That draft is not dropped silently (assumption, awaiting confirmation).
- **Example** has its own table because its body can be large and is rarely opened.
- **`local_state = 'unset'`** is needed when a script calls `pm.environment.unset()` on a variable that has a shared value: the variable counts as missing on this computer, but the export does not change.
- **Script trust.** A script runs only if the collection is trusted and no item on its path is marked `untrusted`. An item that is moved or duplicated from an untrusted place gets its own `untrusted` mark, so it does not become trusted just because it moved. The full rules are in [architecture section 7.4](architecture.md).
- **File permissions.** `src` in `doc` always holds the location of the file. The permission to read it is recorded separately in `file_grant`, per collection and per purpose, so a certificate key that was once chosen cannot be attached by an imported request. When a new request is saved, its permissions are copied from the tab to the collection.
- **Shortcuts** that the user changed are stored in the setting `ui.shortcuts` (section 13). The table `keybinding` has been in the schema from the start, but is not used.
- **On the first start,** the application makes one workspace together with its row of globals.
- **Deleting a workspace** takes effect at once and cannot be undone. The collections are deleted completely one by one, then the row of the workspace with its environments, history, cookies, tokens, and tabs. Response bodies and secrets that are no longer used are deleted too, and so are their words in the search index. The last workspace cannot be deleted.
- **Stored OAuth tokens.** An `oauth2` block points to its token with the attribute `$token`, which holds `oauth_token.id`, and `accessToken` is not written next to it. So a refreshed token applies at once to all requests that use it, without a change to any `doc`. That attribute has a meaning only in this data folder: import and export always drop it. If the token is deleted, the request is sent without a token. The column `oauth_token_id` of the first schema is not used yet. `config` holds one secret with the addresses, the client, and the parameters for refreshing the token, with the values that the variables had when the token was obtained. `created_at` holds the time when the token was last issued, and an older answer does not overwrite a newer one.
- **The copy columns may be empty.** The v2.1 schema does not require a name. The UI shows the URL or "Untitled", and no field is added to `doc`.
- **Complete removal from the index.** `secure_delete` alone does not clear what is left of words in the FTS5 index; U5 showed that deleted words were still in the file. So a permanent deletion takes the index rows out in the same transaction, then runs `optimize` on `node_search` and truncates the WAL. The same is done after a collection is replaced.
- **Search.** `node_search.rowid` is the same as `node.pk`. The index is written in the same transaction as the change of `node`, and `description` is read from `doc`. When a folder or a collection is deleted, all of its content is taken out of the index; Undo puts it back. Rebuilding means `delete-all` and then filling it again. Secret text does not go into the index. This index finds only the beginnings of words: `OrderById` does not find `getOrderById`. So the sidebar filter works in memory and matches a piece of text anywhere. A search query is cut to at most 16 different words, each at most 64 characters long. The schema does not change. Measured in U5: a search finishes in 0.02 to 1.5 ms.

## 4. Internal form of a request

The UI and the engine work directly on the v2.1 JSON, with readers and writers in the crate `core` that accept every valid form.

**Our own JSON tree.** Postman documents are not parsed with `serde_json`, because that library changes how numbers are written (`1E5`, `1.0`, 25-digit numbers), drops duplicate keys, and rejects pieces of emoji that Postman accepts. The tree in `core` keeps the text of numbers, the key order, and duplicate keys (the last one counts). `serde_json` is still used for settings and for messages between processes.

Results of U5 for this tree: of 445 official sample files, 420 came back with the same tree after being read and written again, and 370 of those were the same to the byte. The other 25 files are schema sources with comments in them, which `JSON.parse` in Node rejects too. Of 200,000 random inputs, none gave a result different from Node. A 50 MB collection is parsed in 100 to 127 ms and written in 63 to 68 ms.

Accepted forms:

| Part | Forms that must be accepted |
|---|---|
| `request` | Text (meaning GET to that URL) or object |
| `url` | Text or object; `host` and `path` can be text or an array |
| `header` | Array or one text |
| `description` | Text, object `{content, type}`, or `null` |
| `script.exec` | Array of lines or one text |
| `formdata[].src` | Text, array, `null`, or missing |
| `auth`, `body` | Object, `null`, or missing |

Rules for editing:

1. A part that is not touched is not rewritten, and that includes its form.
2. If the URL changes, `raw`, `protocol`, `auth`, `host`, `port`, `path`, `query`, `hash`, and `variable` are rebuilt together. Parts that are not in the new URL are removed. If even one is left behind, the old address could be used, because Postman and Newman read those parts and not `raw`. Our engine follows the same rule. Disabled query rows exist only in `query`.
   Old and new rows are matched by key and by the order in which they occur. A matching row keeps its description and its other fields, and disabled rows stay in their position. If the name of a path variable is changed, its value is kept by position.
   If the `url` object of an import has only `raw`, the engine parses it before sending, without changing `doc`.
   Details in use since M1: `raw` is always written. A new path variable is written as `{"type":"any","key":name}`. A `query` or `variable` member that becomes empty is removed, unless it was already `[]` before.
3. Changing the body type does not delete the content of the other types. `mode` only chooses the active one.
4. An auth type that has no form in the UI is shown as "can't be edited here", and its content stays intact (FR-EXP-01).

## 5. Secrets

What is encrypted (AES-256-GCM, see [architecture section 12](architecture.md)):

- The local value **and** the shared value of variables that are marked secret. Changing the secret mark moves both.
- Cookie values, certificate passphrases, the proxy password, and all OAuth tokens.
- The sensitive auth attributes in every `doc`: collection, folder, request, draft, history, example (`originalRequest`), and the whole content of `oauth_token.config`:

| Auth type | Attributes |
|---|---|
| basic, digest, ntlm | `password` |
| bearer | `token` |
| apikey | `value` |
| jwt | `secret`, `privateKey` |
| oauth2 | `accessToken`, `refreshToken`, `idToken`, `clientSecret`, `password`, `code`, `codeVerifier`, `code_verifier` |
| oauth1 | `consumerSecret`, `tokenSecret`, `privateKey`, `verifier` |
| awsv4 | `secretKey`, `sessionToken` |
| hawk | `authKey` |
| edgegrid | `accessToken`, `clientToken`, `clientSecret` |
| asap | `privateKey` |

For `oauth2`, every `value` in `authRequestParams`, `tokenRequestParams`, and `refreshRequestParams` is encrypted too, and so are the `Set-Cookie` values in `history.response`. The following are treated the same way: the passphrase of `certificate` and the password of `proxy` in an imported request, and the values of variables marked secret in a folder or a request.

In `doc`, such a value is replaced by `{"$secret": "<id>"}` and put back when sending or exporting. If the value is only a reference such as `{{token}}`, its text is left alone.

The marker is read only in the positions named above. Anywhere else, an object of the same form is ordinary data. The UI receives the marker, not the value: the field is shown masked, and the real value is requested from the Store when the user presses the eye icon. A field that is not touched sends back the same marker. While the keychain is locked, a new value is kept in memory only: its marker is already in `doc`, and its row follows when the keychain opens. Data from before M2 is encrypted once, when the keychain opens for the first time; the key `secrets.documentsSealed` in the table `setting` records that this is done. The key `secrets.sealedPlaces` records the list of positions that was used at that time. If the list grows in a new version, every `doc`, history included, is checked once more.

**Rules for `secret` rows.** A row is never changed: a new value means a new row. So several `doc`s may use the same `id`, and "Don't save" does not damage the stored value. What is encrypted is the JSON of the original value, so a number is still a number when exported. Rows that are no longer referenced are deleted when the application is opened (section 14). A duplicate seals its own copy of its secrets (assumption, awaiting confirmation).

**The limits.** Secrets that are typed directly into a header, the URL, the body, or a script are stored as plain text, because the application cannot recognise them with certainty. The UI offers "Set as variable" for headers whose name is commonly used for secrets, for example `Authorization`. Response bodies that are stored in the history, and the body, headers, and cookies in an example, are not encrypted either.

**History** stores the content of the draft at the moment Send is pressed, **before the Pre-request script and before variables are filled in**. Changes made by scripts are not stored, because scripts often put a token directly into a header.

**Example.** "Save as example" stores `originalRequest` from the content that was really sent, with the same rules. The response is stored as it is. A body over 5 MB or one that is not text is not stored with it, and the toast says so (assumption, awaiting confirmation).

**The masking rules** are shared by `url_display` and the Console. Written as `••••` are:

1. All headers and query parameters that auth produces, including `Basic` and `Proxy-Authorization`.
2. The values of `Cookie` and `Set-Cookie`.
3. The value of every secret that was used in that send, wherever it appears in the request, the response, and the script log, also in percent-encoded, base64, and JSON-escaped form. A secret that contains `+` is also searched for with a space in that place, because servers read `+` in a query as a space. A value shorter than 4 characters is masked only in known positions, because searching for it in all text would ruin the log.

## 6. Variables

### 6.1 The value that applies

The value of a variable = the local value if there is one, otherwise the shared value. **Share value** moves the local value to the shared value; after that there is no local value any more. **Reset to shared value** drops the local value. A secret value that cannot be read because the keychain is locked counts as not known yet, not as empty: a request that uses it is not sent. The order of the scopes, the winner first:

1. Local (`pm.variables.set`)
2. Iteration data (Phase 2)
3. Active environment
4. Collection
5. Globals
6. Dynamic variables

A `variable` on a folder or a request in a v2.1 file is not used when sending, the same as in the Postman runtime. Its content is still stored, and the UI says that it has no effect.

### 6.2 Substitution rules

| Situation | Result |
|---|---|
| Name not found | The text `{{name}}` stays and is sent along |
| Value contains `{{other}}` | Filled in again, at most 19 rounds. The text that variables add is limited to 10 MB per field and checked before memory is used. If that is exceeded, sending stops with an error that names the variable. Previews and popovers stop at 64 KB |
| `{{a-{{b}}}}` | The inner part is filled in first |
| Circular reference | Stops at the limit of rounds without an error; the UI gives a warning |
| `{{ name }}` with spaces | The spaces count as part of the name |
| Disabled variable | Skipped, the search goes on in the next scope |
| Duplicate name in one scope | The last enabled row wins |
| Path variable `:id` | Filled in first, so its value may contain `{{...}}` |
| Dynamic variable | A new value for every occurrence |

There are 118 dynamic variables. Their word lists and functions were moved into Rust tables from the Postman SDK and faker 5.5.3 (MIT), so these variables do not have to wait for the JavaScript engine. An automatic test compares the names and the form of the results with the SDK. The crate `fake` is not used because its word lists are different. The preview shows an example with a note that the value that is sent will be different.

### 6.3 Changes from scripts

`pm.environment.set`, `pm.collectionVariables.set`, and `pm.globals.set` change the **local value**. A new variable is made with a local value only. `pm.variables.set` applies only during one send.

- `set` changes the last enabled row with that name. If all of them are disabled, a new row is made.
- `unset` marks **all** enabled rows with that name, so that the old value of a duplicate row does not show up again.
- A row that a script made and that has no shared value is deleted by `unset`. A row from the user or from an import is never deleted.
- The option `secret: true` from a script sets `is_secret` and encrypts the value. `secret: false` does not open up a variable that is already marked secret.
- A value that is not text is stored as its JSON text.
- A locked secret variable reads as empty in a script.

## 7. Importing collection v2.1

1. Read the file, detect the encoding, then parse the JSON with the parser in `core`. Accepted are UTF-8 with or without one BOM, and UTF-16 with or without a BOM. Invalid UTF-8 bytes are replaced and reported, not rejected. A failure reports the line and the column. The depth is limited to 1,000 levels, and the size is limited too, with a clear message.
2. Recognise the type from the content, not from the file name: `info.schema` for a collection, `_postman_variable_scope` for an environment and globals.
3. A v2.0 collection is converted with a small function in `core`: every `auth.<type>` is changed from an object to an array of `{key, value, type}`, also in `originalRequest`, then `info.schema` is replaced. Other fields are not touched. A v1 collection is rejected with a clear message. A YAML v3 folder is recognised, and the user is told that it will be supported in Phase 2.
4. Check only the basic structure: `info.name`, `item` is an array, and every entry is an object. Full schema validation is **not** used to reject a file, because the v2.1 schema does not contain the auth types `jwt` and `asap`, which Postman does use.
5. Split it into table rows. An entry with the key `item` is a folder; anything else is a request.
6. Move the sensitive auth attributes to the table `secret`. If the imported file already has an object `{"$secret": ...}` in such a position, that object is encrypted like any other value, so that a `$secret` in a file cannot point to a secret of the user. Variable values from the file become shared values; if the variable is secret, the value is encrypted at once (`shared_secret_id`).
7. Set `origin = 'import'` and `script_trust = 'untrusted'`.
8. Show a summary: the number of folders, requests, and scripts, plus what the user should know: SSL verification that is turned off in the file, a `proxy` or `certificate` that a request brings along (stored but not used), file attachments with their locations, variables in folders, and auth without a form. The summary also names variables that are referenced but are not in the file, grouped by destination host if the host is written out directly. Names that currently have a secret value in the active environment or in globals are marked, because their value will be sent to that host.

Every file is imported in one transaction. A failure in the middle leaves no half-finished data from that file.

**Folder.** All `.json` files in it are read, subfolders included. Symbolic links are not followed, and the total number and size are limited. The type of each file is recognised from its content (step 2). JSON that is not from Postman is skipped, and the number of those files is given. The summary lists each file with a checkbox and the choice between copy and replace. A broken file is shown with the location of its error and does not make the others fail.

If the name already exists, the user chooses between making a copy (the default) and replacing the old one. When replacing, local values are copied to the new variables with the same `key`, and the summary names the local values that have no counterpart. The old one is marked with `deleted_at` and can be brought back with Undo. This rule applies to environments too.

- An old variable that is marked secret makes its new variable secret too, so that the copied value does not become plain text.
- If the environment that is replaced is active, `active_environment_id` moves to the new one. Undo puts it back. The colour of the old environment moves along.
- Undo for globals is available only until the application is closed.
- **Globals** exist only once per workspace, so there is no copy choice. The user chooses between merging by `key` (the default) and replacing everything.

## 8. Export

- `info.schema` is written with the domain `schema.getpostman.com`. The Postman documentation says that the domain `schema.postman.com` is rejected on import.
- `id` is written for a new item, or for an item that already had an `id` in the original file.
- Local values are not included. A variable that has only a local value is exported with an empty value, and the UI gives the number of these before saving.
- The values of secret variables are emptied unless the user ticks "Include secret values". Only the shared value is included then, not the local value.
- Sensitive auth attributes are put back into their original form after a warning (FR-EXP-02), with the choice to empty them.
- Secrets that cannot be read, for example because the keychain is locked, are exported as empty text, and their number is given.
- The same warning lists the examples that contain `Set-Cookie`, a cookie list, or an `Authorization` header with a direct value. The dialog reminds the user that example bodies are exported too and are not checked. Emptying values applies only to the exported file.

**Main test:** an import followed by an export without changes must give a JSON tree that is deeply equal, including the order of keys and arrays, the way numbers are written, unknown fields, and the difference between `null` and missing. The exceptions are the values of secret variables, v2.0 files, and an `info.schema` that uses the domain `schema.postman.com`.

## 9. Environment and globals

Form of the file: `name`, `values[]` with `{key, value, type, enabled}`, and `_postman_variable_scope`.

- An `enabled` that is missing or `null` means enabled.
- Internally there is only one column `enabled`. The original form (`enabled` or `disabled`) is put back on export.
- `type: "secret"` in a file still holds its value as plain text. On import, that value becomes an encrypted shared value.
- `color` in a Postman file is a number on a scale that is not documented. The original number is kept in `doc`, and the user chooses the colour in the application.

## 10. cURL import

The parser is our own, in the crate `formats`. Postman's package (`curl-to-postmanv2`) drops or misreads many options, and the existing Rust crates know only a few options. The test commands of the Postman package (Apache-2.0) are still used as test data.

| Option | Result |
|---|---|
| Method, header, `-d`, `--data-raw`, `--data-urlencode`, `-G`, `-u`, `-b`, `-I` | Mapped to the request |
| `-k`, `-L`, HTTP and TLS version | Mapped to request settings if there is an equivalent |
| `-m` (`--max-time`) | Reported as not used, because the collection format has no place for a timeout per request |
| `--json`, `-e`, `--oauth2-bearer` | Mapped to body and headers |
| `-F` with a file | A form-data row with `src` |
| `-d @file` | A file body; the user is asked to choose the file |
| `-x`, `--cert`, `--cacert`, and other options | Reported as not used, not dropped silently |

Quoting in bash style, `$'...'`, and "Copy as cURL (cmd)" from Chrome are supported. The original command is not copied to `description`, because it can contain a token.

## 11. Code snippets

`postman-code-generators` 2.1.1 (Apache-2.0) is bundled when the application is built and runs in `script-host` in tool mode, apart from the user's scripts. It receives a copy of the request object, because the cURL generator changes the object that it receives. Variables are filled in first. Secret values are masked until the user turns on "Show secret values". Secrets under four characters are not searched for in the text, because that would hide ordinary text too; the body is filled in again without those secrets. Copy copies exactly what is visible. The `postman-cli` generator is hidden.

## 12. YAML v3 folder (Phase 2)

Postman's official v3 format has a public schema. Three things already affect the design now:

1. All v3 objects are closed, so data that belongs to the application is stored in a separate file, not inside Postman's YAML.
2. Converting v2.1 to v3 loses data. Before converting, the application shows a list of what is lost and keeps the original file.
3. Local values stay in the database, never in a folder that goes into Git.

What has no place in v3 includes: folder and request variables, the `type` of a variable, disabled events, `script.src`, proxy and certificate per request, `disableBodyPruning`, the content of body types that are not active, and the time and cookies of an example. A disabled event must not turn into an active script.

## 13. Default settings

| Key | Default value |
|---|---|
| `request.timeoutMs` | 0 (no limit) |
| `request.maxResponseMb` | 50 |
| `request.httpVersion` | `auto` |
| `request.verifySsl` | on |
| `request.followRedirects`, `request.maxRedirects` | on, 10 |
| `request.encodeUrl` | on |
| `request.useCookieJar` | on |
| `request.allowOldTls`, `request.allowUnsafeRenegotiation` | off |
| `network.proxy.mode` | follow the system; other choices: manual, no proxy |
| `network.proxy.url`, `.bypass`, `.useEnvironment`, `.username`, `.password` | empty; the password is stored as `{"$secret": "<id>"}` |
| `network.extraCaPath` | empty |
| `script.timeoutMs`, `script.memoryMb` | 10,000 and 512 |
| `history.saveResponses` | off |
| `history.maxEntries` | 5,000, counted over all workspaces together (assumption, awaiting confirmation) |
| `ui.theme` | follow the system |
| `ui.responsePosition` | bottom |
| `ui.layout` | see below the table |
| `ui.activeWorkspaceId` | the first workspace; changes every time the user switches |
| `ui.snippet` | `{}`; holds `language` and `options` from the Code panel |
| `ui.shortcuts` | `{}`; one entry for each command whose shortcut was changed, for example `{"view.search": "cmd+shift+k", "tab.new": null}`. `null` means no shortcut. A command name that is not known is left alone |
| `files.workingDirectory` | `<application data>/files`, a separate folder that is empty at first |

`ui.layout` is one JSON object. Its default value:

```json
{
  "sidebar": { "view": "items", "open": true, "width": 264 },
  "right":   { "view": null, "open": false, "width": 300 },
  "console": { "open": false, "height": 240 },
  "split":   { "bottom": 0.60, "right": 0.50 },
  "window":  { "width": 1280, "height": 800 }
}
```

`sidebar.view` is `items`, `environments`, or `history`. `right.view` is `code`, `variables`, or `info`. `window` holds the window size outside of full screen, because the next start always opens an ordinary window. When it is read, sizes are limited as in [UI specification section 2](ui-spec.md) without changing the stored values. A choice that is not available yet in that version counts as `items` or as closed. If the response has to be shown at the bottom because space is tight, `ui.responsePosition` is not changed with it.

Storage rules since M1: only values that differ from the default value are written to the table `setting`. Unknown keys and values that cannot be read are left as they are. Unknown fields inside `ui.layout` are not kept.

A number that is typed in Settings is stored when typing is finished (`Enter`, or the focus moves), not per character.

The table `setting` also holds four internal keys that are not user settings: `session.restoreAttempts` (a counter for restoring tabs, [architecture section 13](architecture.md)), `session.sidebarExpanded` (the sidebar rows that are expanded), and `secrets.documentsSealed` and `secrets.sealedPlaces` (section 5).

A note from the spikes, an assumption awaiting confirmation: the value 512 for `script.memoryMb` applies to response bodies up to 20 MB. Above that, the limit is the larger of `script.memoryMb` and 1,024 MB ([architecture section 7.2](architecture.md)).

Settings per request are stored in `protocolProfileBehavior`, so they are exported too. Folders and collections from an imported file can have it as well. The order of precedence: request, nearest folder, collection, then the application setting. The UI always shows where the value that applies comes from.

| Option in the UI | Key in `protocolProfileBehavior` |
|---|---|
| SSL verification | `strictSSL` |
| Follow redirects, redirect limit | `followRedirects`, `maxRedirects` |
| HTTP version | `protocolVersion` |
| Encode the URL automatically | `disableUrlEncoding` (inverted) |
| Cookie jar | `disableCookies` (inverted) |
| Send the body with GET, HEAD, COPY, PURGE, UNLOCK | `disableBodyPruning`; has no application setting, off by default |
| Automatic headers that are turned off | `disabledSystemHeaders` |
| Two settings for old servers | `allowOldTls`, `allowUnsafeRenegotiation`. These keys are our own; Postman ignores them (assumption, awaiting confirmation) |

## 14. Maintenance

- **One application per data folder.** All the cleaning up below runs only after the lock on the data folder is obtained ([architecture section 5.1](architecture.md)). The temporary folder for response bodies is made separately for each data folder.
- **A draft** is written 500 milliseconds after the last keystroke, or 1 second after the first change that is not stored yet, whichever comes first (NFR-04). The database uses WAL mode with `synchronous=FULL` and `fullfsync=1`, so that a draft that was written survives a power failure. The measured cost is 3 to 4.6 ms per draft write (median), and at most 45 ms. Measured in U5: the process was killed 1,800 times while writing drafts, plus 440 times in the re-measurement, without damage to the database; at most 1,012 ms of typing was lost. A real power failure has never been tested.
- **Content of the data folder:** `data.db` (the database; its file name does not contain the name of the application), `app.lock`, `app.sock` (on Windows a named pipe instead), `keys.json` (exists only since M2), `bodies/` (response bodies that the history stores, one file per body), `backups/`, and `files/`. The folder has the permissions `0700`. Its default location on macOS is `~/Library/Application Support/app.repost.desktop`, and `app.repost.desktop.dev` for a development build. The name `data.db` is an assumption awaiting confirmation.
- **Deleted items.** Only the item that was deleted directly gets `deleted_at`. An item counts as deleted if it or one of its parents is deleted, so Undo on a folder does not bring back a request that had been deleted before. If the parent is deleted or missing at the time of restoring, the item goes to the root of the collection, and the `untrusted` mark of its old parent is written to that item too. Deleting the active environment empties `active_environment_id`.
- **Permanent removal** after 30 days is turned on only together with the Trash screen in Phase 2. In Phase 1 nothing is thrown away.
- **History** above `history.maxEntries` is deleted from the oldest on. Every time the history gets smaller, in whatever way, `response_body` rows that are no longer referenced are deleted together with their files. The same check runs when the application is opened, also for files without a row.
- **`secret` rows** are deleted when the application is opened if no `*_secret_id` column (in `variable`, `cookie`, `client_certificate`, and `oauth_token`) and no `$secret` marker refers to them. Markers are searched for in every `doc`, `history.response`, `oauth_token.config`, and `setting`, including deleted items and drafts. The cleaning up when the application is opened also removes `variable` rows that are marked `removed`; after that, their deletion can no longer be undone.
- **`PRAGMA secure_delete = ON`** on every connection, then `wal_checkpoint(TRUNCATE)` after an import and after a variable is marked secret. Without that, old text can still be read in the free space of the database file. A permanent deletion also cleans the search index and truncates the WAL (section 3).
- **Migrations** use `PRAGMA user_version`. Before a migration, the database is copied with the SQLite backup API, not by copying its file, because of WAL mode. The key stays in the keychain. The last three copies are kept. An old copy can contain values that were marked secret only later. Measured: the process was killed in the middle of a migration 40 times in U5 and 300 times in M1. The result was always the old version or the new version, never something in between, and the next start always succeeded.
- **Newer version:** a database from a newer version of the application is not opened, so that it is not damaged.

## 15. Sample files for tests

Taken from Postman's public repositories under the Apache-2.0 licence (`schemas` and `newman`), plus our own for the following cases:

- Unknown fields at every level, `auth: null`, `request` as text, `exec` as one text.
- Folders and requests without `name`, variables without `key`, a `url` object that has only `raw`.
- v2.0 files, including auth inside an example.
- `1E5`, `1.0`, `-0`, 25-digit numbers, duplicate keys, keys that are numbers, half of an emoji pair (`"\ud800"`), and a depth above 128.
- Variables that multiply: `a` holds ten `{{b}}`, `b` holds ten `{{c}}`, and so on.
- `formdata` with an empty `src`, `null`, and `[]`.
- Auth `jwt` and `asap`, and auth types that are not known.
- Variables that are duplicate, disabled, and of type boolean with the text `"false"`.
- A collection of three levels with scripts at every level.
- A collection of 2,000 requests for NFR-03.

## 16. Main sources

- [Collection schemas v2.1.0 and v3.0.0](https://github.com/postmanlabs/schemas) (Apache-2.0)
- [postman-collection SDK 5.3.1](https://github.com/postmanlabs/postman-collection/tree/v5.3.1), including the [substitution rules](https://github.com/postmanlabs/postman-collection/blob/v5.3.1/lib/superstring/index.js)
- [Format differences and behaviour of the Postman application](https://github.com/postmanlabs/collection-format-docs)
- [Inheritance of scripts from parent folders](https://github.com/postmanlabs/postman-collection/blob/v5.3.1/lib/collection/event-list.js)
