# TODO

## Security

- [x] Protect access with a simple password (even hard-coded): anyone who reaches port 5180 currently gets full SQL access
- [x] Encrypt `data/connections.json` with a secret read from a `.env` file (ignored by git)

## Editor and execution

- [x] Several editor tabs per connection
- [x] Saved editors
- [ ] Favorite queries / scripts saved on the server
- [ ] Show that a transaction is open (`BEGIN` without `COMMIT`), with Commit and Rollback buttons
- [x] One-click `EXPLAIN` / `EXPLAIN ANALYZE`, with a readable plan view
- [ ] Query parameters prompted at run time: `:param`, `$1` and `?`

## Results

- [ ] Export as TSV, JSON and `INSERT`, streamed (without loading the whole result in memory)
- [x] Pagination beyond the row limit, instead of truncating
- [x] Quick filter in the grid, column resizing and hiding
- [x] Cell editing (tables with a primary key): changes stay pending until a "Save" button is clicked, which generates and runs the `UPDATE`s
- [x] Virtualized grid, to display 20,000 rows without slowing down
- [x] Resizable columns with double-click to adapt to the content (with a max size)
- [x] Show a copy button on hover if the cell is big enough

## Tree and metadata

- [ ] Indexes, foreign keys, triggers, sequences and functions in the tree
- [ ] Show a table's DDL (`CREATE TABLE …`) from the tree, open a console with it
- [x] Right-click menu on a database / schema in the tree: export and import with pg_dump / pg_restore / psql (mysqldump / mysql, sqlite3), options in a modal
- [ ] Drop a database / schema from the right-click menu (confirmation modal)
- [ ] Automatically refresh the tree and the completion cache after DDL (`CREATE`, `ALTER`, `DROP`…)

## Engines and connections

- [x] Support three engines: SQLite, MySQL/MariaDB and PostgreSQL
- [x] Connections through an SSH tunnel: password, key file or SSH agent (host key pinned on first test)
- [x] SSL/TLS options in `ConnectionDialog`: off, on without certificate check, verify CA and host; client certificate

## Assistant

- [x] Chat with Claude through the server's Claude Code CLI (`WEBGRIP_CHAT`), structure-only tools, `run_query` opt-in (`WEBGRIP_CHAT_RUN_QUERY`), attach a result by hand
- [x] History of previous chat sessions: list, search, restore a session

## Settings

- [ ] Settings UI: enable/disable Claude assistant, model selection, theme (light/dark/auto)
- [ ] Settings storage: save to backend, persist across sessions
- [ ] Replace `.env` feature flags with settings values

## Engineering and maintenance

- [ ] Integration tests against real servers (PostgreSQL and MariaDB in Docker containers; SQLite as a file)
- [x] Translate everything into English (UI, docs, error messages)
- [ ] Track `dt-sql-parser` and `monaco-sql-languages` upstream: remove `patches/` and the Monaco aliases in `vite.config.ts` once fixed there
