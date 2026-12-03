// Export and import of a database (or of a PostgreSQL schema) with the engine's own command-line tools:
// pg_dump / pg_restore / psql, mysqldump / mysql (MariaDB's or MySQL's client), sqlite3. They run on the server with the
// connection's settings (password through the environment, TLS, SSH tunnel opened for the duration of the run).
//
// Export: POST /api/c/:id/export writes the dump to a private file (data/exports/), then GET /api/exports/:token sends
// it once (the file is deleted). Import: POST /api/c/:id/import streams the request body into the tool's input.

use crate::app::{ApiError, Shared};
use crate::error::Error;
use crate::js;
use crate::tunnel::Tunnel;
use crate::types::{ConnectionConfig, Dialect, TlsMode};
use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::Json;
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path as FsPath, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

// What a tool prints is kept up to this size (an import of a big script can print a line per statement)
const MAX_OUTPUT: usize = 64 * 1024;
// An export not downloaded within this time is deleted
const EXPORT_TTL: Duration = Duration::from_secs(15 * 60);

// The dumps waiting to be downloaded
pub struct Exports {
    dir: PathBuf,
    files: Mutex<HashMap<String, (PathBuf, String)>>,
}

impl Exports {
    // The folder is emptied: files left by a previous run are never downloaded
    pub fn new(dir: PathBuf) -> Self {
        let _ = std::fs::remove_dir_all(&dir);
        Exports { dir, files: Mutex::new(HashMap::new()) }
    }

    fn take(&self, token: &str) -> Option<(PathBuf, String)> {
        self.files.lock().unwrap().remove(token)
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Options

// A boolean option, from the JSON body (true) or the query string ("1", "true")
fn flag(v: &Value, k: &str) -> bool {
    match v.get(k) {
        Some(Value::String(s)) => matches!(s.as_str(), "1" | "true" | "on"),
        other => js::truthy(other),
    }
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Content {
    All,
    Schema,
    Data,
}

fn content_of(v: &Value) -> Content {
    match text(v, "content") {
        "schema" => Content::Schema,
        "data" => Content::Data,
        _ => Content::All,
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Finding the tools

fn exe(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

// WEBGRIP_TOOLS_DIR first, then PATH, then the usual install folders (an app started from the desktop often lacks the
// shell's PATH). For PostgreSQL, Debian's versioned folders newest first: pg_dump refuses a newer server.
fn search_dirs(dialect: Dialect) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = vec![];
    if let Some(d) = std::env::var_os("WEBGRIP_TOOLS_DIR").filter(|d| !d.is_empty()) {
        dirs.extend(std::env::split_paths(&d));
    }
    if let Some(p) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&p));
    }
    match dialect {
        Dialect::Postgres => {
            let mut versions: Vec<(u32, PathBuf)> = std::fs::read_dir("/usr/lib/postgresql")
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|e| Some((e.file_name().to_str()?.parse().ok()?, e.path().join("bin"))))
                .collect();
            versions.sort_by_key(|a| std::cmp::Reverse(a.0));
            dirs.extend(versions.into_iter().map(|(_, d)| d));
            dirs.extend(
                ["/opt/homebrew/opt/libpq/bin", "/usr/local/opt/libpq/bin", "/Applications/Postgres.app/Contents/Versions/latest/bin"]
                    .map(PathBuf::from),
            );
        }
        Dialect::Mariadb => dirs.extend(["/opt/homebrew/opt/mysql-client/bin", "/usr/local/opt/mysql-client/bin"].map(PathBuf::from)),
        Dialect::Sqlite => dirs.extend(["/opt/homebrew/opt/sqlite/bin", "/usr/local/opt/sqlite/bin"].map(PathBuf::from)),
    }
    dirs.extend(["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from));
    dirs
}

// The first of `names` found in a folder, folder by folder
fn find_tool(dialect: Dialect, names: &[&str]) -> Result<PathBuf, Error> {
    for dir in search_dirs(dialect) {
        for name in names {
            let f = dir.join(exe(name));
            if crate::desktop::is_executable(&f) {
                return Ok(f);
            }
        }
    }
    let install = match dialect {
        Dialect::Postgres => "the PostgreSQL client tools (postgresql-client, libpq)",
        Dialect::Mariadb => "the MariaDB or MySQL client (mariadb-client, mysql-client)",
        Dialect::Sqlite => "the sqlite3 command-line shell",
    };
    Err(Error::new(format!("{} was not found on the server: install {install}, or set WEBGRIP_TOOLS_DIR to its folder", names.join(" / "))))
}

// MySQL's (Oracle) client takes other TLS options than MariaDB's
async fn is_mariadb_client(bin: &FsPath) -> bool {
    let out = Command::new(bin).arg("--version").output().await;
    out.map(|o| String::from_utf8_lossy(&o.stdout).contains("MariaDB")).unwrap_or(true)
}

// ---------------------------------------------------------------------------------------------------------------------
// Where the tools connect

// The server, or the local end of an SSH tunnel kept open while the tool runs
struct Endpoint {
    host: String,
    // the address actually dialled when it differs from `host` (tunnel)
    addr: Option<String>,
    port: u16,
    _tunnel: Option<Tunnel>,
}

async fn endpoint(c: &ConnectionConfig, default_port: u16) -> Result<Endpoint, Error> {
    let host = if c.host.is_empty() { "localhost".to_string() } else { c.host.clone() };
    let port = c.port.filter(|p| *p > 0 && *p < 65536).map_or(default_port, |p| p as u16);
    match &c.ssh {
        None => Ok(Endpoint { host, addr: None, port, _tunnel: None }),
        Some(ssh) => {
            let t = Tunnel::open(ssh, &host, port).await?;
            Ok(Endpoint { host, addr: Some("127.0.0.1".into()), port: t.port, _tunnel: Some(t) })
        }
    }
}

// A libpq connection string value
fn conninfo_value(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

// A PostgreSQL tool connected to `db`: everything but the database name goes through the environment (the password
// never shows on a command line). With a tunnel, `PGHOSTADDR` dials it while TLS still checks the real host name.
fn pg_command(bin: &FsPath, c: &ConnectionConfig, e: &Endpoint) -> Command {
    let mut cmd = Command::new(bin);
    for k in ["PGSERVICE", "PGSERVICEFILE", "PGOPTIONS", "PGDATABASE", "PGHOSTADDR", "PGPASSFILE"] {
        cmd.env_remove(k);
    }
    cmd.env("PGHOST", &e.host).env("PGPORT", e.port.to_string()).env("PGCONNECT_TIMEOUT", "10").env("PGAPPNAME", "webgrip");
    if let Some(addr) = &e.addr {
        cmd.env("PGHOSTADDR", addr);
    }
    if !c.user.is_empty() {
        cmd.env("PGUSER", &c.user);
    }
    if c.password.is_empty() {
        cmd.env_remove("PGPASSWORD");
    } else {
        cmd.env("PGPASSWORD", &c.password);
    }
    let tls = &c.tls;
    cmd.env(
        "PGSSLMODE",
        match tls.mode {
            TlsMode::Off => "disable",
            TlsMode::Require => "require",
            TlsMode::VerifyFull => "verify-full",
        },
    );
    if tls.mode == TlsMode::VerifyFull {
        cmd.env("PGSSLROOTCERT", if tls.ca_file.is_empty() { "system" } else { &tls.ca_file });
    }
    if tls.mode != TlsMode::Off && !tls.cert_file.is_empty() {
        cmd.env("PGSSLCERT", &tls.cert_file).env("PGSSLKEY", &tls.key_file);
    }
    cmd
}

// A MariaDB / MySQL tool: options files ignored (--no-defaults must come first), password through MYSQL_PWD
async fn my_command(bin: &FsPath, c: &ConnectionConfig, e: &Endpoint) -> Command {
    let mariadb = is_mariadb_client(bin).await;
    let mut cmd = Command::new(bin);
    cmd.arg("--no-defaults")
        .arg(format!("--host={}", e.addr.as_deref().unwrap_or(&e.host)))
        .arg(format!("--port={}", e.port))
        .arg("--protocol=TCP")
        .arg("--default-character-set=utf8mb4");
    if !c.user.is_empty() {
        cmd.arg(format!("--user={}", c.user));
    }
    if c.password.is_empty() {
        cmd.env_remove("MYSQL_PWD");
    } else {
        cmd.env("MYSQL_PWD", &c.password);
    }
    let tls = &c.tls;
    match (tls.mode, mariadb) {
        (TlsMode::Off, true) => cmd.arg("--skip-ssl"),
        (TlsMode::Off, false) => cmd.arg("--ssl-mode=DISABLED"),
        (TlsMode::Require, true) => cmd.arg("--ssl").arg("--skip-ssl-verify-server-cert"),
        (TlsMode::Require, false) => cmd.arg("--ssl-mode=REQUIRED"),
        (TlsMode::VerifyFull, true) => cmd.arg("--ssl").arg("--ssl-verify-server-cert"),
        (TlsMode::VerifyFull, false) => cmd.arg("--ssl-mode=VERIFY_IDENTITY"),
    };
    if tls.mode == TlsMode::VerifyFull && !tls.ca_file.is_empty() {
        cmd.arg(format!("--ssl-ca={}", tls.ca_file));
    }
    if tls.mode != TlsMode::Off && !tls.cert_file.is_empty() {
        cmd.arg(format!("--ssl-cert={}", tls.cert_file)).arg(format!("--ssl-key={}", tls.key_file));
    }
    cmd
}

fn sqlite_file(c: &ConnectionConfig) -> Result<&str, Error> {
    Some(c.database.as_str()).filter(|d| !d.is_empty()).ok_or_else(|| Error::new("Choose the SQLite database file"))
}

// ---------------------------------------------------------------------------------------------------------------------
// Running a tool

// Reads a stream to its end, keeping its first MAX_OUTPUT bytes
async fn capped(mut r: impl AsyncRead + Unpin) -> String {
    let (mut kept, mut skipped, mut buf) = (Vec::new(), 0usize, vec![0u8; 16 * 1024]);
    while let Ok(n) = r.read(&mut buf).await {
        if n == 0 {
            break;
        }
        let room = MAX_OUTPUT.saturating_sub(kept.len()).min(n);
        kept.extend_from_slice(&buf[..room]);
        skipped += n - room;
    }
    let mut s = String::from_utf8_lossy(&kept).into_owned();
    if skipped > 0 {
        s.push_str(&format!("\n… ({skipped} more bytes)"));
    }
    s
}

// What a run printed (stdout, then stderr) and whether it succeeded
struct Outcome {
    ok: bool,
    output: String,
}

fn tool_name(cmd: &Command) -> String {
    FsPath::new(cmd.as_std().get_program()).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn spawn(cmd: &mut Command) -> Result<tokio::process::Child, Error> {
    cmd.kill_on_drop(true).stderr(Stdio::piped());
    cmd.spawn().map_err(|e| Error::new(format!("Cannot run {}: {e}", tool_name(cmd))))
}

fn outcome(status: std::process::ExitStatus, stdout: String, stderr: String, name: &str) -> Outcome {
    let mut output = [stdout.trim_end(), stderr.trim_end()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n");
    if !status.success() && output.is_empty() {
        output = format!("{name} failed ({status})");
    }
    Outcome { ok: status.success(), output }
}

// Runs a tool whose output is the dump, written to `out`
async fn run_to_file(mut cmd: Command, out: std::fs::File) -> Result<Outcome, Error> {
    let name = tool_name(&cmd);
    cmd.stdin(Stdio::null()).stdout(out);
    let mut child = spawn(&mut cmd)?;
    let stderr = capped(child.stderr.take().unwrap()).await;
    let status = child.wait().await?;
    Ok(outcome(status, String::new(), stderr, &name))
}

// Runs a tool that reads `input` (the uploaded file). If the upload breaks off, the tool is killed before its input is
// closed: it never takes a truncated file as a whole one.
async fn run_with_input(mut cmd: Command, input: Body) -> Result<Outcome, Error> {
    let name = tool_name(&cmd);
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = spawn(&mut cmd)?;
    let mut stdin = child.stdin.take().unwrap();
    let feed = async move {
        let mut stream = input.into_data_stream();
        while let Some(chunk) = stream.next().await {
            match chunk {
                // the tool stopped reading (it failed): its exit status tells
                Ok(c) => {
                    if stdin.write_all(&c).await.is_err() {
                        return Ok(());
                    }
                }
                Err(e) => return Err((e, stdin)),
            }
        }
        Ok(())
    };
    let (fed, stdout, stderr) = tokio::join!(feed, capped(child.stdout.take().unwrap()), capped(child.stderr.take().unwrap()));
    if let Err((e, stdin)) = fed {
        let _ = child.kill().await;
        drop(stdin);
        return Err(Error::new(format!("The upload failed: {e}")));
    }
    let status = child.wait().await?;
    Ok(outcome(status, stdout, stderr, &name))
}

// pg_dump refuses a server newer than itself: say how to fix it
fn with_hint(output: String) -> String {
    if output.contains("server version mismatch") {
        return format!(
            "{output}\n\nInstall the PostgreSQL client tools of the server's version (or newer) on the WebGrip server, or set \
             WEBGRIP_TOOLS_DIR to their folder."
        );
    }
    output
}

// ---------------------------------------------------------------------------------------------------------------------
// Export

// The command that writes the dump of `db` (`schema`: only that schema, PostgreSQL) to its standard output
async fn export_command(c: &ConnectionConfig, db: &str, schema: Option<&str>, o: &Value, e: &Endpoint) -> Result<Command, Error> {
    let content = content_of(o);
    match c.kind {
        Dialect::Postgres => {
            let mut cmd = pg_command(&find_tool(Dialect::Postgres, &["pg_dump"])?, c, e);
            cmd.arg("--no-password");
            let custom = text(o, "format") == "custom";
            cmd.arg(if custom { "--format=custom" } else { "--format=plain" });
            match content {
                Content::Schema => cmd.arg("--schema-only"),
                Content::Data => cmd.arg("--data-only"),
                Content::All => &mut cmd,
            };
            if let Some(s) = schema {
                // a pattern: double quotes match the name exactly
                cmd.arg(format!("--schema=\"{}\"", s.replace('"', "\"\"")));
            }
            if content != Content::Data && flag(o, "clean") {
                cmd.arg("--clean").arg("--if-exists");
            }
            if schema.is_none() && content != Content::Data && flag(o, "create") {
                cmd.arg("--create");
            }
            if flag(o, "noOwner") {
                cmd.arg("--no-owner");
            }
            if flag(o, "noPrivileges") {
                cmd.arg("--no-privileges");
            }
            if content != Content::Schema {
                match text(o, "inserts") {
                    "insert" => cmd.arg("--inserts"),
                    "column" => cmd.arg("--column-inserts"),
                    _ => &mut cmd,
                };
            }
            cmd.arg(format!("--dbname=dbname={}", conninfo_value(db)));
            Ok(cmd)
        }
        Dialect::Mariadb => {
            let bin = find_tool(Dialect::Mariadb, &["mariadb-dump", "mysqldump"])?;
            let mariadb = is_mariadb_client(&bin).await;
            let mut cmd = my_command(&bin, c, e).await;
            if !mariadb {
                // MySQL 8's mysqldump asks the server for column statistics MariaDB does not have
                cmd.arg("--column-statistics=0").arg("--set-gtid-purged=OFF");
            }
            match content {
                Content::Schema => cmd.arg("--no-data"),
                Content::Data => cmd.arg("--no-create-info"),
                Content::All => &mut cmd,
            };
            cmd.arg(if flag(o, "singleTransaction") { "--single-transaction" } else { "--lock-tables" });
            if content != Content::Data {
                cmd.arg(if flag(o, "clean") { "--add-drop-table" } else { "--skip-add-drop-table" });
                if flag(o, "routines") {
                    cmd.arg("--routines");
                }
                if flag(o, "events") {
                    cmd.arg("--events");
                }
            }
            cmd.arg(if flag(o, "triggers") && content != Content::Data { "--triggers" } else { "--skip-triggers" });
            if content != Content::Schema {
                if flag(o, "completeInsert") {
                    cmd.arg("--complete-insert");
                }
                if flag(o, "rowInserts") {
                    cmd.arg("--skip-extended-insert");
                }
            }
            if flag(o, "create") && content != Content::Data {
                cmd.arg("--databases");
            }
            cmd.arg("--").arg(db);
            Ok(cmd)
        }
        Dialect::Sqlite => {
            let mut cmd = Command::new(find_tool(Dialect::Sqlite, &["sqlite3"])?);
            cmd.arg("-readonly").arg("-bail").arg(sqlite_file(c)?).arg(match content {
                Content::All => ".dump",
                Content::Schema => ".schema",
                Content::Data => ".dump --data-only",
            });
            Ok(cmd)
        }
    }
}

// A file name the browser can save under: no path, no control or reserved character
fn safe_name(name: &str) -> String {
    let s: String = name.chars().map(|ch| if ch.is_control() || "/\\:*?\"<>|".contains(ch) { '_' } else { ch }).collect::<String>();
    let s = s.trim().trim_start_matches('.').to_string();
    if s.is_empty() {
        "export.sql".into()
    } else {
        s
    }
}

pub async fn export(State(s): State<Shared>, Path(id): Path<String>, body: Bytes) -> Result<Json<Value>, ApiError> {
    let o: Value = serde_json::from_slice(&body).unwrap_or_else(|_| json!({}));
    let c = s.connection(&id)?;
    let db = text(&o, "db").to_string();
    let db = if db.is_empty() { c.database.clone() } else { db };
    if db.is_empty() && c.kind != Dialect::Sqlite {
        return Err(Error::new("Choose the database to export").into());
    }
    let schema = Some(text(&o, "schema")).filter(|s| !s.is_empty() && c.kind == Dialect::Postgres);
    let e = endpoint(&c, if c.kind == Dialect::Mariadb { 3306 } else { 5432 }).await?;
    let cmd = export_command(&c, &db, schema, &o, &e).await?;

    let exports = &s.exports;
    std::fs::create_dir_all(&exports.dir).map_err(Error::from)?;
    let token = uuid::Uuid::new_v4().to_string();
    let path = exports.dir.join(&token);
    let file = private_file(&path).map_err(Error::from)?;
    let r = run_to_file(cmd, file).await;
    drop(e);
    let r = match r {
        Ok(r) if r.ok => r,
        Ok(r) => {
            let _ = std::fs::remove_file(&path);
            return Err(Error::new(with_hint(r.output)).into());
        }
        Err(err) => {
            let _ = std::fs::remove_file(&path);
            return Err(err.into());
        }
    };
    let size = std::fs::metadata(&path).map_err(Error::from)?.len();
    let name = safe_name(text(&o, "filename"));
    exports.files.lock().unwrap().insert(token.clone(), (path, name.clone()));
    let state = s.clone();
    let t = token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(EXPORT_TTL).await;
        if let Some((path, _)) = state.exports.take(&t) {
            let _ = std::fs::remove_file(path);
        }
    });
    Ok(Json(json!({ "token": token, "name": name, "size": size, "output": r.output })))
}

fn private_file(path: &FsPath) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path)
}

// Sends an export once, then deletes it
pub async fn download(State(s): State<Shared>, Path(token): Path<String>) -> Response {
    let Some((path, name)) = s.exports.take(&token) else {
        return ApiError(Error::status("This export has expired or was already downloaded", 404)).into_response();
    };
    let file = match tokio::fs::File::open(&path).await {
        Ok(f) => f,
        Err(e) => return ApiError(Error::from(e)).into_response(),
    };
    let size = file.metadata().await.map(|m| m.len()).unwrap_or(0);
    // the open file stays readable (Unix); elsewhere it is removed once sent
    let removed = std::fs::remove_file(&path).is_ok();
    let stream = futures_util::stream::unfold(Some((file, path, removed)), |state| async move {
        let (mut file, path, removed) = state?;
        let mut buf = vec![0u8; 64 * 1024];
        match file.read(&mut buf).await {
            Ok(0) => {
                drop(file);
                if !removed {
                    let _ = std::fs::remove_file(&path);
                }
                None
            }
            Ok(n) => {
                buf.truncate(n);
                Some((Ok(Bytes::from(buf)), Some((file, path, removed))))
            }
            Err(e) => Some((Err(e), None)),
        }
    });
    let ascii: String = name.chars().map(|ch| if ch.is_ascii_graphic() || ch == ' ' { ch } else { '_' }).collect();
    let disposition = format!(
        "attachment; filename=\"{}\"; filename*=UTF-8''{}",
        ascii.replace('"', "_"),
        name.bytes()
            .map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
            .collect::<String>()
    );
    (
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (header::CONTENT_LENGTH, size.to_string()),
            (header::CONTENT_DISPOSITION, disposition),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
        Body::from_stream(stream),
    )
        .into_response()
}

// ---------------------------------------------------------------------------------------------------------------------
// Import

async fn import_command(c: &ConnectionConfig, db: &str, schema: Option<&str>, o: &Value, e: &Endpoint) -> Result<Command, Error> {
    let stop = flag(o, "stopOnError");
    match c.kind {
        Dialect::Postgres if text(o, "format") == "custom" => {
            let mut cmd = pg_command(&find_tool(Dialect::Postgres, &["pg_restore"])?, c, e);
            cmd.arg("--no-password");
            let content = content_of(o);
            match content {
                Content::Schema => cmd.arg("--schema-only"),
                Content::Data => cmd.arg("--data-only"),
                Content::All => &mut cmd,
            };
            if content != Content::Data && flag(o, "clean") {
                cmd.arg("--clean").arg("--if-exists");
            }
            if flag(o, "noOwner") {
                cmd.arg("--no-owner");
            }
            if flag(o, "noPrivileges") {
                cmd.arg("--no-privileges");
            }
            if flag(o, "singleTransaction") {
                cmd.arg("--single-transaction");
            }
            if stop {
                cmd.arg("--exit-on-error");
            }
            if let Some(s) = schema.filter(|_| flag(o, "onlySchema")) {
                cmd.arg(format!("--schema={s}"));
            }
            cmd.arg(format!("--dbname=dbname={}", conninfo_value(db)));
            Ok(cmd)
        }
        Dialect::Postgres => {
            let mut cmd = pg_command(&find_tool(Dialect::Postgres, &["psql"])?, c, e);
            // no ~/.psqlrc, quiet (no line per statement), query results thrown away: errors and notices only
            let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
            cmd.arg("--no-password").arg("--no-psqlrc").arg("--quiet").arg(format!("--output={null}"));
            if stop {
                cmd.arg("--set=ON_ERROR_STOP=1");
            }
            if flag(o, "singleTransaction") {
                cmd.arg("--single-transaction");
            }
            if let Some(s) = schema {
                // unqualified names go to the schema (a dump made by pg_dump sets its own search_path)
                let quoted = crate::drivers::postgres::ident(s).replace('\\', "\\\\").replace(' ', "\\ ");
                cmd.env("PGOPTIONS", format!("-c search_path={quoted}"));
            }
            cmd.arg(format!("--dbname=dbname={}", conninfo_value(db)));
            Ok(cmd)
        }
        Dialect::Mariadb => {
            let bin = find_tool(Dialect::Mariadb, &["mariadb", "mysql"])?;
            let mut cmd = my_command(&bin, c, e).await;
            if !stop {
                cmd.arg("--force");
            }
            cmd.arg("--batch").arg("--silent").arg(format!("--database={db}"));
            Ok(cmd)
        }
        Dialect::Sqlite => {
            let mut cmd = Command::new(find_tool(Dialect::Sqlite, &["sqlite3"])?);
            if stop {
                cmd.arg("-bail");
            }
            cmd.arg("-batch").arg(sqlite_file(c)?);
            Ok(cmd)
        }
    }
}

pub async fn import(
    State(s): State<Shared>,
    Path(id): Path<String>,
    Query(query): Query<HashMap<String, String>>,
    body: Body,
) -> Result<Json<Value>, ApiError> {
    let o = Value::Object(query.into_iter().map(|(k, v)| (k, Value::String(v))).collect());
    let c = s.connection(&id)?;
    let db = text(&o, "db").to_string();
    let db = if db.is_empty() { c.database.clone() } else { db };
    if db.is_empty() && c.kind != Dialect::Sqlite {
        return Err(Error::new("Choose the database to import into").into());
    }
    let schema = Some(text(&o, "schema")).filter(|s| !s.is_empty() && c.kind == Dialect::Postgres);
    let e = endpoint(&c, if c.kind == Dialect::Mariadb { 3306 } else { 5432 }).await?;
    let cmd = import_command(&c, &db, schema, &o, &e).await?;
    let r = run_with_input(cmd, body).await?;
    drop(e);
    Ok(Json(json!({ "ok": r.ok, "output": r.output })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_made_safe() {
        assert_eq!(safe_name("db-2026.sql"), "db-2026.sql");
        assert_eq!(safe_name("../a/b:c.sql"), "_a_b_c.sql");
        assert_eq!(safe_name(""), "export.sql");
    }

    #[test]
    fn conninfo_values_are_quoted() {
        assert_eq!(conninfo_value("my db"), "'my db'");
        assert_eq!(conninfo_value("a'b\\c"), "'a\\'b\\\\c'");
    }

    #[test]
    fn flags_read_json_and_query_values() {
        let v = json!({ "a": true, "b": "1", "c": "0", "d": false });
        assert!(flag(&v, "a") && flag(&v, "b"));
        assert!(!flag(&v, "c") && !flag(&v, "d") && !flag(&v, "e"));
    }
}
