// The history of the conversations with Claude: saved by the server next to the connections file (data/), in a file
// only its owner can read. One file for all conversations, rewritten on each save. Each conversation keeps its Claude
// session id, so restoring it resumes Claude's context.

use crate::app::{write_private, ApiError, Shared};
use crate::chat::is_session_id;
use crate::error::Error;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

// Longest title (the first message of the conversation), in characters
const TITLE_CHARS: usize = 80;
// Messages kept per conversation: a request above this is refused rather than stored
const MAX_MESSAGES: usize = 1000;

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Record {
    id: String,
    conn_id: String,
    conn_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    session_id: Option<String>,
    title: String,
    // milliseconds since the Unix epoch
    updated_at: u64,
    // the messages as the chat panel builds them (opaque to the server, except for the search)
    messages: Vec<Value>,
}

// The body of a save: the conversation as the chat panel holds it
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Save {
    conn_id: String,
    session_id: Option<String>,
    messages: Vec<Value>,
}

pub struct History {
    path: PathBuf,
    // one read or write of the file at a time (a write replaces it)
    lock: Mutex<()>,
}

impl History {
    pub fn new(path: PathBuf) -> Self {
        History { path, lock: Mutex::new(()) }
    }

    // A missing file means no conversation yet; an unreadable one fails rather than being overwritten.
    fn read(&self) -> Result<Vec<Record>, Error> {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(e.into()),
        };
        Ok(serde_json::from_str(&text)?)
    }

    fn write(&self, records: &[Record]) -> Result<(), Error> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        write_private(&self.path, serde_json::to_string(records)?.as_bytes())?;
        Ok(())
    }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

// The first line of the first user message, cut to TITLE_CHARS
fn title_of(messages: &[Value]) -> String {
    let first = messages.iter().find(|m| m["role"] == "user").and_then(|m| m["text"].as_str()).unwrap_or("");
    let line = first.lines().next().unwrap_or("").trim();
    if line.is_empty() {
        return "Conversation".into();
    }
    if line.chars().count() > TITLE_CHARS {
        format!("{}…", line.chars().take(TITLE_CHARS).collect::<String>())
    } else {
        line.to_string()
    }
}

// The texts a search looks into: the messages, the SQL of the tool calls and their results
fn texts(messages: &[Value]) -> Vec<&str> {
    let mut out = Vec::new();
    for m in messages {
        match m["role"].as_str() {
            Some("user") => out.extend(m["text"].as_str()),
            Some("assistant") => {
                for p in m["parts"].as_array().into_iter().flatten() {
                    match p["kind"].as_str() {
                        Some("text") => out.extend(p["text"].as_str()),
                        Some("tool") => {
                            out.extend(p["input"]["sql"].as_str());
                            out.extend(p["result"].as_str());
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn matches(r: &Record, needle: &str) -> bool {
    r.title.to_lowercase().contains(needle) || texts(&r.messages).iter().any(|t| t.to_lowercase().contains(needle))
}

fn summary(r: &Record) -> Value {
    json!({ "id": r.id, "connId": r.conn_id, "connName": r.conn_name, "title": r.title, "updatedAt": r.updated_at, "messageCount": r.messages.len() })
}

fn history(s: &Shared) -> &History {
    &s.chat.as_ref().expect("chat enabled").history
}

fn valid_id(id: &str) -> Result<(), Error> {
    if is_session_id(id) {
        Ok(())
    } else {
        Err(Error::status("Invalid conversation id", 400))
    }
}

// GET /api/chat/history?q=…: the conversations, most recent first; q keeps those whose title or texts contain it
pub async fn list(State(s): State<Shared>, Query(query): Query<HashMap<String, String>>) -> Result<Json<Value>, ApiError> {
    let needle = query.get("q").map(|q| q.trim().to_lowercase()).unwrap_or_default();
    let h = history(&s);
    let _guard = h.lock.lock().unwrap();
    let mut records = h.read()?;
    records.retain(|r| needle.is_empty() || matches(r, &needle));
    records.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(Json(Value::Array(records.iter().map(summary).collect())))
}

// GET /api/chat/history/:id: one conversation, with its messages
pub async fn get(State(s): State<Shared>, Path(id): Path<String>) -> Result<Json<Value>, ApiError> {
    valid_id(&id)?;
    let h = history(&s);
    let _guard = h.lock.lock().unwrap();
    let record = h.read()?.into_iter().find(|r| r.id == id).ok_or_else(|| Error::status("Unknown conversation", 404))?;
    Ok(Json(json!({
        "id": record.id,
        "connId": record.conn_id,
        "connName": record.conn_name,
        "sessionId": record.session_id,
        "title": record.title,
        "updatedAt": record.updated_at,
        "messages": record.messages,
    })))
}

// PUT /api/chat/history/:id: saves the conversation (created or replaced), returns its summary
pub async fn save(State(s): State<Shared>, Path(id): Path<String>, body: Bytes) -> Result<Json<Value>, ApiError> {
    valid_id(&id)?;
    let body: Save = serde_json::from_slice(&body).map_err(|_| Error::status("Invalid conversation", 400))?;
    if body.messages.is_empty() || body.messages.len() > MAX_MESSAGES || body.messages.iter().any(|m| !m.is_object()) {
        return Err(Error::status("Invalid conversation", 400).into());
    }
    if body.session_id.as_deref().is_some_and(|sid| !is_session_id(sid)) {
        return Err(Error::status("Invalid session id", 400).into());
    }
    let conn_name = s.connection(&body.conn_id)?.name;
    let h = history(&s);
    let _guard = h.lock.lock().unwrap();
    let mut records = h.read()?;
    let record = Record {
        id: id.clone(),
        conn_id: body.conn_id,
        conn_name,
        session_id: body.session_id,
        title: title_of(&body.messages),
        updated_at: now_ms(),
        messages: body.messages,
    };
    let out = summary(&record);
    match records.iter_mut().find(|r| r.id == id) {
        Some(r) => *r = record,
        None => records.push(record),
    }
    h.write(&records)?;
    Ok(Json(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_is_the_first_line_cut_to_its_length() {
        assert_eq!(title_of(&[json!({ "role": "user", "text": "  How many orders?\nmore" })]), "How many orders?");
        assert_eq!(title_of(&[json!({ "role": "user", "text": "é".repeat(100) })]).chars().count(), TITLE_CHARS + 1);
        assert_eq!(title_of(&[json!({ "role": "user", "text": " " })]), "Conversation");
    }

    #[test]
    fn search_looks_into_the_messages_the_sql_and_the_results() {
        let messages = vec![
            json!({ "role": "user", "text": "Count the orders" }),
            json!({ "role": "assistant", "parts": [
                { "kind": "text", "text": "Here." },
                { "kind": "tool", "id": "t", "name": "run_query", "input": { "sql": "select count(*) from orders" }, "result": "42" },
            ] }),
        ];
        let r = Record {
            id: "x".into(),
            conn_id: "c".into(),
            conn_name: "demo".into(),
            session_id: None,
            title: "Count the orders".into(),
            updated_at: 0,
            messages,
        };
        assert!(matches(&r, "orders"));
        assert!(matches(&r, "42"));
        assert!(!matches(&r, "customers"));
        // keys of the JSON are not searched
        assert!(!matches(&r, "parts"));
    }
}
