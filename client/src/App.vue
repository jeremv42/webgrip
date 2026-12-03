<template>
  <v-app>
    <v-navigation-drawer permanent width="300">
      <div class="d-flex flex-column h-100">
        <div class="pa-2 flex-none">
          <v-select
            v-model="connId"
            :items="connections"
            item-title="name"
            item-value="id"
            placeholder="Connection"
            :prepend-inner-icon="conn?.type === 'sqlite' ? 'mdi-database' : conn?.type === 'mariadb' ? 'mdi-dolphin' : 'mdi-elephant'"
          >
            <template #item="{ props: p, item }">
              <v-list-item v-bind="p" :subtitle="`${item.type} · ${item.user}@${item.host}`" />
            </template>
            <template #append-item>
              <v-divider class="mb-2" />
              <v-list-item prepend-icon="mdi-plus" title="New connection" @click="openDialog(null)" />
              <v-list-item prepend-icon="mdi-cog" title="Manage connections…" @click="settingsOpen = true" />
            </template>
          </v-select>
        </div>
        <div v-if="info" class="flex-grow-1" style="min-height: 0">
          <DbTree
            :conn-id="connId"
            :info="info"
            :db="db"
            :schema="schema"
            :dialect="conn?.type"
            @context="setContext"
            @open-table="openTable"
            @reload="loadInfo"
          />
        </div>
        <div v-else class="pa-4 text-medium-emphasis">
          <template v-if="infoError"
            ><div class="text-error mb-2">{{ infoError }}</div></template
          >
          <template v-else-if="!connections.length"
            >No connection yet.<br /><v-btn class="mt-3" color="primary" prepend-icon="mdi-plus" @click="openDialog(null)"
              >Add</v-btn
            ></template
          >
          <template v-else-if="connId">Connecting…</template>
        </div>
      </div>
    </v-navigation-drawer>

    <v-navigation-drawer v-if="features.chat && chatOpen" permanent location="right" :width="chatWidth">
      <div class="chat-resizer" title="Drag to resize" @mousedown="startChatResize" />
      <ChatPanel
        :conn-id="connId"
        :conn-ids="connections.map((c) => c.id)"
        :db="db"
        :schema="schema"
        :has-schemas="!!info?.hasSchemas"
        :run-query="features.chatRunQuery"
        :result="shownResult"
        @insert="insertSql"
        @close="chatOpen = false"
        @error="notify"
        @select-connection="connId = $event"
      />
    </v-navigation-drawer>

    <v-main class="d-flex flex-column" style="height: 100vh">
      <EditorTabs v-model:active="tabState.active" :tabs="tabState.tabs" @add="addTab" @close="removeTab" @rename="renameTab">
        <v-btn
          icon="mdi-content-copy"
          size="small"
          variant="text"
          title="Copy the database structure (for a chat)"
          :disabled="!info || copying"
          :loading="copying"
          @click="copySchema"
        />
        <v-btn
          v-if="features.chat"
          icon="mdi-creation"
          size="small"
          :variant="chatOpen ? 'tonal' : 'text'"
          :color="chatOpen ? 'primary' : undefined"
          title="Chat with Claude"
          @click="chatOpen = !chatOpen"
        />
        <v-btn icon="mdi-cog" variant="text" size="small" title="Settings" @click="settingsOpen = true" />
        <v-btn :icon="dark ? 'mdi-weather-sunny' : 'mdi-weather-night'" variant="text" size="small" @click="toggleTheme" />
        <v-btn v-if="!features.desktop" icon="mdi-logout" variant="text" size="small" title="Log out" @click="logout" />
      </EditorTabs>
      <div class="d-flex align-center ga-2 px-2 py-2 flex-none">
        <v-select
          v-model="db"
          :items="info?.databases ?? []"
          :disabled="!info"
          placeholder="Database"
          style="max-width: 220px"
          prepend-inner-icon="mdi-database"
        />
        <v-select
          v-if="info?.hasSchemas"
          v-model="schema"
          :items="schemas"
          placeholder="Schema"
          style="max-width: 200px"
          prepend-inner-icon="mdi-folder-table-outline"
        />
      </div>
      <div :style="{ height: editorHeight + 'px', position: 'relative' }" class="flex-grow-0 flex-shrink-0">
        <SqlEditor
          ref="editor"
          v-model="sqlText"
          :doc-id="tabState.active"
          :dialect="conn?.type"
          :completion="completion"
          :dark="dark"
          @run="run"
        />
        <div class="run-bar">
          <v-btn v-if="running" color="error" variant="flat" elevation="3" prepend-icon="mdi-stop" @click="cancel">Cancel</v-btn>
          <v-btn-group v-else color="success" variant="flat" density="comfortable" divided elevation="3">
            <v-btn prepend-icon="mdi-play" :disabled="!info" title="Ctrl+Enter" @click="editor?.runCurrent()">Run</v-btn>
            <v-menu location="top end">
              <template #activator="{ props: menu }">
                <v-btn v-bind="menu" icon="mdi-menu-up" :disabled="!info" title="More ways to run" />
              </template>
              <v-list density="compact">
                <v-list-item prepend-icon="mdi-play-box-multiple" title="Run all" subtitle="Ctrl+Shift+Enter" @click="editor?.runAll()" />
                <v-list-item
                  prepend-icon="mdi-file-tree"
                  title="Explain"
                  subtitle="Estimated plan of the statement under the cursor (Alt+E)"
                  @click="editor?.explain('plan')"
                />
                <v-list-item
                  prepend-icon="mdi-timer-outline"
                  title="Analyze"
                  subtitle="Runs the statement in a transaction rolled back afterwards (Alt+Shift+E)"
                  @click="editor?.explain('analyze')"
                />
              </v-list>
            </v-menu>
          </v-btn-group>
        </div>
      </div>
      <div class="splitter" @mousedown="startResize" />
      <div class="flex-grow-1" style="min-height: 0">
        <ResultPanel
          :results="results"
          :running="running && runTab === tabState.active"
          :active="activeResult"
          :save="saveRows"
          :fetch-rows="fetchRows"
          @shown="shownResult = $event"
        />
      </div>
    </v-main>

    <LoginDialog v-if="needLogin" @logged-in="onLoggedIn" />
    <ConnectionDialog v-model="dialog" :conn="editing" @saved="onSaved" @deleted="onDeleted" />
    <SettingsDialog
      v-model="settingsOpen"
      v-model:maxRows="maxRows"
      :connections="connections"
      @connection-saved="onSaved"
      @connection-deleted="onDeleted"
    />
    <v-snackbar v-model="snack.open" :color="snack.color" timeout="6000">{{ snack.text }}</v-snackbar>
  </v-app>
</template>

<script setup lang="ts">
import { ref, computed, watch, onMounted, nextTick, reactive, shallowReactive, shallowRef } from 'vue'
import { useTheme } from 'vuetify'
import { api, copyText, onUnauthorized, quoteIdent, store } from './api.ts'
import SqlEditor, { type RunRequest } from './components/SqlEditor.vue'
import DbTree, { type TableRef, type TreeContext } from './components/DbTree.vue'
import ResultPanel from './components/ResultPanel.vue'
import ConnectionDialog from './components/ConnectionDialog.vue'
import SettingsDialog from './components/SettingsDialog.vue'
import LoginDialog from './components/LoginDialog.vue'
import EditorTabs from './components/EditorTabs.vue'
import ChatPanel from './components/ChatPanel.vue'
import { closeTab, flushTabs, loadTabs, newTab, queueSaveTabs, type TabState } from './tabs.ts'
import type {
  CompletionInfo,
  ConnectionInfo,
  Features,
  PublicConnection,
  RowChange,
  RowsPage,
  RowsResult,
  StatementResult,
} from '../../shared/types.ts'

const theme = useTheme()
const dark = computed(() => theme.global.current.value.dark)
function toggleTheme() {
  const name = dark.value ? 'light' : 'dark'
  theme.change(name)
  try {
    localStorage.setItem('webgrip.theme', name)
  } catch {}
}

const connections = ref<PublicConnection[]>([])
const connId = ref<string | null>(null)
const conn = computed(() => connections.value.find((c) => c.id === connId.value))
const info = ref<ConnectionInfo | null>(null)
const infoError = ref('')
const schemas = ref<string[]>([])
const completion = ref<Partial<CompletionInfo>>({})
const running = ref(false)
const maxRows = ref(store.get('maxRows', 500))
const editor = ref<InstanceType<typeof SqlEditor>>()
const snack = reactive({ open: false, text: '', color: 'error' })
const notify = (e: unknown) => Object.assign(snack, { open: true, text: (e as Error).message || String(e), color: 'error' })
const flash = (text: string) => Object.assign(snack, { open: true, text, color: 'success' })

// Structure only (no rows): paste it in a chat to write or optimize a query.
const copying = ref(false)
async function copySchema() {
  copying.value = true
  try {
    const { markdown } = await api.get<{ markdown: string }>(`/c/${connId.value}/describe`, { db: db.value, schema: schema.value })
    await copyText(markdown)
    flash('Structure copied to the clipboard')
  } catch (e) {
    notify(e)
  } finally {
    copying.value = false
  }
}

watch(maxRows, (v) => store.set('maxRows', v))

// ---- connections ----
const dialog = ref(false)
const editing = ref<PublicConnection | null>(null)
const settingsOpen = ref(false)
function openDialog(c: PublicConnection | null | undefined) {
  editing.value = c ?? null
  dialog.value = true
}
function onSaved(c: PublicConnection) {
  const i = connections.value.findIndex((x) => x.id === c.id)
  if (i >= 0) connections.value.splice(i, 1, c)
  else connections.value.push(c)
  if (connId.value === c.id) loadInfo()
  else connId.value = c.id
}
function onDeleted(id: string) {
  connections.value = connections.value.filter((c) => c.id !== id)
  if (connId.value === id) connId.value = connections.value[0]?.id || null
}

// ---- login: any 401 (no session yet, or an expired one) shows the password dialog ----
const needLogin = ref(false)
onUnauthorized(() => {
  needLogin.value = true
})

// ---- chat with Claude (when the server enables it) ----
const features = ref<Features>({ chat: false, chatRunQuery: false, desktop: false })
const shownResult = shallowRef<StatementResult>()
const chatOpen = ref(store.get('chatOpen', false))
const chatWidth = ref(store.get('chatWidth', 440))
watch(chatOpen, (v) => store.set('chatOpen', v))
function insertSql(sql: string) {
  if (!editor.value) return
  editor.value.append(sql.endsWith('\n') ? sql : sql + '\n')
  editor.value.focus()
}
function startChatResize(e: MouseEvent) {
  const x0 = e.clientX,
    w0 = chatWidth.value
  const move = (ev: MouseEvent) => {
    chatWidth.value = Math.max(300, Math.min(window.innerWidth - 500, w0 + x0 - ev.clientX))
  }
  const up = () => {
    window.removeEventListener('mousemove', move)
    window.removeEventListener('mouseup', up)
    store.set('chatWidth', chatWidth.value)
  }
  window.addEventListener('mousemove', move)
  window.addEventListener('mouseup', up)
  e.preventDefault()
}

async function loadConnections() {
  try {
    features.value = await api.get<Features>('/features')
    connections.value = await api.get<PublicConnection[]>('/connections')
  } catch (e) {
    if (!needLogin.value) notify(e)
    return
  }
  const last = store.get<string | null>('conn', null)
  const id = connections.value.some((c) => c.id === last) ? last : connections.value[0]?.id || null
  if (id === connId.value) loadInfo()
  else connId.value = id
}
onMounted(loadConnections)

function onLoggedIn() {
  needLogin.value = false
  void loadConnections()
}

async function logout() {
  try {
    await api.post('/logout')
  } catch {}
  needLogin.value = true
}

// ---- editor tabs, per connection (results stay in memory, per tab) ----
const tabState = ref<TabState>({ tabs: [newTab([])], active: '' })
tabState.value.active = tabState.value.tabs[0].id
const activeTab = computed(() => tabState.value.tabs.find((t) => t.id === tabState.value.active))
// the database and schema of the active console
const db = computed({
  get: () => activeTab.value?.db ?? null,
  set: (v: string | null) => {
    if (activeTab.value) activeTab.value.db = v
  },
})
const schema = computed({
  get: () => activeTab.value?.schema ?? null,
  set: (v: string | null) => {
    if (activeTab.value) activeTab.value.schema = v
  },
})
const sqlText = computed({
  get: () => activeTab.value?.sql ?? '',
  set: (v: string) => {
    if (activeTab.value) activeTab.value.sql = v
  },
})
// ctx: the database / schema the results were read from (where their edited rows are saved)
type RunContext = { db: string | null; schema: string | null }
const tabResults = shallowReactive(new Map<string, { results: StatementResult[]; active: number; ctx: RunContext }>())
const results = computed(() => tabResults.get(tabState.value.active)?.results ?? [])
const activeResult = computed(() => tabResults.get(tabState.value.active)?.active ?? 0)

// > 0 while the tabs of a connection are being loaded: the tabs shown then are not saved
let tabsLoading = 0
watch(
  tabState,
  (s) => {
    if (connId.value && !tabsLoading) queueSaveTabs(connId.value, s, notify)
  },
  { deep: true },
)
// a reload or a close sends the tabs still waiting for their pause
window.addEventListener('pagehide', () => void flushTabs(true))
function addTab() {
  const t = newTab(tabState.value.tabs, { db: db.value, schema: schema.value })
  tabState.value.tabs.push(t)
  tabState.value.active = t.id
}
function removeTab(id: string) {
  tabState.value = closeTab(tabState.value, id)
  tabResults.delete(id)
  void nextTick(() => editor.value?.forget(id)) // once the editor shows another tab
}
function renameTab(id: string, name: string) {
  const t = tabState.value.tabs.find((x) => x.id === id)
  if (t) t.name = name
}

watch(connId, async (id) => {
  store.set('conn', id)
  await flushTabs() // the previous connection's tabs are saved first
  if (id) {
    tabsLoading++
    try {
      const loaded = await loadTabs(id)
      if (connId.value === id) tabState.value = loaded
    } finally {
      tabsLoading--
    }
  }
  loadInfo()
})
watch(
  () => tabState.value.active,
  () => {
    if (info.value) db.value = pickDb(info.value, db.value)
  },
)

function pickDb(i: ConnectionInfo, current: string | null) {
  const prefer = [current, conn.value?.database, conn.value?.type === 'postgres' ? 'postgres' : null]
  return prefer.find((d) => d && i.databases.includes(d)) || i.databases[0] || null
}

async function loadInfo() {
  info.value = null
  infoError.value = ''
  if (!connId.value) return
  const id = connId.value
  try {
    const i = await api.get<ConnectionInfo>(`/c/${id}/info`)
    if (id !== connId.value) return
    db.value = pickDb(i, db.value)
    if (i.hasSchemas) await loadSchemas(schema.value)
    else {
      schema.value = null
      schemas.value = []
    }
    info.value = i
  } catch (e) {
    infoError.value = (e as Error).message
  }
}

async function loadSchemas(prefer?: string | null) {
  schemas.value = await api.get<string[]>(`/c/${connId.value}/schemas`, { db: db.value })
  schema.value = [prefer, schema.value, 'public'].find((s) => s && schemas.value.includes(s)) || schemas.value[0] || null
}

watch(db, async (v, old) => {
  if (!info.value || v === old) return
  if (info.value.hasSchemas) {
    try {
      await loadSchemas(schema.value)
    } catch (e) {
      notify(e)
    }
  }
  loadCompletion()
})
watch(schema, () => loadCompletion())

async function loadCompletion() {
  completion.value = {}
  if (!connId.value || !db.value) return
  try {
    completion.value = await api.get<CompletionInfo>(`/c/${connId.value}/completion`, { db: db.value, schema: schema.value })
  } catch {}
}
watch(info, (i) => i && loadCompletion())

function setContext(ctx: TreeContext) {
  db.value = ctx.db
  if (ctx.schema !== undefined)
    nextTick(() => {
      schema.value = ctx.schema ?? null
    })
}

// ---- running SQL ----
let runDb: string | null = null
const runTab = ref('') // the tab whose query is running: its results go there, even if another tab is shown meanwhile
async function run({ sql, offset, explain }: RunRequest, ctx: RunContext = { db: db.value, schema: schema.value }) {
  if (!sql.trim() || running.value || !connId.value) return
  running.value = true
  runDb = ctx.db
  const tabId = (runTab.value = tabState.value.active)
  try {
    const r = await api.post<{ results: StatementResult[] }>(`/c/${connId.value}/query`, {
      sql,
      db: ctx.db,
      schema: ctx.schema,
      maxRows: maxRows.value,
      explain,
    })
    const errIdx = r.results.findIndex((x) => x.kind === 'error')
    tabResults.set(tabId, { results: r.results, active: errIdx >= 0 ? errIdx : 0, ctx })
    const err = r.results[errIdx]
    if (err?.kind === 'error' && err.error.position && tabId === tabState.value.active)
      editor.value?.setCursor(offset + err.start + err.error.position - 1)
    // DDL may have changed the tree / completion
    if (r.results.some((x) => x.kind === 'command' && /^(CREATE|DROP|ALTER|RENAME)/i.test(x.command || x.sql))) void loadCompletion()
  } catch (e) {
    notify(e)
  } finally {
    running.value = false
  }
}

// Rows after the row limit: the statement runs again on the session it was read from, from `offset`
async function fetchRows(result: RowsResult, offset: number, all: boolean) {
  const tabId = tabState.value.active
  const ctx = tabResults.get(tabId)?.ctx
  if (!ctx || !connId.value) throw new Error('No connection')
  if (running.value) {
    notify(new Error('Wait for the running query to finish'))
    throw new Error('busy')
  }
  running.value = true
  runTab.value = tabId
  try {
    return await api.post<RowsPage>(`/c/${connId.value}/rows`, {
      db: ctx.db,
      schema: ctx.schema,
      sql: result.sql,
      offset,
      count: all ? 100000 : maxRows.value,
    })
  } catch (e) {
    notify(e)
    throw e
  } finally {
    running.value = false
  }
}

// Cell editing: runs the UPDATEs on the session the rows were read from (inside its transaction if one is open)
async function saveRows(result: RowsResult, changes: RowChange[]) {
  const tabId = tabState.value.active
  const ctx = tabResults.get(tabId)?.ctx
  if (!result.editable || !ctx || !connId.value) throw new Error('Not editable')
  if (running.value) {
    notify(new Error('Wait for the running query to finish'))
    throw new Error('busy')
  }
  running.value = true
  runTab.value = tabId
  try {
    const { updated } = await api.post<{ updated: number }>(`/c/${connId.value}/save`, {
      db: ctx.db,
      schema: ctx.schema,
      target: { schema: result.editable.schema, table: result.editable.table },
      changes,
    })
    flash(`${updated} row${updated === 1 ? '' : 's'} updated`)
  } catch (e) {
    notify(e)
    throw e
  } finally {
    running.value = false
  }
}

async function cancel() {
  try {
    await api.post(`/c/${connId.value}/cancel`, { db: runDb })
  } catch (e) {
    notify(e)
  }
}

function openTable({ db: d, schema: s, table }: TableRef) {
  if (!editor.value || !conn.value) return
  const dialect = conn.value.type
  const name = (s ? quoteIdent(s, dialect) + '.' : '') + quoteIdent(table, dialect)
  const sql = `SELECT * FROM ${name} LIMIT ${maxRows.value};`
  const offset = editor.value.append(sql)
  db.value = d
  if (s) schema.value = s
  void run({ sql, offset }, { db: d, schema: schema.value })
}

// ---- editor / results splitter ----
const editorHeight = ref(store.get('editorHeight', 260))
function startResize(e: MouseEvent) {
  const y0 = e.clientY,
    h0 = editorHeight.value
  const move = (ev: MouseEvent) => {
    editorHeight.value = Math.max(80, Math.min(window.innerHeight - 160, h0 + ev.clientY - y0))
  }
  const up = () => {
    window.removeEventListener('mousemove', move)
    window.removeEventListener('mouseup', up)
    store.set('editorHeight', editorHeight.value)
  }
  window.addEventListener('mousemove', move)
  window.addEventListener('mouseup', up)
  e.preventDefault()
}
</script>

<style scoped>
.run-bar {
  position: absolute;
  right: 16px;
  bottom: 12px;
  z-index: 2;
}
</style>
