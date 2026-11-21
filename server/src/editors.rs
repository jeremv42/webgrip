// The SQL editor tabs ("consoles") of each connection, saved by the server next to the connections file (data/). They
// survive a reload of the page, and a restart of the desktop app (whose address, so the browser's storage, changes at
// each launch). Not encrypted. One file for all connections, rewritten on each save; the tabs are opaque to the server.

use crate::app::{write_private, ApiError, Shared};
use crate::error::Error;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::Json;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

// Tabs kept per connection: a save above this is refused rather than stored
const MAX_TABS: usize = 200;

pub struct Editors {
    path: PathBuf,
    // one read or write of the file at a time (a write replaces it)
    lock: Mutex<()>,
}

impl Editors {
    pub fn new(path: PathBuf) -> Self {
        Editors { path, lock: Mutex::new(()) }
    }

    // A missing file means nothing saved yet; an unreadable one fails rather than being overwritten.
    fn read(&self) -> Result<BTreeMap<String, Value>, Error> {
        match std::fs::read_to_string(&self.path) {
            Ok(t) => Ok(serde_json::from_str(&t)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(e) => Err(e.into()),
        }
    }

    fn write(&self, all: &BTreeMap<String, Value>) -> Result<(), Error> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        write_private(&self.path, serde_json::to_string(all)?.as_bytes())?;
        Ok(())
    }

    // Drops the tabs of a deleted connection
    pub fn forget(&self, conn_id: &str) -> Result<(), Error> {
        let _guard = self.lock.lock().unwrap();
        let mut all = self.read()?;
        if all.remove(conn_id).is_some() {
            self.write(&all)?;
        }
        Ok(())
    }
}

// Shape the SPA sends: { tabs: [{ id, name, sql, db, schema }], active: id }
fn valid(state: &Value) -> bool {
    state["active"].is_string()
        && state["tabs"]
            .as_array()
            .is_some_and(|tabs| !tabs.is_empty() && tabs.len() <= MAX_TABS && tabs.iter().all(|t| t["id"].is_string()))
}

// GET /api/editors/:connId: the saved tabs of a connection, null when none
pub async fn get(State(s): State<Shared>, Path(conn_id): Path<String>) -> Result<Json<Value>, ApiError> {
    let _guard = s.editors.lock.lock().unwrap();
    let saved = s.editors.read()?.remove(&conn_id).unwrap_or(Value::Null);
    Ok(Json(saved))
}

// PUT /api/editors/:connId: saves the tabs of a connection (replaces the previous ones)
pub async fn save(State(s): State<Shared>, Path(conn_id): Path<String>, body: Bytes) -> Result<Json<Value>, ApiError> {
    let state: Value = serde_json::from_slice(&body).map_err(|_| Error::status("Invalid editors", 400))?;
    if !valid(&state) {
        return Err(Error::status("Invalid editors", 400).into());
    }
    s.connection(&conn_id)?;
    let _guard = s.editors.lock.lock().unwrap();
    let mut all = s.editors.read()?;
    all.insert(conn_id, state);
    s.editors.write(&all)?;
    Ok(Json(json!({ "ok": true })))
}
