<template>
  <v-dialog :model-value="modelValue" max-width="620" @update:model-value="emit('update:modelValue', $event)">
    <v-card :title="form.id ? 'Edit connection' : 'New connection'">
      <v-card-text>
        <v-btn-toggle v-model="form.type" mandatory color="primary" variant="outlined" divided class="mb-4">
          <v-btn value="postgres" prepend-icon="mdi-elephant">PostgreSQL</v-btn>
          <v-btn value="mariadb" prepend-icon="mdi-dolphin">MariaDB / MySQL</v-btn>
          <v-btn value="sqlite" prepend-icon="mdi-database">SQLite</v-btn>
        </v-btn-toggle>
        <v-row dense>
          <v-col cols="12"><v-text-field v-model="form.name" label="Name" :placeholder="namePlaceholder" persistent-placeholder /></v-col>

          <!-- SQLite: the database is a file, read by the server -->
          <template v-if="isSqlite">
            <v-col cols="12"
              ><v-text-field
                v-model="form.database"
                label="Database file (path on the server)"
                placeholder="/path/to/database.sqlite"
                persistent-placeholder
                hint="Opened read-write; a missing file is an error, not created"
                persistent-hint
            /></v-col>
          </template>

          <template v-else>
            <v-col cols="9"><v-text-field v-model="form.host" label="Host" /></v-col>
            <v-col cols="3"
              ><v-text-field
                v-model="form.port"
                label="Port"
                :placeholder="form.type === 'mariadb' ? '3306' : '5432'"
                persistent-placeholder
            /></v-col>
            <v-col cols="6"><v-text-field v-model="form.user" label="User" /></v-col>
            <v-col cols="6">
              <v-text-field
                v-model="form.password"
                label="Password"
                type="password"
                :placeholder="form.keepPassword ? '(unchanged)' : ''"
                persistent-placeholder
                autocomplete="new-password"
              />
            </v-col>
            <v-col cols="12"><v-text-field v-model="form.database" label="Default database (optional)" /></v-col>
          </template>
        </v-row>

        <!-- SSL/TLS and SSH tunnel: server databases only -->
        <v-expansion-panels v-if="!isSqlite" variant="accordion" class="mt-2">
          <v-expansion-panel title="SSL / TLS">
            <v-expansion-panel-text>
              <v-select
                v-model="form.tls.mode"
                :items="tlsModes"
                item-title="title"
                item-value="value"
                label="Encryption"
                density="comfortable"
                hide-details
                class="mb-3"
              />
              <template v-if="form.tls.mode !== 'off'">
                <v-text-field
                  v-if="form.tls.mode === 'verify-full'"
                  v-model="form.tls.caFile"
                  label="CA certificate file (PEM, optional)"
                  placeholder="empty: the public certificate authorities"
                  persistent-placeholder
                  density="comfortable"
                  class="mb-2"
                />
                <v-row dense>
                  <v-col cols="6"
                    ><v-text-field v-model="form.tls.certFile" label="Client certificate file (PEM, optional)" density="comfortable"
                  /></v-col>
                  <v-col cols="6"
                    ><v-text-field v-model="form.tls.keyFile" label="Client key file (PEM, optional)" density="comfortable"
                  /></v-col>
                </v-row>
                <p class="text-caption text-medium-emphasis mt-1">
                  Paths are read on the server, which is where the connection is made.
                  {{ tlsHelp }}
                </p>
              </template>
            </v-expansion-panel-text>
          </v-expansion-panel>

          <v-expansion-panel title="SSH tunnel">
            <v-expansion-panel-text>
              <v-switch v-model="form.ssh.enabled" label="Connect through an SSH server" color="primary" hide-details class="mb-2" />
              <v-row v-if="form.ssh.enabled" dense>
                <v-col cols="9"><v-text-field v-model="form.ssh.host" label="SSH host" /></v-col>
                <v-col cols="3"><v-text-field v-model="form.ssh.port" label="SSH port" placeholder="22" persistent-placeholder /></v-col>
                <v-col cols="6"><v-text-field v-model="form.ssh.user" label="SSH user" /></v-col>
                <v-col cols="6">
                  <v-btn-toggle v-model="form.ssh.auth" mandatory density="compact" variant="outlined" divided color="primary" class="mb-2">
                    <v-btn value="password">Password</v-btn>
                    <v-btn value="key">Key file</v-btn>
                    <v-btn value="agent">SSH agent</v-btn>
                  </v-btn-toggle>
                </v-col>
                <v-col v-if="form.ssh.auth === 'password'" cols="12"
                  ><v-text-field
                    v-model="form.ssh.password"
                    label="SSH password"
                    type="password"
                    :placeholder="form.ssh.keepPassword ? '(unchanged)' : ''"
                    persistent-placeholder
                    autocomplete="new-password"
                /></v-col>
                <v-col v-else-if="form.ssh.auth === 'agent'" cols="12">
                  <p class="text-caption text-medium-emphasis">
                    The keys of the SSH agent running on the server (its SSH_AUTH_SOCK) are offered in turn.
                  </p>
                </v-col>
                <template v-else>
                  <v-col cols="8"
                    ><v-text-field
                      v-model="form.ssh.keyFile"
                      label="Private key file (on the server)"
                      placeholder="~/.ssh/id_ed25519"
                      persistent-placeholder
                  /></v-col>
                  <v-col cols="4"
                    ><v-text-field
                      v-model="form.ssh.password"
                      label="Passphrase"
                      type="password"
                      autocomplete="new-password"
                      placeholder="if any"
                      persistent-placeholder
                  /></v-col>
                </template>
                <v-col cols="12">
                  <div class="text-body-2">
                    <template v-if="form.ssh.hostKey">
                      Server key trusted: <span class="mono">{{ form.ssh.hostKey }}</span>
                      <v-btn size="small" variant="text" color="error" @click="form.ssh.hostKey = ''">Forget</v-btn>
                    </template>
                    <span v-else class="text-medium-emphasis">
                      The server's key is not saved yet: Test the connection, then Save to trust it.
                    </span>
                  </div>
                </v-col>
              </v-row>
            </v-expansion-panel-text>
          </v-expansion-panel>
        </v-expansion-panels>

        <v-alert v-if="status" :type="status.ok ? 'success' : 'error'" variant="tonal" class="mt-3 mono" density="compact">{{
          status.text
        }}</v-alert>
      </v-card-text>
      <v-card-actions>
        <v-btn v-if="form.id" color="error" variant="text" @click="remove">Delete</v-btn>
        <v-spacer />
        <v-btn :loading="testing" @click="test">Test</v-btn>
        <v-btn @click="emit('update:modelValue', false)">Cancel</v-btn>
        <v-btn color="primary" variant="flat" :loading="saving" @click="save">Save</v-btn>
      </v-card-actions>
    </v-card>
  </v-dialog>
</template>

<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue'
import { api } from '../api.ts'
import type { ConnectionTest, Dialect, PublicConnection, TlsMode } from '../../../shared/types.ts'

const props = defineProps<{ modelValue: boolean; conn: PublicConnection | null }>()
const emit = defineEmits<{ 'update:modelValue': [boolean]; saved: [PublicConnection]; deleted: [string] }>()

// The form as the API takes it (see ConnectionForm in shared/types.ts)
interface Form {
  id: string | null
  name: string
  type: Dialect
  host: string
  port: string | number
  user: string
  password: string
  database: string
  keepPassword: boolean
  tls: { mode: TlsMode; caFile: string; certFile: string; keyFile: string }
  ssh: {
    enabled: boolean
    host: string
    port: string | number
    user: string
    auth: 'password' | 'key' | 'agent'
    password: string
    keyFile: string
    hostKey: string
    keepPassword: boolean
  }
}

const blank = (): Form => ({
  id: null,
  name: '',
  type: 'postgres',
  host: 'localhost',
  port: '',
  user: '',
  password: '',
  database: '',
  keepPassword: false,
  tls: { mode: 'off', caFile: '', certFile: '', keyFile: '' },
  ssh: { enabled: false, host: '', port: '', user: '', auth: 'password', password: '', keyFile: '', hostKey: '', keepPassword: false },
})
const form = reactive<Form>(blank())
const status = ref<{ ok: boolean; text: string } | null>(null)
const testing = ref(false)
const saving = ref(false)

const isSqlite = computed(() => form.type === 'sqlite')
const namePlaceholder = computed(() =>
  isSqlite.value ? form.database.split(/[\\/]/).pop() || 'database file' : `${form.user || 'user'}@${form.host || 'localhost'}`,
)
const tlsModes: { title: string; value: TlsMode }[] = [
  { title: 'Off (plain connection)', value: 'off' },
  { title: 'On, certificate not checked', value: 'require' },
  { title: 'On, certificate and host name checked', value: 'verify-full' },
]
const tlsHelp = computed(() =>
  form.tls.mode === 'require'
    ? 'The connection is encrypted, but the server certificate is not checked: it does not protect against an impostor.'
    : 'The server certificate must be signed by the CA file (or a public authority) and match the host.',
)

watch(
  () => props.modelValue,
  (open) => {
    if (!open) return
    const base = blank()
    const c = props.conn
    Object.assign(form, base, c ? { ...c, port: c.port || '', password: '', keepPassword: c.hasPassword } : {})
    if (c) {
      form.tls = { ...base.tls, ...c.tls }
      form.ssh = c.ssh
        ? {
            enabled: true,
            host: c.ssh.host,
            port: c.ssh.port || '',
            user: c.ssh.user,
            auth: c.ssh.auth,
            password: '',
            keyFile: c.ssh.keyFile,
            hostKey: c.ssh.hostKey,
            keepPassword: c.ssh.hasPassword,
          }
        : base.ssh
    }
    status.value = null
  },
)

// What the API receives: the SSH block only when the tunnel is on
function payload() {
  const { ssh, ...rest } = form
  return { ...rest, ssh: ssh.enabled ? { ...ssh, enabled: undefined } : null }
}

async function test() {
  testing.value = true
  try {
    const res = await api.post<ConnectionTest>('/connections/test', payload())
    // through a tunnel, the server's key is what the test saw: it is saved with the connection
    if (res.hostKey) form.ssh.hostKey = res.hostKey
    const key = res.hostKey ? ` · server key ${res.hostKey} (saved when you save)` : ''
    status.value = { ok: true, text: res.version + key }
  } catch (e) {
    status.value = { ok: false, text: (e as Error).message }
  } finally {
    testing.value = false
  }
}
async function save() {
  saving.value = true
  try {
    emit('saved', await api.post<PublicConnection>('/connections', payload()))
    emit('update:modelValue', false)
  } catch (e) {
    status.value = { ok: false, text: (e as Error).message }
  } finally {
    saving.value = false
  }
}
async function remove() {
  if (!form.id || !confirm(`Delete the connection "${form.name}"?`)) return
  await api.del('/connections/' + form.id)
  emit('deleted', form.id)
  emit('update:modelValue', false)
}
</script>
