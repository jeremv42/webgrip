<template>
  <v-dialog :model-value="modelValue" max-width="640" :persistent="busy" @update:model-value="close">
    <v-card>
      <v-card-title class="d-flex align-center ga-2">
        <v-icon size="20">{{ mode === 'export' ? 'mdi-database-export-outline' : 'mdi-database-import-outline' }}</v-icon>
        {{ mode === 'export' ? 'Export' : 'Import into' }} {{ schema ? 'schema' : 'database' }}
        <span class="mono">{{ targetLabel }}</span>
      </v-card-title>

      <v-card-text>
        <!-- Export -->
        <template v-if="mode === 'export'">
          <div class="text-caption text-medium-emphasis mb-1">Content</div>
          <v-btn-toggle v-model="ex.content" mandatory color="primary" variant="outlined" divided density="compact" class="mb-4">
            <v-btn value="all">Structure and data</v-btn>
            <v-btn value="schema">Structure only (DDL)</v-btn>
            <v-btn value="data">Data only</v-btn>
          </v-btn-toggle>

          <v-row v-if="dialect === 'postgres'" dense>
            <v-col cols="12" sm="6">
              <v-select v-model="ex.format" :items="pgFormats" label="Format" density="compact" />
            </v-col>
            <v-col cols="12" sm="6">
              <v-select v-model="ex.inserts" :items="pgInserts" label="Data as" density="compact" :disabled="ex.content === 'schema'" />
            </v-col>
          </v-row>
          <div class="checks">
            <v-checkbox v-for="o in exportChecks" :key="o.key" v-model="ex[o.key]" :disabled="o.disabled" hide-details density="compact">
              <template #label>
                {{ o.label }}<span class="flag mono">{{ o.flag }}</span>
              </template>
            </v-checkbox>
          </div>

          <v-text-field v-model="filename" label="File name" density="compact" class="mt-3" hide-details />
        </template>

        <!-- Import -->
        <template v-else>
          <v-file-input
            v-model="file"
            label="File to import"
            :accept="dialect === 'postgres' ? '.sql,.dump,.backup,.txt' : '.sql,.txt'"
            density="compact"
            show-size
            prepend-icon=""
            prepend-inner-icon="mdi-paperclip"
            :hint="formatHint"
            persistent-hint
            :disabled="busy"
          />
          <template v-if="dialect === 'postgres' && format === 'custom'">
            <div class="text-caption text-medium-emphasis mt-3 mb-1">Content</div>
            <v-btn-toggle v-model="im.content" mandatory color="primary" variant="outlined" divided density="compact">
              <v-btn value="all">Structure and data</v-btn>
              <v-btn value="schema">Structure only</v-btn>
              <v-btn value="data">Data only</v-btn>
            </v-btn-toggle>
          </template>
          <div class="checks mt-2">
            <v-checkbox
              v-for="o in importChecks"
              :key="o.key"
              v-model="im[o.key]"
              :disabled="o.disabled || busy"
              hide-details
              density="compact"
            >
              <template #label>
                {{ o.label }}<span class="flag mono">{{ o.flag }}</span>
              </template>
            </v-checkbox>
          </div>
          <v-alert type="warning" variant="tonal" density="compact" class="mt-3">
            The file's statements run on <b class="mono">{{ targetLabel }}</b> as the connection's user: they can change or delete
            data.<template v-if="schema && format === 'plain'">
              Unqualified names go to schema <b class="mono">{{ schema }}</b
              >.</template
            >
          </v-alert>
        </template>

        <!-- Progress and results -->
        <div v-if="busy" class="mt-4">
          <div class="text-body-2 mb-1">{{ progressText }}</div>
          <v-progress-linear
            :model-value="uploaded ?? undefined"
            :indeterminate="uploaded == null || uploaded >= 100"
            color="primary"
            rounded
          />
        </div>
        <v-alert v-if="error" type="error" variant="tonal" density="compact" class="mt-4">
          <pre class="output mono">{{ error }}</pre>
        </v-alert>
        <v-alert v-if="done" :type="done.ok ? 'success' : 'error'" variant="tonal" density="compact" class="mt-4">
          {{ done.message }}
          <pre v-if="done.output" class="output mono mt-2">{{ done.output }}</pre>
        </v-alert>
      </v-card-text>

      <v-card-actions>
        <v-spacer />
        <v-btn v-if="busy" @click="abort">Cancel</v-btn>
        <template v-else>
          <v-btn @click="close(false)">{{ done ? 'Close' : 'Cancel' }}</v-btn>
          <v-btn v-if="mode === 'export'" color="primary" variant="flat" prepend-icon="mdi-download" @click="runExport">Export</v-btn>
          <v-btn v-else color="primary" variant="flat" prepend-icon="mdi-upload" :disabled="!file" @click="runImport">Import</v-btn>
        </template>
      </v-card-actions>
    </v-card>
  </v-dialog>
</template>

<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import { notifyUnauthorized, qs, store } from '../api.ts'
import type { Dialect } from '../../../shared/types.ts'

const props = defineProps<{
  modelValue: boolean
  mode: 'export' | 'import'
  connId: string | null
  dialect?: Dialect
  db: string
  // PostgreSQL schema; none: the whole database
  schema?: string
}>()
const emit = defineEmits<{ 'update:modelValue': [boolean]; imported: [] }>()

type Content = 'all' | 'schema' | 'data'
const exportDefaults = {
  content: 'all' as Content,
  format: 'plain' as 'plain' | 'custom',
  inserts: 'copy' as 'copy' | 'insert' | 'column',
  clean: false,
  create: false,
  noOwner: false,
  noPrivileges: false,
  routines: true,
  events: false,
  triggers: true,
  completeInsert: false,
  rowInserts: false,
  singleTransaction: true,
}
const importDefaults = {
  content: 'all' as Content,
  clean: false,
  noOwner: false,
  noPrivileges: false,
  onlySchema: false,
  singleTransaction: true,
  stopOnError: true,
}
// the options are remembered per engine
const ex = reactive({ ...exportDefaults })
const im = reactive({ ...importDefaults })
const exKey = () => `dump.export.${props.dialect}`
const imKey = () => `dump.import.${props.dialect}`

const pgFormats = [
  { title: 'SQL script (.sql, psql)', value: 'plain' },
  { title: 'Custom archive (.dump, pg_restore)', value: 'custom' },
]
const pgInserts = [
  { title: 'COPY (fastest)', value: 'copy' },
  { title: 'INSERT', value: 'insert' },
  { title: 'INSERT with column names', value: 'column' },
]

const filename = ref('')
const file = ref<File | null>(null)
// a PostgreSQL custom archive starts with "PGDMP"
const format = ref<'plain' | 'custom'>('plain')
const busy = ref(false)
const uploaded = ref<number | null>(null)
const error = ref('')
const done = ref<{ ok: boolean; message: string; output: string } | null>(null)
let abortRun: (() => void) | null = null

const targetLabel = computed(() => (props.schema ? `${props.db}.${props.schema}` : props.db))
const p = (n: number) => String(n).padStart(2, '0')
const stamp = () => {
  const d = new Date()
  return `${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}`
}
const defaultName = () => {
  const base = (props.db.split(/[\\/]/).pop() || 'export').replace(/\.(sqlite3?|db)$/i, '')
  const what = ex.content === 'schema' ? '-ddl' : ex.content === 'data' ? '-data' : ''
  const ext = props.dialect === 'postgres' && ex.format === 'custom' ? 'dump' : 'sql'
  return `${base}${props.schema ? '-' + props.schema : ''}${what}-${stamp()}.${ext}`
}

watch(
  () => props.modelValue,
  (open) => {
    if (!open) return
    Object.assign(ex, exportDefaults, store.get(exKey(), {}))
    Object.assign(im, importDefaults, store.get(imKey(), {}))
    filename.value = defaultName()
    file.value = null
    format.value = 'plain'
    error.value = ''
    done.value = null
  },
)
// the name follows the options until the user edits it
watch(
  () => [ex.content, ex.format],
  () => {
    filename.value = defaultName()
  },
)
watch(file, async (f) => {
  done.value = null
  error.value = ''
  const head = f ? new Uint8Array(await f.slice(0, 5).arrayBuffer()) : null
  format.value = head && String.fromCharCode(...head) === 'PGDMP' ? 'custom' : 'plain'
})

type Flags<T> = { [K in keyof T]: T[K] extends boolean ? K : never }[keyof T]
interface Check<T> {
  key: Flags<T>
  label: string
  flag: string
  disabled?: boolean
}

const exportChecks = computed((): Check<typeof ex>[] => {
  const noData = ex.content === 'schema'
  const noDdl = ex.content === 'data'
  if (props.dialect === 'postgres')
    return [
      { key: 'clean', label: 'DROP objects before creating them', flag: '--clean --if-exists', disabled: noDdl },
      ...(props.schema ? [] : [{ key: 'create' as const, label: 'Include CREATE DATABASE', flag: '--create', disabled: noDdl }]),
      { key: 'noOwner', label: 'Skip ownership (ALTER … OWNER TO)', flag: '--no-owner' },
      { key: 'noPrivileges', label: 'Skip privileges (GRANT / REVOKE)', flag: '--no-privileges' },
    ]
  if (props.dialect === 'mariadb')
    return [
      { key: 'clean', label: 'DROP TABLE before CREATE TABLE', flag: '--add-drop-table', disabled: noDdl },
      { key: 'create', label: 'Include CREATE DATABASE and USE', flag: '--databases', disabled: noDdl },
      { key: 'routines', label: 'Procedures and functions', flag: '--routines', disabled: noDdl },
      { key: 'events', label: 'Events', flag: '--events', disabled: noDdl },
      { key: 'triggers', label: 'Triggers', flag: '--triggers', disabled: noDdl },
      { key: 'completeInsert', label: 'Column names in INSERT', flag: '--complete-insert', disabled: noData },
      { key: 'rowInserts', label: 'One INSERT per row', flag: '--skip-extended-insert', disabled: noData },
      { key: 'singleTransaction', label: 'Consistent snapshot without locking (InnoDB)', flag: '--single-transaction' },
    ]
  return []
})

const importChecks = computed((): Check<typeof im>[] => {
  const out: Check<typeof im>[] = []
  if (props.dialect === 'postgres' && format.value === 'custom') {
    out.push(
      { key: 'clean', label: 'DROP objects before recreating them', flag: '--clean --if-exists', disabled: im.content === 'data' },
      { key: 'noOwner', label: 'Skip ownership', flag: '--no-owner' },
      { key: 'noPrivileges', label: 'Skip privileges', flag: '--no-privileges' },
    )
    if (props.schema) out.push({ key: 'onlySchema', label: `Only restore schema ${props.schema}`, flag: '--schema' })
  }
  if (props.dialect === 'postgres')
    out.push({ key: 'singleTransaction', label: 'In a single transaction (all or nothing)', flag: '--single-transaction' })
  out.push({ key: 'stopOnError', label: 'Stop at the first error', flag: stopFlag.value })
  return out
})

const formatHint = computed(() => {
  if (!file.value) return props.dialect === 'postgres' ? 'SQL script, or custom archive made by pg_dump -Fc' : 'SQL script'
  if (props.dialect === 'postgres')
    return format.value === 'custom' ? 'Custom archive: restored with pg_restore' : 'SQL script: run with psql'
  return props.dialect === 'mariadb' ? 'SQL script: run with the mariadb / mysql client' : 'SQL script: run with sqlite3'
})
const stopFlag = computed(() =>
  props.dialect === 'postgres'
    ? format.value === 'custom'
      ? '--exit-on-error'
      : 'ON_ERROR_STOP=1'
    : props.dialect === 'mariadb'
      ? 'no --force'
      : '-bail',
)
const progressText = computed(() => {
  if (props.mode === 'export') return 'Exporting…'
  if (uploaded.value != null && uploaded.value < 100) return `Uploading… ${Math.floor(uploaded.value)} %`
  return 'Importing…'
})

function close(v: boolean) {
  if (!v && busy.value) return
  emit('update:modelValue', v)
}
function abort() {
  abortRun?.()
}

async function runExport() {
  store.set(exKey(), { ...ex })
  busy.value = true
  error.value = ''
  done.value = null
  const ctrl = new AbortController()
  abortRun = () => ctrl.abort()
  try {
    const res = await fetch(`/api/c/${props.connId}/export`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ db: props.db, schema: props.schema, filename: filename.value, ...ex }),
      signal: ctrl.signal,
    })
    const data = await res.json().catch(() => ({ error: res.statusText }))
    if (res.status === 401) notifyUnauthorized()
    if (!res.ok) throw new Error(data.error || res.statusText)
    const a = document.createElement('a')
    a.href = `/api/exports/${data.token}`
    a.download = data.name
    document.body.appendChild(a)
    a.click()
    a.remove()
    done.value = { ok: true, message: `Exported ${data.name} (${size(data.size)}).`, output: data.output || '' }
  } catch (e) {
    if (!ctrl.signal.aborted) error.value = (e as Error).message
  } finally {
    busy.value = false
    abortRun = null
  }
}

function runImport() {
  const f = file.value
  if (!f) return
  store.set(imKey(), { ...im })
  busy.value = true
  error.value = ''
  done.value = null
  uploaded.value = 0
  const params: Record<string, string> = { db: props.db, schema: props.schema || '', format: format.value }
  for (const [k, v] of Object.entries(im)) params[k] = typeof v === 'boolean' ? (v ? '1' : '') : v
  // XMLHttpRequest rather than fetch: it reports the upload's progress
  const xhr = new XMLHttpRequest()
  abortRun = () => xhr.abort()
  xhr.open('POST', `/api/c/${props.connId}/import${qs(params)}`)
  xhr.setRequestHeader('content-type', 'application/octet-stream')
  xhr.upload.addEventListener('progress', (e) => {
    if (e.lengthComputable) uploaded.value = (e.loaded / e.total) * 100
  })
  const finish = () => {
    busy.value = false
    uploaded.value = null
    abortRun = null
  }
  xhr.addEventListener('load', () => {
    finish()
    let data: { ok?: boolean; output?: string; error?: string } = {}
    try {
      data = JSON.parse(xhr.responseText)
    } catch {
      data = { error: xhr.statusText || 'Import failed' }
    }
    if (xhr.status === 401) notifyUnauthorized()
    if (xhr.status >= 400) {
      error.value = data.error || xhr.statusText
      return
    }
    done.value = data.ok
      ? { ok: true, message: `Imported ${f.name} into ${targetLabel.value}.`, output: data.output || '' }
      : { ok: false, message: 'The import failed:', output: data.output || '' }
    // even a failed import may have changed something (without a single transaction)
    emit('imported')
  })
  xhr.addEventListener('error', () => {
    finish()
    error.value = 'The upload failed'
  })
  xhr.addEventListener('abort', () => {
    finish()
    error.value = 'Cancelled'
  })
  xhr.send(f)
}

function size(n: number) {
  if (n < 1024) return `${n} B`
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`
  if (n < 1024 ** 3) return `${(n / 1024 / 1024).toFixed(1)} MB`
  return `${(n / 1024 ** 3).toFixed(2)} GB`
}
</script>

<style scoped>
.flag {
  margin-left: 8px;
  font-size: 11px;
  opacity: 0.55;
}
.output {
  white-space: pre-wrap;
  word-break: break-word;
  font-size: 12px;
  max-height: 240px;
  overflow: auto;
}
</style>
