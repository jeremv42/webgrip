import { api, store } from './api.ts'

// Editor tabs ("consoles"), saved by the server per connection (GET / PUT /api/editors/:connId): they survive a reload
// and a restart of the desktop app, whose address (so the browser's own storage) changes at each launch.

export interface EditorTab {
  id: string
  name: string
  sql: string
  // null: the connection's default database / no schema
  db: string | null
  schema: string | null
}

export interface TabState {
  tabs: EditorTab[]
  active: string
}

// crypto.randomUUID only exists in secure contexts (not over plain http on the tailnet)
const newId = () => Date.now().toString(36) + Math.random().toString(36).slice(2, 8)

// "Console N", N one more than the highest number in use
export function newTab(tabs: EditorTab[], init: Partial<Pick<EditorTab, 'sql' | 'db' | 'schema'>> = {}): EditorTab {
  const n = Math.max(0, ...tabs.map((t) => Number(/^Console (\d+)$/.exec(t.name)?.[1]) || 0)) + 1
  return { id: newId(), name: `Console ${n}`, sql: init.sql ?? '', db: init.db ?? null, schema: init.schema ?? null }
}

const valid = (s: unknown): s is TabState =>
  !!s && Array.isArray((s as TabState).tabs) && (s as TabState).tabs.length > 0 && (s as TabState).tabs.every((t) => t?.id)

function normalize(saved: TabState): TabState {
  const tabs = saved.tabs.map((t) => ({
    id: String(t.id),
    name: String(t.name || 'Console'),
    sql: String(t.sql ?? ''),
    db: t.db ? String(t.db) : null,
    schema: t.schema ? String(t.schema) : null,
  }))
  return { tabs, active: tabs.some((t) => t.id === saved.active) ? saved.active : tabs[0].id }
}

// The saved tabs of a connection. Before they were saved on the server, the browser kept them (tabs.<id>), and before
// that a single editor (sql.<id>): those are used when the server has none yet.
export async function loadTabs(connId: string): Promise<TabState> {
  try {
    const saved = await api.get<unknown>('/editors/' + encodeURIComponent(connId))
    if (valid(saved)) return normalize(saved)
  } catch {
    // the server could not be read (a 401 has shown the password dialog): the browser's copy is used
  }
  const kept = store.get<unknown>('tabs.' + connId, null)
  if (valid(kept)) return normalize(kept)
  const tab = newTab([], { sql: store.get('sql.' + connId, '') })
  return { tabs: [tab], active: tab.id }
}

// Saves are queued and sent after a short pause, so typing does not send a request per key.
let timer: ReturnType<typeof setTimeout> | undefined
let queued: { connId: string; state: TabState; onError: (e: unknown) => void } | null = null

export function queueSaveTabs(connId: string, state: TabState, onError: (e: unknown) => void) {
  // a copy: the state keeps changing while the pause lasts
  queued = { connId, state: { tabs: state.tabs.map((t) => ({ ...t })), active: state.active }, onError }
  clearTimeout(timer)
  timer = setTimeout(() => void flushTabs(), 500)
}

// Sends the queued tabs now. When the page is being unloaded (reload, close), keepalive lets the request outlive it.
export async function flushTabs(unloading = false) {
  clearTimeout(timer)
  const q = queued
  queued = null
  if (!q) return
  const url = '/api/editors/' + encodeURIComponent(q.connId)
  if (unloading) {
    const body = JSON.stringify(q.state)
    // keepalive bodies are limited to 64 KiB
    void fetch(url, {
      method: 'PUT',
      headers: { 'content-type': 'application/json' },
      body,
      keepalive: body.length < 60_000,
    }).catch(() => {})
    return
  }
  try {
    await api.put('/editors/' + encodeURIComponent(q.connId), q.state)
  } catch (e) {
    q.onError(e)
  }
}

// Removes a tab (never the last one: it is replaced by an empty tab) and picks the neighbour as the active one.
export function closeTab(state: TabState, id: string): TabState {
  const i = state.tabs.findIndex((t) => t.id === id)
  if (i < 0) return state
  let tabs = state.tabs.filter((t) => t.id !== id)
  if (!tabs.length) tabs = [newTab([])]
  const active = state.active === id ? tabs[Math.min(i, tabs.length - 1)].id : state.active
  return { tabs, active }
}
