# WebGrip

A mini web DataGrip: a Rust API (axum, a small PostgreSQL wire client, `mysql_async`) + Vue 3 / Vuetify, no store.
Runs as a web app (behind Vite) or as a desktop app (Tauri).

- Access protected by a password (`WEBGRIP_PASSWORD`), session kept for 30 days by a cookie
- PostgreSQL and MariaDB/MySQL connections, saved encrypted (AES-256-GCM, key `WEBGRIP_SECRET`) in `data/connections.json`
- Tree databases → schemas (Postgres) → tables/views → columns, filter, double-click on a table = `SELECT * … LIMIT n`
- Monaco editor (VS Code's) with a real SQL parser: context-aware completion (tables of every schema, typed columns, aliases, subqueries, CTEs, keywords, functions), syntax errors underlined, formatting (Ctrl+Alt+F)
  - **Ctrl+Enter**: selection, else the statement under the cursor
  - **Ctrl+Shift+Enter**: the whole script
- Several editor tabs per connection ("Console N"): double-click to rename, middle click or × to close; each keeps its text, undo history, position and results
- One result tab per statement; stops at the first error (the cursor is placed on the error when Postgres gives its position)
- **Explain** (Alt+E) / **Analyze** (Alt+Shift+E), also in the editor's context menu: plan of the statement under the cursor, shown as a tree with each node's share of the time (or cost), actual vs estimated rows (misestimates flagged), loops and details; a Plan / Raw toggle shows the engine's output instead (the choice is remembered). Analyze runs the statement inside a transaction (or a savepoint, in an open transaction) rolled back afterwards, so an `UPDATE`/`DELETE` changes nothing (except non-transactional MySQL tables and sequences). A hand-written `EXPLAIN (FORMAT JSON)` / `EXPLAIN FORMAT=JSON` gets the same view
- Grid: virtualized (20,000 rows stay fluid), sort by column, distinct NULLs, double-click on a cell = full value (indented JSON), TSV copy, copy button on the hovered cell
- Beyond the row limit: **Load more** (one more page) or **Load all** (up to 100,000 more rows) for read-only queries
- Quick filter on the loaded rows, columns hidden or shown from the **Columns** menu (kept when the same query runs again)
- Columns: drag a header's edge to resize, double-click it to fit the content (up to 800 px)
- Cell editing when the rows come from one table with its primary key in the result: double-click to edit (Shift+double-click: full editor, NULL), changes stay pending until **Save**, which runs the `UPDATE`s in one transaction (inside yours if one is open)
- One dedicated session per database for the editor (`BEGIN`/`SET`/temporary tables persist between runs); Cancel button (`pg_cancel_backend` / `KILL QUERY`)
- **Export / import** (right click on a database, or a Postgres schema, in the tree), with the engine's own tools run on
  the server: `pg_dump` / `pg_restore` / `psql`, `mariadb-dump` (or `mysqldump`) / `mariadb` (or `mysql`), `sqlite3`.
  Export options: structure and data, structure only (DDL) or data only; Postgres: SQL script or custom archive, COPY or
  INSERT, `--clean`, `--create`, `--no-owner`, `--no-privileges`; MariaDB/MySQL: DROP TABLE, CREATE DATABASE, routines,
  events, triggers, INSERT forms, consistent snapshot. Import: an SQL script, or a Postgres custom archive (detected),
  in one transaction or not, stopping at the first error or not. The tools must be installed on the server (`pg_dump`
  must be at least the server's version); `WEBGRIP_TOOLS_DIR` points to their folder when they are not found
- Row limit (100 to 20,000): extra rows are never loaded (cursor on Postgres, streaming on MariaDB)
- **Chat with Claude** (optional, `WEBGRIP_CHAT=1`): a right-hand panel backed by the Claude Code CLI installed and logged in
  on the server (no API key: it uses that account). Claude has no shell or file access, only the selected connection's
  structure (databases, tables, columns, keys, indexes). By default it never sees a row: it writes the queries, you run them,
  and the paperclip attaches the result on screen to your message, where you can read and edit it before sending.
  With `WEBGRIP_CHAT_RUN_QUERY=1` it may also run read-only queries itself. SQL blocks in its answers have **Insert**
  (append to the editor) and **Copy**; the conversation is kept per connection

## Run

```bash
cp .env.example .env             # then set WEBGRIP_PASSWORD and WEBGRIP_SECRET (openssl rand -base64 32)
npm install
npm run dev                      # Vite (hot reload) + the API (cargo run: restart it after a server change)
npm run build && npm start       # release build of the API + vite preview of the SPA, port 5180
```

Needs Node (the front end's tooling) and Rust (https://rustup.rs) for the API. Export / import need the database's
client tools on the server (`postgresql-client`, `mariadb-client` or `mysql-client`, `sqlite3`).

## Desktop app

The same app as a native window (Tauri v2: the system's webview, no bundled Chromium), with no password and
nothing else to install on the target machine: the API runs inside the app.

```bash
# once: Rust (https://rustup.rs) and, on Debian/Ubuntu, the WebKitGTK headers
sudo apt install libwebkit2gtk-4.1-dev build-essential libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev

npm run desktop:dev              # builds the SPA, then opens the app
npm run desktop:build            # installers in target/release/bundle/ (.deb, .rpm, AppImage / .dmg / .msi)
```

Packages are built for the platform you build on (a macOS or Windows machine for those). Connections are kept in
the app's data folder; the chat turns on by itself when the `claude` CLI is installed. See ARCHITECTURE.md.

Releases: set `version` in `src-tauri/tauri.conf.json`, then push a matching tag (`git tag v0.2.0 && git push origin
v0.2.0`). The Release workflow builds the .deb, .rpm and AppImage (Ubuntu 22.04) and a universal .dmg (macOS, not
notarized) and attaches them to a draft GitHub release, to publish by hand.

## Check

```bash
npm run typecheck                # vue-tsc (SPA) + tsc (shared code, configs)
npm run lint                     # oxlint + clippy
npm run format                   # oxfmt + rustfmt (format:check to only check)
npm test                         # Vitest + cargo test (test:watch: Vitest only)
npm run check                    # all of the above
```

The drivers' tests need scratch databases (they create tables), else they are skipped:
`WEBGRIP_TEST_PG=host:port:user:password:db WEBGRIP_TEST_MYSQL=host:port:user:password:db cargo test --test databases`
(several MySQL/MariaDB servers: separated by spaces).

Everything goes through Vite's port (5180): it serves the front end and proxies `/api` to the backend,
which only listens on `127.0.0.1:3070` (never exposed).

Variables (environment or `.env`, ignored by git): `WEBGRIP_PASSWORD` (access password), `WEBGRIP_SECRET` (encryption key
of the connections and the cookies, at least 16 characters: losing it means losing the saved connections),
`WEB_PORT` (Vite's port, 5180), `PORT` (internal API port, 3070), `WEBGRIP_DATA` (path of the connections file),
`WEBGRIP_CHAT` (1: chat panel, needs `claude` installed and logged in for the user running the API),
`WEBGRIP_CHAT_RUN_QUERY` (1: Claude may run read-only queries and read their rows; off by default),
`WEBGRIP_CLAUDE_BIN` (the CLI's path, default `claude` from `PATH`), `WEBGRIP_CHAT_MODEL` (e.g. `sonnet`; default: the CLI's).
An old plain-text connections file is encrypted at the first start. Changing `WEBGRIP_PASSWORD` logs every session out.
