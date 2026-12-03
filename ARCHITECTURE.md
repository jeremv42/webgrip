# Architecture

WebGrip is a minimal web SQL client (PostgreSQL, MariaDB/MySQL and SQLite): a Vue SPA (TypeScript) that talks JSON to a small
Rust API, with no database of its own and no front-end store. The same API runs on its own behind Vite (the web install)
or inside the desktop app (Tauri).

## Technologies

| Layer | Tech | Role |
|---|---|---|
| Backend | **Rust**: **tokio**, **axum** | JSON REST API (`server/`, crate `webgrip-server`: a library + the `webgrip-server` binary) |
| | **postgres-protocol** (a small client of our own on it, `drivers/postgres/conn.rs`) | PostgreSQL: values as the server prints them, portals read `maxRows + 1` rows |
| | **mysql_async** | MariaDB/MySQL; rows are streamed, only the first `maxRows` are kept |
| | **rusqlite** (bundled SQLite) | SQLite: one file, opened read-write without creating it; run on blocking threads |
| | **russh** (ring) | SSH tunnels: a local port forwarded to the database, the server's host key pinned (`tunnel.rs`) |
| | **rustls** (ring), **aes-gcm** + **scrypt**, **hmac** | TLS to the databases (`tls.rs`: off / required / verified), encryption of the connections file, session cookies |
| Desktop | **Tauri v2** (`src-tauri/`) | Native window on the system's webview; runs the API in-process |
| Front end | **Vue 3** (`<script setup>`, Composition API) | SPA, state local to components, no Pinia nor router |
| | **Vuetify 4** (+ `vite-plugin-vuetify` auto-import, `@mdi/font` icons) | UI components, light/dark theme |
| | **Monaco Editor** (core + features, without the built-in languages) | SQL editor: shortcuts, menu, search… |
| | **monaco-sql-languages** + **dt-sql-parser** (ANTLR PostgreSQL / MySQL grammars, in a web worker) | Highlighting, syntax errors, context-aware completion, formatting (`sql-formatter`) |
| | **patch-package** | Local fix of `dt-sql-parser` (`patches/`), reapplied on every `npm install` |
| Tooling | **Vite 8** | Dev server, build, `preview` and `/api` proxy |
| | **concurrently** | Runs the API and Vite together (`npm run dev` / `npm start`) |
| | **TypeScript** (`vue-tsc` for the SPA, `tsc` for `shared/` and the configs) | Type checking only (`npm run typecheck`): Vite compiles the front end |
| | **oxlint** / **oxfmt** (oxc), **clippy** / **rustfmt** | Lint (`npm run lint`) and formatting (`npm run format`), TS and Rust |
| | **Vitest** (+ `@vue/test-utils`, `happy-dom`), **cargo test** | Tests (`npm test` runs both) |

## Layout

```
webgrip/
├── Cargo.toml                 Cargo workspace: server/ and src-tauri/ (one target/, one Cargo.lock)
├── server/                    Backend (Rust crate webgrip-server)
│   ├── src/
│   │   ├── main.rs            Web install: reads .env and the environment, listens on 127.0.0.1:3070 only
│   │   ├── desktop.rs         Desktop app: launch token, free port, Host check, serves dist/, key in the data folder
│   │   ├── app.rs             create_app(): routes, saved connections, driver cache, the /api guard
│   │   ├── auth.rs            Password, signed session cookie
│   │   ├── vault.rs           AES-256-GCM encryption of the connections file
│   │   ├── editors.rs         SQL editor tabs of each connection, saved in data/editors.json (not encrypted)
│   │   ├── dump.rs            Export / import with pg_dump, pg_restore, psql, mysqldump, mysql, sqlite3
│   │   ├── describe.rs        Structure export as Markdown (to paste into a chat, and the chat's describe_schema tool)
│   │   ├── chat.rs            Chat with Claude: runs the Claude Code CLI, serves its database tools over MCP (/mcp)
│   │   ├── chat_text.rs       The chat's text: TSV results, schema within a budget, CLI stream → events
│   │   ├── sql.rs             Statement splitting, pageable / read-only statements (Rust copy of shared/*.ts)
│   │   ├── types.rs           Rust side of shared/types.ts
│   │   ├── js.rs              JS semantics kept from the first version (number formatting, UTF-16 lengths…)
│   │   └── drivers/
│   │       ├── mod.rs         Common Driver trait
│   │       ├── plan.rs        Helpers shared by the plan parsers
│   │       ├── edit.rs        Cell editing: the table a result can be updated in, UPDATE builder
│   │       ├── postgres/
│   │       │   ├── conn.rs    Wire-protocol client: TLS, auth (SCRAM, MD5), text results, portals, notices
│   │       │   ├── mod.rs     PostgresDriver
│   │       │   └── plan.rs    EXPLAIN (FORMAT JSON) → plan tree
│   │       └── mariadb/
│   │           ├── mod.rs     MariadbDriver (values as mysql2 gave them)
│   │           ├── errors.rs  Error numbers → names (ER_NO_SUCH_TABLE…), generated from mysql2's list
│   │           └── plan.rs    EXPLAIN / ANALYZE FORMAT=JSON and MySQL's text tree → plan tree
│   └── tests/
│       ├── api.rs             The HTTP API with a fake driver (and a fake `claude` CLI for the chat)
│       ├── databases.rs       The drivers against real databases (WEBGRIP_TEST_PG / WEBGRIP_TEST_MYSQL, else skipped)
│       ├── golden.rs          Pure functions against tests/golden/*.json
│       └── golden/            Expected outputs, first written by the TypeScript server this one replaced
├── src-tauri/                 Desktop app (Tauri v2): main.rs, tauri.conf.json, splash page, icons
├── shared/
│   ├── types.ts               Types exchanged as JSON between the API and the SPA (connections, results, completion…)
│   ├── pageable.ts            Whether a statement only reads (can be run again to page), leading comments skipped
│   ├── splitSql.ts            Splits a SQL script into statements (the editor; the server has a Rust copy)
│   └── golden.test.ts         Checks both copies agree (the server's golden files)
├── client/                    Front end (Vite root)
│   ├── index.html
│   └── src/
│       ├── main.ts            Creates the Vue + Vuetify app (theme, component defaults)
│       ├── App.vue            Layout and global state: connection, current database/schema, execution
│       ├── api.ts             JSON fetch, identifier quoting, small localStorage wrapper
│       ├── grid.ts            Grid: number detection, sorting, TSV export, visible rows, column widths
│       ├── tabs.ts            Editor tabs: creation, closing, loading and saving per connection (on the server)
│       ├── chat.ts            Chat: conversation built from the stream, Markdown rendering (marked + DOMPurify), attached results
│       ├── style.css
│       ├── components/
│       │   ├── LoginDialog.vue        Password prompt (shown as soon as a request gets a 401)
│       │   ├── ConnectionDialog.vue   Create / edit / test / delete a connection
│       │   ├── DbTree.vue             Tree databases → schemas → tables → columns (loaded on demand), right-click menu
│       │   ├── DumpDialog.vue         Export / import of a database or schema: options, upload progress, the tool's output
│       │   ├── EditorTabs.vue         Editor tab bar (add, rename, close)
│       │   ├── SqlEditor.vue          Monaco wrapper (v-model, one model per tab, Ctrl+Enter, Ctrl+Shift+Enter) and completion
│       │   ├── ResultPanel.vue        One tab per executed statement (rows, plan, command, error, skipped)
│       │   ├── ChatPanel.vue          Right-hand chat drawer (WEBGRIP_CHAT): messages, tool calls, Insert / Copy on code, attach result
│       │   ├── PlanView.vue           Plan / Raw toggle: tree with self time / cost share, actual vs estimated rows, details; or the engine's output
│       │   └── ResultGrid.vue         Virtualized HTML grid: sorting, NULL, resizable columns, cell copy, cell editing, TSV copy
│       └── sql/
│           ├── sources.ts             Completion without Monaco: names, schema index, tables read by the statement
│           ├── pgsql.worker.ts        Entry point of the PostgreSQL parser worker
│           └── mysql.worker.ts        Entry point of the MySQL/MariaDB parser worker
├── patches/                   patch-package fixes of dependencies
├── **/*.test.ts               Vitest tests, next to the tested code (plan parsers: real EXPLAIN outputs in plan.fixtures.json)
├── data/connections.json      Saved connections, encrypted (created at run time, ignored by git)
├── data/editors.json          SQL editor tabs per connection, not encrypted (mode `600`)
├── .env                       WEBGRIP_PASSWORD, WEBGRIP_SECRET, WEBGRIP_CHAT… (ignored by git; template: .env.example)
├── dist/                      Front-end build (`npm run build`)
├── tsconfig*.json             tsconfig.app.json (SPA, vue-tsc) and tsconfig.node.json (API, tooling)
├── .oxlintrc.json / .oxfmtrc.json   Lint (oxlint) and formatting (oxfmt)
├── vitest.config.ts           Tests (project root, unlike Vite)
└── vite.config.ts             /api proxy, Tailscale + localhost listening, Monaco aliases, build
```

## Network

```
browser ──► Vite :5180 ──(/api/*)──► webgrip-server 127.0.0.1:3070 ──► PostgreSQL / MariaDB
              └── serves the SPA (dev: sources on the fly, preview: dist/)
```

- A single port for the browser: Vite serves the front end and proxies `/api` to the backend, which is **never** exposed (address `127.0.0.1` hard-coded).
- Vite listens on the IP of the `tailscale0` interface; in `npm run dev`, a small plugin (`localhostForward` in `vite.config.ts`) forwards `127.0.0.1:5180` to that address to keep `localhost` usable. `allowedHosts` allows the machine name and `*.ts.net` (MagicDNS). Without Tailscale, Vite stays on localhost.
- `npm run dev` = `cargo run` of the API (restart it after a server change) + Vite. `npm run build` builds the SPA and the
  release binary; `npm start` = that binary + `vite preview`, on the same address as the dev server.
- Variables: `WEBGRIP_PASSWORD`, `WEBGRIP_SECRET`, `WEB_PORT` (5180), `PORT` (internal API port, 3070), `WEBGRIP_DATA` (connections file). `server/src/main.rs` reads the `.env` of the working directory when it exists (variables already set win) and refuses to start without a password and a secret.

## Desktop app (`src-tauri/`)

```
Tauri window (system webview) ──► webgrip-server (same process) 127.0.0.1:<free port> ──► PostgreSQL / MariaDB
   └── splash page until it listens            └── serves dist/ and /api, no Vite
```

- The same SPA and API as the web version. The Tauri shell (`main.rs`) calls `webgrip_server::desktop::start` on
  Tauri's tokio runtime, then navigates its window to the server. There is no separate server process. The window has
  no Tauri IPC (no capability): it is a plain web page, limited by `on_navigation` to the server's origin and the
  splash page.
- **No password**: each launch draws a random 32-byte token (the `password` of `create_app`, with `desktop: true`). The
  window first opens `/api/desktop-login?token=…`, which sets the usual session cookie and redirects to `/`. Cookies of
  a previous launch are invalid (they are signed with the old token). `Features.desktop` hides the Log out button.
- The server only answers the `Host` `127.0.0.1:<port>` (421 otherwise): a site reaching it through DNS rebinding gets
  nothing, and has no cookie anyway.
- Data: `connections.json` and its key `secret.key` (random, mode `600`, made at the first launch) live in the app's
  data folder (`~/.local/share/dev.webgrip.desktop` on Linux, `~/Library/Application Support/…` on macOS,
  `%APPDATA%\…` on Windows). The key sits next to the file, so only the file permissions protect it (no OS keychain yet).
- Chat: on when a `claude` executable is found (`PATH`, then `~/.local/bin`, `~/.claude/local`, `/usr/local/bin`,
  `/opt/homebrew/bin`, since an app started from the desktop often lacks the shell's `PATH`); `WEBGRIP_CHAT=0` turns
  it off, `WEBGRIP_CHAT_RUN_QUERY` / `WEBGRIP_CHAT_MODEL` / `WEBGRIP_CLAUDE_BIN` work as in the web version.

## Backend

### API

| Method | Route | Role |
|---|---|---|
| POST | `/api/login` | `{ password }` → sets the session cookie (401 if wrong, 429 after 10 failures in a minute) |
| POST | `/api/logout` | Clears the cookie |
| GET | `/api/connections` | Connection list (no password, `hasPassword` instead) |
| GET | `/api/editors/:connId` | The editor tabs saved for a connection (`null` when none) |
| PUT | `/api/editors/:connId` | Saves the editor tabs of a connection (replaces them; 400 if malformed, 404 for an unknown connection) |
| POST | `/api/connections` | Creates or edits (empty password + `keepPassword` = keep the old one) |
| DELETE | `/api/connections/:id` | Deletes and closes the driver |
| POST | `/api/connections/test` | Tests a configuration (returns the server version) |
| GET | `/api/c/:id/info` | `{ hasSchemas, databases }` |
| GET | `/api/c/:id/schemas?db=` | Schemas (Postgres; empty list for MariaDB) |
| GET | `/api/c/:id/tables?db=&schema=` | Tables and views with their kind |
| GET | `/api/c/:id/columns?db=&schema=&table=` | Columns: name, type, not null, primary key |
| GET | `/api/c/:id/completion?db=&schema=` | `{ current, schemas, tables: [{ schema, name, kind, columns: [{ name, type, pk }] }], functions }` for completion (every user schema/database) |
| GET | `/api/c/:id/describe?db=&schema=` | `{ markdown }`: engine, version, tables/views with columns, keys, foreign keys and indexes (structure only, no data) |
| POST | `/api/c/:id/query` | `{ db, schema, sql, maxRows, explain? }` → `{ results: [...] }` (`explain`: `plan` or `analyze`) |
| POST | `/api/c/:id/rows` | `{ db, schema, sql, offset, count }` → `{ rows, truncated, total? }`: rows after the row limit (read-only statements only, `count` ≤ 100,000) |
| POST | `/api/c/:id/save` | `{ db, schema, target: { schema, table }, changes: [{ key, set }] }` → `{ updated }`: edited rows (see Cell editing) |
| POST | `/api/c/:id/cancel` | `{ db }`: cancels the running query |
| POST | `/api/c/:id/export` | `{ db, schema?, content, format, …options, filename }` → `{ token, name, size, output }`: runs the dump tool into a private file (see Export and import) |
| GET | `/api/exports/:token` | Sends that file once as an attachment, then deletes it (404 afterwards; deleted after 15 min if never fetched) |
| POST | `/api/c/:id/import?db=&schema=&format=&…options` | Body: the file, streamed (no size limit) into `psql` / `pg_restore` / `mysql` / `sqlite3` → `{ ok, output }` |
| GET | `/api/features` | `{ chat, chatRunQuery, desktop }`: what the server enables |
| GET | `/api/desktop-login?token=` | Desktop app only: the launch token → session cookie, then `303` to `/` |
| POST | `/api/c/:id/chat` | `{ message, sessionId?, db, schema }` → NDJSON stream of `ChatEvent` (only with `WEBGRIP_CHAT`, see Chat) |
| POST | `/mcp` | Not under `/api` (never proxied): MCP endpoint of the chat's tools, for the CLI process only (bearer token) |

Every route but `/api/login` requires the session cookie (else `401 { error }`).
Errors are returned as `4xx` with `{ error }`. SQL errors, however, are part of the result (`kind: 'error'`).

### Drivers

`app.rs` lazily creates one driver per saved connection and drops it when the connection is edited or deleted. Both drivers implement the `Driver` trait (`server/src/drivers/mod.rs`):

```
hasSchemas
test() · databases() · schemas(db) · tables(db, schema) · columns(db, schema, table) · completion(db, schema)
run(db, schema, statements, maxRows, explain?) · page(db, schema, sql, offset, count) · save(db, schema, target, changes) · cancel(db) · close()
```

Each driver handles two kinds of connections:

- **Metadata**: a small pool (Postgres: one pool per database, since a Postgres connection is bound to a database; MariaDB: a single pool, queries name the database).
- **Editor session**: one dedicated connection per database, which runs statements one after the other. `BEGIN`, `SET` and temporary tables therefore persist from one run to the next, as in DataGrip. One run at a time per session (`busy`); cancelling goes through the metadata pool (`pg_cancel_backend(pid)` / `KILL QUERY threadId`). `run`, `page` and `save` run in a task of their own, so a client that goes away (closed tab) never leaves a session halfway through an exchange; a Postgres connection found out of step anyway is replaced.

Specifics:

- **Postgres**: a small client of our own on the wire protocol (`conn.rs`), because the usual Rust clients only read binary results: values are returned as the server prints them in text (no conversion to dates, numbers or JSON), which keeps dates, `numeric`, `int8`, arrays, ranges, intervals and `bytea` exact. Statements that return rows (`SELECT`, `WITH`, `VALUES`, `SHOW`, `EXPLAIN`…) go through a portal read `maxRows + 1` rows at a time; the others through a simple query. TLS: `require` does not check certificates; `verify-full` checks the chain (CA file or public roots) and the host name (`tls.rs`). The chosen schema is applied with `SET search_path`. `NOTICE`s are collected per statement. Type names come from `pg_type` (cached).
- **EXPLAIN**: with `explain`, each statement (unless it already is an EXPLAIN) gets a prefix: Postgres `EXPLAIN ([ANALYZE, BUFFERS, ]FORMAT JSON)`, MySQL/MariaDB `EXPLAIN FORMAT=JSON`, and for ANALYZE `ANALYZE FORMAT=JSON` (MariaDB) or `EXPLAIN ANALYZE` (MySQL, text tree only). ANALYZE runs the statement, so the driver first opens a transaction (`BEGIN` … `ROLLBACK`), or a savepoint when the session is already in one (Postgres: `getTransactionStatus()`; MySQL: the `SERVER_STATUS_IN_TRANS` flag of a `DO 0`). A failure there (aborted transaction) is the statement's error, and the statement is not run. Postgres error positions are shifted back by the prefix length. The result carries `explain`. Any result that is an EXPLAIN output (ours or typed by the user) also carries `plan`, parsed by the driver (see Plans below), next to the raw rows.
- **MariaDB**: values keep the shapes mysql2 gave them (`dateStrings`, `bigNumberStrings`, `jsonStrings`): integers and floats as numbers; `BIGINT`, `DECIMAL`, dates and JSON as text; binary strings, `BIT` and geometries as `0x…`. Error codes are mysql2's names (`ER_…`). The session is opened directly on the chosen database. A command's warnings are read with `SHOW WARNINGS` (not a result set's: MySQL adds a note with the rewritten query to every EXPLAIN).

### Result format

```js
{ sql, start, end, ms, notices, explain?,
  kind: 'rows',    columns: [{ name, type }], rows: [[...]], truncated, total?, plan?, editable? }
| { kind: 'command', command, affected, info? }
| { kind: 'error',   error: { message, detail?, hint?, code?, position? } }
| { kind: 'skipped' }            // after an error, the following statements are not run
```

Rows are arrays (not objects) to support duplicate column names. `start`/`end` are the statement's positions in the text sent: the front end uses them, with `error.position`, to place the cursor on the error.

## Export and import (`dump.rs`, `DumpDialog.vue`)

- Right click on a database (or a Postgres schema) in the tree → **Export…** / **Import…**: a modal with the options, which are remembered per engine (`localStorage`).
- The server runs the engine's own tools, found in `WEBGRIP_TOOLS_DIR`, `PATH`, `/usr/lib/postgresql/<newest>/bin`, then Homebrew's libpq / mysql-client folders. The connection's settings go to them without touching the command line for secrets: Postgres through `PG*` variables (`PGPASSWORD`, `PGSSLMODE` = disable / require / verify-full, `PGSSLROOTCERT` = the CA file or `system`, `PGSSLCERT` / `PGSSLKEY`) and the database as `--dbname=dbname='…'`; MariaDB/MySQL with `--no-defaults`, `MYSQL_PWD` and the TLS flags of the client found (MariaDB's `--ssl` / `--ssl-verify-server-cert`, MySQL's `--ssl-mode`). An SSH tunnel is opened for the duration of the run; for Postgres, `PGHOSTADDR` dials it while TLS still checks the real host name.
- **Export**: `pg_dump` (`--format=plain|custom`, `--schema-only` / `--data-only`, `--schema="<name>"` for a schema, `--clean --if-exists`, `--create`, `--no-owner`, `--no-privileges`, `--inserts` / `--column-inserts`), `mariadb-dump` / `mysqldump` (`--no-data` / `--no-create-info`, `--single-transaction`, `--routines`, `--events`, `--triggers`, `--complete-insert`, `--skip-extended-insert`, `--databases`), `sqlite3 -readonly` (`.dump`, `.schema`, `.dump --data-only`). The output goes to a file of `data/exports/` (mode 600, folder emptied at startup); the modal then downloads it through a link, and the server deletes it once sent. A failure returns the tool's stderr (a `pg_dump` older than the server gets a hint).
- **Import**: the browser uploads the file (XMLHttpRequest, for the progress bar) and the server streams it into the tool's standard input: `psql --no-psqlrc --quiet` (results thrown away, `ON_ERROR_STOP=1`, `--single-transaction`; for a schema, `PGOPTIONS=-c search_path=<schema>`), `pg_restore` for a custom archive (detected by its `PGDMP` header in the browser), `mariadb` / `mysql` (`--force` when not stopping on errors), `sqlite3 -bail`. If the upload breaks off, the tool is killed before its input is closed, so it never runs a truncated script as a whole one. The answer carries the tool's output (first 64 KB); the tree reloads the node.
- **Desktop app**: `on_download` saves the file to the Downloads folder (` (2)` added when the name is taken).

## SQL splitting (`shared/splitSql.ts`, `server/src/sql.rs`)

Two copies of the same algorithm: the editor's (TS, to find the statement under the cursor) and the server's (Rust, to run statement by statement), with UTF-16 offsets as the editor counts. `shared/golden.test.ts` and `server/tests/golden.rs` check both against the same golden files (`server/tests/golden/split.json`, `pageable.json`), so a change to one must be made to the other. It splits on `;`, ignoring those inside strings `'…'`, identifiers `"…"` / `` `…` ``, comments `--`, `#` (MariaDB) and `/* */`, and `$tag$…$tag$` blocks (Postgres). It returns `{ sql, start, end }` for each statement.

## Editor and completion (`SqlEditor.vue`)

- **Loading**: Monaco's core and features, plus the `pgsql` / `mysql` languages of monaco-sql-languages (imported through deep paths: the package index would load the grammars of every dialect). The parsers (≈ 2.2 MB each) run in a web worker, loaded only for the dialect in use.
- **Monaco ≥ 0.53 adaptation**: monaco-sql-languages still uses the old paths (`monaco-editor/esm/vs/...`) and the old worker API (`createWebWorker({ moduleId, label, createData })`). Aliases in `vite.config.ts` resolve the paths, and `SqlEditor.vue` wraps `monaco.editor.createWebWorker` to provide the `Worker` (`client/src/sql/*.worker.ts`) and send it `createData`.
- **Completion**: on each request, the parser tells what the grammar expects at the caret (table, column, function, database… and the valid keywords) and the statement's entities (tables, aliases, subqueries, CTEs). The `completionService` crosses them with the schema returned by `/completion`:
  - tables of every schema (unqualified for the current schema), schemas, then the schema's tables after `schema.`;
  - typed columns of the tables visible from the statement, `alias.` → that table's columns, columns of subqueries and CTEs (`*` expanded);
  - keywords in a useful order (FROM, WHERE, JOIN… first), and first right after a finished identifier (`from t |`, `where a = 1 |`);
  - user functions, then built-in ones.
- **Workarounds for parser limits**: it does not attach the tables of an UPDATE/DELETE to their statement (visibility decided by position with `splitSql`), misses some aliases (read from the text), does not see the column list of an `INSERT INTO t (` nor, in MySQL, the tables of an UPDATE (extracted from the text by regex). `patches/dt-sql-parser+4.6.0.patch` fixes a crash on those same statements.
- **Diagnostics and formatting**: syntax errors underlined (worker), formatting with Ctrl+Alt+F or the context menu.

## Front end

- **State**: all shared state lives in `App.vue` (refs) and goes down through props; components send events up (`run`, `context`, `open-table`, `reload`, `saved`…). No store.
- **Browser persistence** (`localStorage`, prefix `webgrip.`): theme, current connection, database/schema per connection, editor tabs per connection (`tabs.<id>`: name and text of each tab, active tab; the old `sql.<id>` becomes the first tab), editor height, max rows.
- **Editor tabs**: `App.vue` holds the current connection's tabs (`tabs.ts`), saved on the server (`data/editors.json`) after a short pause and on page unload, so they survive a reload and a restart of the desktop app (whose port changes at each launch). Each tab's results stay in memory only. `SqlEditor` receives the tab id (`docId`) and keeps one Monaco model per tab: text, undo history, cursor and scroll belong to each tab. A run stores its results in the tab that started it, even if the user has switched to another one meanwhile. All runs go through the same database session, one at a time.
- **Execution flow**: `SqlEditor` emits `run({ sql, offset })` (selection, statement under the cursor or whole script) → `App.vue` calls `/query` with the current database and schema → `ResultPanel` shows one tab per result and opens the first error if there is one.
- **Tree** (`DbTree.vue`): nodes loaded when opened, rendered flat (computed indentation) to stay light; a click on a database/schema changes the editor's context, a double-click on a table appends and runs `SELECT * … LIMIT n`.
- **Plans**: each driver's `plan_of(columns, rows)` (`server/src/drivers/<engine>/plan.rs`) recognizes a plan by its single cell (Postgres: `QUERY PLAN` json; MySQL/MariaDB: `EXPLAIN` / `ANALYZE` JSON or `->` tree) and normalizes it into the shared `Plan` type (`shared/types.ts`): title, details, estimated / actual rows over all loops, cost, inclusive and exclusive time. Postgres times and costs are inclusive (exclusive = node − children); MySQL/MariaDB JSON gives each table or sort its own figures and the query block its total, so containers are rolled up from their children. `PlanView.vue` switches between this tree and the raw output (JSON indented), the choice kept in `localStorage`. The bars show each node's exclusive share of the total; a ×10 gap between actual and estimated rows is flagged (except a shortfall under a LIMIT).
- **Grid** (`ResultGrid.vue`): a plain HTML `<table>` (sticky header and row numbers), rather than a `v-data-table`, to keep control of rendering and density.
  - *Virtualization*: every row is exactly 24 px (one line, `nowrap`), so the rows on screen follow from `scrollTop`; only they (plus 10 above and below) are rendered, between two spacer rows of the right height. 20,000 rows render about 35 `<tr>`.
  - *Widths*: `table-layout: fixed` with a `<colgroup>`, so widths do not change while scrolling. Each column gets the width of its header or longest value (monospace: characters × measured character width), up to 420 px; dragging a header's edge resizes it, double-clicking the edge fits the content up to 800 px.
  - *Rows after the limit*: a truncated result of a read-only statement (`shared/pageable.ts`: `SELECT`/`WITH`/`VALUES`/`TABLE`/`SHOW` without DML, `INTO`, locking clause or sequence call) offers **Load more** / **Load all**. `POST /rows` runs the statement again on the editor session and skips the rows already shown: Postgres through a cursor read by batches of 5,000, MySQL/MariaDB while streaming. No SQL is rewritten (any `ORDER BY`, `LIMIT` or duplicate column name keeps working), at the cost of running the query again; without an `ORDER BY` the order may differ between runs. The page is appended to the result's rows (edits, keyed by row index, stay valid).
  - *Quick filter* (debounced) keeps the rows where a shown column contains the text, case-insensitive. *Hidden columns* (Columns menu) are left out of the grid, the filter and the TSV copy; both are kept when the next result has the same column names.
  - *Copy*: the hovered cell (tracked by delegation on `tbody`) shows a copy button when the column is at least 72 px wide and the value is not NULL.
- **Cell editing**: the driver tells whether a result is editable (`editable`: schema, table, the table column behind each result column, primary key). Postgres gives each field's table oid / column number, read in `pg_attribute` / `pg_index`; MySQL/MariaDB give `org_table` / `org_name`, read in `information_schema`. `edit.rs` keeps the one table whose whole primary key is in the result, each of its columns shown once (no self-join); only its columns are editable, minus generated ones (and binary ones in MySQL, shown as hex). A failed lookup only makes the result read-only. In the grid, a double-click edits in place (Enter / Escape; Shift+double-click, multi-line or long values: a dialog with a NULL box); edits are kept per result (`WeakMap`), so switching result tabs keeps them, and drawn as pending until **Save**. Save groups them by row (`{ key: values read, set: new values }`) and `POST /save` runs parameterized `UPDATE`s on the editor session, in a transaction (or a savepoint inside the user's own, refused in a failed one); each must match exactly one row (MySQL: `Rows matched` from the info, since `affectedRows` skips unchanged rows), otherwise everything is rolled back and the edits stay pending.

## Chat with Claude (`WEBGRIP_CHAT`)

No API key: the server runs the Claude Code CLI installed on the machine (`WEBGRIP_CLAUDE_BIN`, default `claude`), logged
in with the owner's account, once per message:

```
claude -p --output-format stream-json --verbose --include-partial-messages --tools "" --strict-mcp-config
       --mcp-config <file> --allowedTools mcp__webgrip__… --permission-mode dontAsk --setting-sources ""
       --disable-slash-commands --system-prompt <WebGrip's> [--model …] [--resume <sessionId>]
```

- **No built-in tool** (`--tools ""`: no shell, files nor web), no user / project settings, hooks or other MCP servers;
  anything not allowed is denied (`dontAsk`). The only tools are WebGrip's, scoped to the chat's connection:
  `list_databases`, `list_tables`, `describe_schema` (the Markdown of `describe.rs`: structure only) and, only with
  `WEBGRIP_CHAT_RUN_QUERY=1`, `run_query`.
- **Size**: every tool result is capped at 40,000 characters (≈ 10k tokens), under the CLI's limit for an MCP result
  (25k tokens), above which it saves the result to a file this Claude cannot read. `describe_schema` (`describe_for_chat`)
  gives the full Markdown when it fits; else an overview as detailed as fits (one line per table: columns with types,
  PK and `→` foreign keys; then column names only; then table names), and its `tables` argument gives the full detail
  of the tables asked for.
- **MCP**: `server/src/chat.rs` serves them itself on `/mcp` (JSON-RPC over HTTP, JSON answers, no SSE): a random token per
  run maps to `{ connection, db, schema }` and dies with the process; it is written to a private config file
  (`data/chat/mcp-*.json`, mode 600, deleted afterwards) rather than on the command line. `/mcp` is outside `/api`, so
  Vite never proxies it: only local processes reach it.
- **`run_query`** (opt-in): one statement starting with SELECT / WITH / VALUES / TABLE / SHOW / EXPLAIN / DESCRIBE
  (no `INTO OUTFILE`), run by the driver's `explore()` on a **fresh connection** (never the editor session), inside a
  read-only transaction (`BEGIN READ ONLY` / `START TRANSACTION READ ONLY`) that is rolled back, with a 30 s limit
  (`statement_timeout` / `max_statement_time` / `max_execution_time`); at most 1,000 rows, returned as TSV with values
  cut at 300 characters. It runs as the connection's user: a read-only database user is the strongest guarantee (a
  superuser could still call side-effecting functions from a SELECT).
- **Without it** (default), Claude never receives a row: the system prompt tells it to write the query and ask. In
  the panel, the paperclip puts the result on screen (`attachText`: SQL + up to 200 rows as TSV, or the error) into the
  message draft, where the user sees and edits exactly what is sent.
- **Conversation**: each message is prefixed with `[WebGrip] connection "…" (engine), database …, schema …`, so the
  context follows the UI. The `init` event gives the CLI's session id; the next message passes it back (`--resume`).
  The CLI runs in `data/chat/` (stable, so its sessions resume). The panel keeps the conversation per connection in
  `localStorage` (`chat.<id>`, last 60 messages).
- **Stream**: stdout lines are mapped (`to_events`) to `session`, `text` (deltas), `tool`, `tool_result`, `done { error? }`.
  Closing the request (Stop, changing connection) kills the process; a failure without a result gives `done` with the
  end of stderr (e.g. not logged in).
- **Rendering**: answers are Markdown (`marked`), sanitized by DOMPurify; code blocks get Copy, and SQL ones Insert
  (appended to the active editor tab), handled by delegation.

## Security

- **Access**: a single password (`WEBGRIP_PASSWORD`). `/api/login` compares it in constant time; on success it sets a `webgrip_session` cookie (`HttpOnly`, `SameSite=Strict`, `Path=/api`, 30 days) holding an expiry date signed with HMAC. No session is kept on the server: the cookie survives API restarts, and changing the password or the secret invalidates every cookie. Failures are slowed down (500 ms) and limited to 10 per minute. The cookie has no `Secure` attribute: the tailnet is plain HTTP (encrypted by WireGuard).
- **Saved connections**: `data/connections.json` (mode `600`) is encrypted with AES-256-GCM, with a key derived from `WEBGRIP_SECRET` by scrypt (fresh salt and IV on each write). An unreadable file (wrong secret, altered file) stops the startup instead of being overwritten. Passwords are never sent to the browser.
- **Front end**: any `401` answer (`onUnauthorized` in `api.ts`) shows `LoginDialog`; once logged in, the app reloads the connections.
