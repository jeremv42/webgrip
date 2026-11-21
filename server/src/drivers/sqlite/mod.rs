// SQLite: one database file (the connection's `database`), no schemas. A session (the SQL editor's, one at a time) and a
// connection for the metadata; both run on blocking threads, the file being read and written synchronously.

use crate::drivers::edit::{check_updated, edit_target_of, update_of, ColumnSource, SourceTable};
use crate::drivers::{ms_since, statement_json, Busy, Db, Driver, EXPLORE_TIMEOUT_MS};
use crate::error::{Error, Result};
use crate::sql::is_pageable;
use crate::types::*;
use async_trait::async_trait;
use regex::Regex;
use rusqlite::types::{Value as SqlValue, ValueRef};
use rusqlite::{params_from_iter, Connection, InterruptHandle, OpenFlags};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, LazyLock, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, OnceCell};

// Integers beyond this are text in the results (as the other engines give big integers), JavaScript cannot hold them
const MAX_SAFE_INT: i64 = (1 << 53) - 1;
static EXPLAIN_STATEMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^\s*(explain|analyze)\b").unwrap());

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        let mut err = Error::new(e.to_string());
        match &e {
            rusqlite::Error::SqliteFailure(f, _) => err.code = Some(f.extended_code.to_string()),
            // a syntax error of the statement itself
            rusqlite::Error::SqlInputError { error, .. } => err.code = Some(error.extended_code.to_string()),
            _ => {}
        }
        err
    }
}

// Opens an existing file (never creates one: a mistyped path is an error)
fn open(path: &str) -> Result<Connection> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    conn.busy_timeout(Duration::from_secs(5))?;
    Ok(conn)
}

// Runs blocking work, to its end even when the caller is gone
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f).await.unwrap_or_else(|e| Err(Error::new(format!("The operation failed: {e}"))))
}

fn lock(c: &StdMutex<Connection>) -> std::sync::MutexGuard<'_, Connection> {
    c.lock().unwrap_or_else(|e| e.into_inner())
}

fn ident(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

// A value read from a row, as the grid shows it (the same shapes as the other engines)
fn cell(v: ValueRef<'_>) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) if i.abs() <= MAX_SAFE_INT => Value::from(i),
        ValueRef::Integer(i) => Value::String(i.to_string()),
        ValueRef::Real(f) => serde_json::Number::from_f64(f).map_or_else(|| Value::String(f.to_string()), Value::Number),
        ValueRef::Text(t) => Value::String(String::from_utf8_lossy(t).into_owned()),
        ValueRef::Blob(b) => Value::String(format!("0x{}", b.iter().map(|x| format!("{x:02x}")).collect::<String>())),
    }
}

// A value written by an UPDATE
fn to_sql(v: &Value) -> SqlValue {
    match v {
        Value::Null => SqlValue::Null,
        Value::Bool(b) => SqlValue::Integer(i64::from(*b)),
        Value::Number(n) => match n.as_i64() {
            Some(i) => SqlValue::Integer(i),
            None => SqlValue::Real(n.as_f64().unwrap_or(0.0)),
        },
        Value::String(s) => SqlValue::Text(s.clone()),
        v => SqlValue::Text(v.to_string()),
    }
}

enum Exec {
    Rows { columns: Vec<ResultColumn>, rows: Vec<Vec<Value>>, truncated: bool, sources: Vec<Option<ColumnSource>> },
    Command { command: String, affected: u64 },
}

// Runs one statement, keeping the rows from `offset` (at most `max_rows`); reads one row more to know if it is truncated
fn exec(conn: &Connection, sql: &str, max_rows: usize, offset: usize) -> Result<Exec> {
    let mut stmt = conn.prepare(sql)?;
    if stmt.column_count() == 0 {
        let before = conn.total_changes();
        stmt.execute([])?;
        let command = crate::js::trim(sql).split(crate::js::is_space).next().unwrap_or("").to_uppercase();
        return Ok(Exec::Command { command, affected: conn.total_changes() - before });
    }
    let columns: Vec<ResultColumn> =
        stmt.columns().map(|c| ResultColumn { name: c.name().to_string(), kind: c.decl_type().unwrap_or("").to_uppercase() }).collect();
    let sources: Vec<Option<ColumnSource>> = stmt
        .columns_with_metadata()
        .map(|m| match (m.table_name(), m.origin_name()) {
            (Some(table), Some(column)) => Some(ColumnSource { table: table.to_string(), column: column.to_string() }),
            _ => None,
        })
        .collect();
    let mut rows = stmt.query([])?;
    let mut kept = Vec::new();
    let mut seen = 0usize;
    while let Some(row) = rows.next()? {
        if seen >= offset && kept.len() < max_rows {
            kept.push((0..columns.len()).map(|i| row.get_ref(i).map(cell)).collect::<rusqlite::Result<Vec<_>>>()?);
        }
        seen += 1;
        if seen > offset + max_rows {
            break;
        }
    }
    Ok(Exec::Rows { columns, rows: kept, truncated: seen > offset + max_rows, sources })
}

// The plan of an EXPLAIN QUERY PLAN result (id, parent, notused, detail): a tree under a QUERY PLAN root
fn plan_of(columns: &[ResultColumn], rows: &[Vec<Value>]) -> Option<Plan> {
    let explained = columns.len() == 4 && columns[0].name == "id" && columns[1].name == "parent" && columns[3].name == "detail";
    if !explained {
        return None;
    }
    let mut parents: HashMap<i64, Vec<(i64, PlanNode)>> = HashMap::new();
    for r in rows {
        let id = r[0].as_i64().unwrap_or(0);
        let parent = r[1].as_i64().unwrap_or(0);
        let node = PlanNode { title: r[3].as_str().unwrap_or("").to_string(), ..Default::default() };
        parents.entry(parent).or_default().push((id, node));
    }
    fn build(id: i64, parents: &mut HashMap<i64, Vec<(i64, PlanNode)>>) -> Vec<PlanNode> {
        let Some(kids) = parents.remove(&id) else { return vec![] };
        kids.into_iter()
            .map(|(kid, mut node)| {
                node.children = build(kid, parents);
                node
            })
            .collect()
    }
    let root = PlanNode { title: "QUERY PLAN".into(), children: build(0, &mut parents), ..Default::default() };
    Some(Plan { analyze: false, root, summary: vec![], total: 0.0 })
}

// The table of a result's rows can be updated in (its primary key in the result, its columns shown once)
fn edit_target(conn: &Connection, sources: &[Option<ColumnSource>]) -> Option<EditTarget> {
    let mut names: Vec<String> = sources.iter().flatten().map(|s| s.table.clone()).collect();
    names.sort();
    names.dedup();
    let mut tables = Vec::new();
    for name in names {
        let mut stmt = conn.prepare("select name, pk, hidden from pragma_table_xinfo(?1) order by cid").ok()?;
        let cols: Vec<(String, i64, i64)> =
            stmt.query_map([&name], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).ok()?.collect::<rusqlite::Result<_>>().ok()?;
        let mut key: Vec<(i64, String)> = cols.iter().filter(|c| c.1 > 0).map(|c| (c.1, c.0.clone())).collect();
        key.sort();
        let readonly = cols.iter().filter(|c| c.2 == 2 || c.2 == 3).map(|c| c.0.clone()).collect(); // generated columns
        tables.push((name.clone(), SourceTable { schema: "main".into(), name, key: key.into_iter().map(|k| k.1).collect(), readonly }));
    }
    edit_target_of(sources, &tables)
}

// Runs one statement of the editor: the rows (or the command's count), its plan for EXPLAIN QUERY PLAN, and whether
// it failed (the statements after it are then skipped)
fn run_one(conn: &Connection, st: &Statement, max_rows: usize, explain: Option<ExplainMode>) -> (Map<String, Value>, bool) {
    let mut out = statement_json(st);
    let t0 = Instant::now();
    let prefix = match explain {
        None => "",
        Some(_) if EXPLAIN_STATEMENT.is_match(&st.sql) => "",
        Some(ExplainMode::Plan) => "EXPLAIN QUERY PLAN ",
        Some(ExplainMode::Analyze) => "",
    };
    let result: Result<Exec> = if explain == Some(ExplainMode::Analyze) && prefix.is_empty() {
        Err(Error::new("EXPLAIN ANALYZE is not available with SQLite: use EXPLAIN"))
    } else {
        exec(conn, &format!("{prefix}{}", st.sql), max_rows, 0)
    };
    let failed = result.is_err();
    match result {
        Ok(Exec::Rows { columns, rows, truncated, sources }) => {
            let plan = plan_of(&columns, &rows);
            let editable = if plan.is_none() { edit_target(conn, &sources) } else { None };
            out.insert("kind".into(), "rows".into());
            out.insert("columns".into(), json!(columns));
            out.insert("rows".into(), json!(rows));
            out.insert("truncated".into(), truncated.into());
            out.insert("ms".into(), json!(ms_since(t0)));
            out.insert("notices".into(), json!([]));
            if let Some(p) = plan {
                out.insert("plan".into(), json!(p));
            }
            if let Some(e) = editable {
                out.insert("editable".into(), json!(e));
            }
        }
        Ok(Exec::Command { command, affected }) => {
            out.insert("kind".into(), "command".into());
            out.insert("command".into(), command.into());
            out.insert("affected".into(), affected.into());
            out.insert("info".into(), "".into());
            out.insert("ms".into(), json!(ms_since(t0)));
            out.insert("notices".into(), json!([]));
        }
        Err(e) => {
            let mut error = Map::new();
            error.insert("message".into(), e.message.into());
            if let Some(code) = e.code {
                error.insert("code".into(), code.into());
            }
            out.insert("kind".into(), "error".into());
            out.insert("ms".into(), json!(ms_since(t0)));
            out.insert("error".into(), Value::Object(error));
        }
    }
    if !prefix.is_empty() {
        out.insert("explain".into(), json!(explain));
    }
    (out, failed)
}

// The editor's session: one statement at a time, cancelled through its interrupt handle
struct Session {
    conn: Arc<StdMutex<Connection>>,
    busy: AtomicBool,
    interrupt: InterruptHandle,
}

pub struct SqliteDriver {
    cfg: DriverConfig,
    meta: OnceCell<Arc<StdMutex<Connection>>>,
    session: Mutex<Option<Arc<Session>>>,
}

impl SqliteDriver {
    pub fn new(cfg: DriverConfig) -> Self {
        SqliteDriver { cfg, meta: OnceCell::new(), session: Mutex::new(None) }
    }

    fn path(&self) -> Result<String> {
        self.cfg.database.clone().filter(|d| !d.is_empty()).ok_or_else(|| Error::new("Choose the SQLite database file"))
    }

    async fn meta(&self) -> Result<Arc<StdMutex<Connection>>> {
        let path = self.path()?;
        self.meta.get_or_try_init(|| async move { blocking(move || Ok(Arc::new(StdMutex::new(open(&path)?)))).await }).await.cloned()
    }

    // A metadata query, on the metadata connection
    async fn q<T: Send + 'static>(&self, f: impl FnOnce(&Connection) -> Result<T> + Send + 'static) -> Result<T> {
        let c = self.meta().await?;
        blocking(move || f(&lock(&c))).await
    }

    async fn session(&self) -> Result<Arc<Session>> {
        let mut guard = self.session.lock().await;
        if let Some(s) = guard.as_ref() {
            return Ok(s.clone());
        }
        let path = self.path()?;
        let conn = blocking(move || open(&path)).await?;
        let s =
            Arc::new(Session { interrupt: conn.get_interrupt_handle(), conn: Arc::new(StdMutex::new(conn)), busy: AtomicBool::new(false) });
        *guard = Some(s.clone());
        Ok(s)
    }

    // Structure of the tables and views: column rows, primary key, foreign keys and indexes
    fn columns_of(conn: &Connection, table: &str) -> Result<Vec<DescribedColumn>> {
        let mut stmt = conn.prepare("select name, type, \"notnull\", dflt_value, pk from pragma_table_info(?1) order by cid")?;
        let rows = stmt.query_map([table], |r| {
            Ok(DescribedColumn {
                name: r.get(0)?,
                kind: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                notnull: r.get::<_, i64>(2)? != 0,
                default: r.get(3)?,
                pk: r.get::<_, i64>(4)? > 0,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn tables_of(conn: &Connection) -> Result<Vec<(String, TableKind)>> {
        let mut stmt = conn.prepare(
            "select name, type from sqlite_master where type in ('table', 'view') and substr(name, 1, 7) <> 'sqlite_' order by name",
        )?;
        let rows = stmt.query_map([], |r| {
            let kind = if r.get::<_, String>(1)? == "view" { TableKind::View } else { TableKind::Table };
            Ok((r.get::<_, String>(0)?, kind))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[async_trait]
impl Driver for SqliteDriver {
    fn dialect(&self) -> Dialect {
        Dialect::Sqlite
    }

    fn has_schemas(&self) -> bool {
        false
    }

    async fn test(&self) -> Result<String> {
        self.q(|c| Ok(c.query_row("select sqlite_version()", [], |r| r.get::<_, String>(0))?)).await.map(|v| format!("SQLite {v}"))
    }

    async fn databases(&self) -> Result<Vec<String>> {
        let path = self.path()?;
        Ok(vec![std::path::Path::new(&path).file_name().map_or(path.clone(), |n| n.to_string_lossy().into_owned())])
    }

    async fn schemas(&self, _db: Db<'_>) -> Result<Vec<String>> {
        Ok(vec![])
    }

    async fn tables(&self, _db: Db<'_>, _schema: Db<'_>) -> Result<Vec<TableInfo>> {
        let tables = self.q(Self::tables_of).await?;
        Ok(tables.into_iter().map(|(name, kind)| TableInfo { name, kind }).collect())
    }

    async fn columns(&self, _db: Db<'_>, _schema: Db<'_>, table: &str) -> Result<Vec<ColumnInfo>> {
        let table = table.to_string();
        let cols = self.q(move |c| Self::columns_of(c, &table)).await?;
        Ok(cols.into_iter().map(|c| ColumnInfo { name: c.name, kind: c.kind, notnull: c.notnull, pk: c.pk }).collect())
    }

    async fn completion(&self, _db: Db<'_>, _schema: Db<'_>) -> Result<CompletionInfo> {
        let tables = self
            .q(|c| {
                let mut out = Vec::new();
                for (name, kind) in Self::tables_of(c)? {
                    let columns = Self::columns_of(c, &name)?
                        .into_iter()
                        .map(|col| CompletionColumn { name: col.name, kind: col.kind, pk: col.pk })
                        .collect();
                    out.push(CompletionTable { schema: "main".into(), name, kind, columns });
                }
                Ok(out)
            })
            .await?;
        Ok(CompletionInfo { current: None, schemas: vec![], tables, functions: vec![] })
    }

    async fn describe(&self, _db: Db<'_>, _schema: Db<'_>) -> Result<SchemaDescription> {
        let path = self.path()?;
        let database = std::path::Path::new(&path).file_name().map_or(path.clone(), |n| n.to_string_lossy().into_owned());
        let (version, tables) = self
            .q(|c| {
                let version: String = c.query_row("select sqlite_version()", [], |r| r.get(0))?;
                let mut tables = Vec::new();
                for (name, kind) in Self::tables_of(c)? {
                    let columns = Self::columns_of(c, &name)?;
                    let foreign_keys = {
                        let mut stmt = c.prepare("select id, \"from\", \"table\", \"to\" from pragma_foreign_key_list(?1)")?;
                        let rows = stmt.query_map([&name], |r| {
                            let from: String = r.get(1)?;
                            let to: Option<String> = r.get(3)?;
                            Ok(ForeignKey {
                                name: format!("{name}_{from}"),
                                def: format!("FOREIGN KEY ({from}) REFERENCES {}({})", r.get::<_, String>(2)?, to.unwrap_or_default()),
                            })
                        })?;
                        rows.collect::<rusqlite::Result<Vec<_>>>()?
                    };
                    let indexes = {
                        let mut stmt = c.prepare("select name, \"unique\", origin from pragma_index_list(?1)")?;
                        let listed: Vec<(String, bool)> = stmt
                            .query_map([&name], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? != 0, r.get::<_, String>(2)?)))?
                            .collect::<rusqlite::Result<Vec<_>>>()?
                            .into_iter()
                            .filter(|(_, _, origin)| origin == "c")
                            .map(|(n, u, _)| (n, u))
                            .collect();
                        let mut out = Vec::new();
                        for (index, unique) in listed {
                            let mut cols = c.prepare("select name from pragma_index_info(?1) order by seqno")?;
                            let names: Vec<String> = cols.query_map([&index], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
                            out.push(IndexInfo { name: index, unique, def: format!("({})", names.join(", ")) });
                        }
                        out
                    };
                    tables.push(DescribedTable {
                        name,
                        kind: if kind == TableKind::View { "view" } else { "table" }.into(),
                        rows: None,
                        comment: None,
                        columns,
                        foreign_keys,
                        indexes,
                    });
                }
                Ok((version, tables))
            })
            .await?;
        Ok(SchemaDescription { engine: "SQLite".into(), version, database, schema: None, schemas: None, tables })
    }

    async fn run(
        &self,
        _db: Db<'_>,
        _schema: Db<'_>,
        statements: Vec<Statement>,
        max_rows: usize,
        explain: Option<ExplainMode>,
    ) -> Result<Vec<Value>> {
        let s = self.session().await?;
        let _busy = Busy::take(&s.busy)?;
        let conn = s.conn.clone();
        blocking(move || {
            let c = lock(&conn);
            let mut results = Vec::new();
            let mut failed = false;
            for st in &statements {
                if failed {
                    let mut m = statement_json(st);
                    m.insert("kind".into(), "skipped".into());
                    results.push(Value::Object(m));
                    continue;
                }
                let (r, err) = run_one(&c, st, max_rows, explain);
                failed = err;
                results.push(Value::Object(r));
            }
            Ok(results)
        })
        .await
    }

    async fn page(&self, _db: Db<'_>, _schema: Db<'_>, sql: &str, offset: usize, count: usize) -> Result<Value> {
        if !is_pageable(sql) {
            return Err(Error::new("Only a read-only query can fetch more rows"));
        }
        let s = self.session().await?;
        let _busy = Busy::take(&s.busy)?;
        let conn = s.conn.clone();
        let sql = sql.to_string();
        blocking(move || match exec(&lock(&conn), &sql, count, offset)? {
            Exec::Rows { rows, truncated, .. } => Ok(json!({ "rows": rows, "truncated": truncated })),
            Exec::Command { .. } => Err(Error::new("The statement returned no rows")),
        })
        .await
    }

    async fn save(&self, _db: Db<'_>, _schema: Db<'_>, target: &TableRef, changes: &[RowChange]) -> Result<usize> {
        let s = self.session().await?;
        let _busy = Busy::take(&s.busy)?;
        let conn = s.conn.clone();
        let table = ident(&target.table);
        let changes = changes.to_vec();
        blocking(move || {
            let c = lock(&conn);
            // a savepoint: the whole save commits or rolls back, inside the editor's own transaction when there is one
            c.execute_batch("savepoint webgrip_save")?;
            let applied: Result<()> = (|| {
                for change in &changes {
                    let (sql, values) = update_of(&table, change, ident, |_| "?".into())?;
                    let n = c.execute(&sql, params_from_iter(values.iter().map(to_sql)))?;
                    check_updated(change, n as u64)?;
                }
                Ok(())
            })();
            match applied {
                Ok(()) => {
                    c.execute_batch("release webgrip_save")?;
                    Ok(changes.len())
                }
                Err(e) => {
                    let _ = c.execute_batch("rollback to webgrip_save; release webgrip_save");
                    Err(e)
                }
            }
        })
        .await
    }

    async fn explore(&self, _db: Db<'_>, _schema: Db<'_>, sql: &str, max_rows: usize) -> Result<ExploreResult> {
        let path = self.path()?;
        let sql = sql.to_string();
        blocking(move || {
            // a read-only connection of its own, stopped at the time limit
            let mut conn = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            let deadline = Instant::now() + Duration::from_millis(EXPLORE_TIMEOUT_MS);
            conn.progress_handler(10_000, Some(move || Instant::now() > deadline))?;
            Ok(match exec(&conn, &sql, max_rows, 0)? {
                Exec::Rows { columns, rows, truncated, .. } => ExploreResult::Rows { columns, rows, truncated },
                Exec::Command { command, .. } => ExploreResult::Command { command },
            })
        })
        .await
    }

    async fn cancel(&self, _db: Db<'_>) -> Result<bool> {
        let s = self.session.lock().await.clone();
        let Some(s) = s.filter(|s| s.busy.load(std::sync::atomic::Ordering::SeqCst)) else { return Ok(false) };
        s.interrupt.interrupt();
        Ok(true)
    }

    async fn close(&self) {
        self.session.lock().await.take();
    }
}
