<template>
  <v-dialog :model-value="modelValue" max-width="720" @update:model-value="emit('update:modelValue', $event)">
    <v-card title="Settings">
      <v-tabs v-model="tab" density="compact" border="b">
        <v-tab value="general">General</v-tab>
        <v-tab value="connections">Connections</v-tab>
      </v-tabs>

      <v-window v-model="tab">
        <!-- General Settings -->
        <v-window-item value="general">
          <v-card-text>
            <div class="py-4">
              <h3 class="mb-4">Appearance</h3>
              <v-select
                label="Theme"
                :items="[
                  { title: 'Light', value: 'light' },
                  { title: 'Dark', value: 'dark' },
                  { title: 'Auto', value: 'auto' },
                ]"
                :model-value="currentTheme"
                @update:model-value="updateTheme"
              />
            </div>
            <div class="py-4">
              <h3 class="mb-4">Results</h3>
              <v-select v-model="maxRows" label="Rows per query" :items="[100, 500, 1000, 5000, 20000]" />
            </div>
          </v-card-text>
        </v-window-item>

        <!-- Connections Management -->
        <v-window-item value="connections">
          <v-card-text>
            <div class="d-flex justify-space-between align-center mb-4">
              <h3>Manage Connections</h3>
              <v-btn color="primary" prepend-icon="mdi-plus" size="small" @click="newConnection">Add Connection</v-btn>
            </div>

            <v-list v-if="connections.length" density="compact">
              <v-list-item v-for="conn in connections" :key="conn.id">
                <template #prepend>
                  <v-icon
                    :icon="conn.type === 'sqlite' ? 'mdi-database' : conn.type === 'mariadb' ? 'mdi-dolphin' : 'mdi-elephant'"
                    size="small"
                  />
                </template>
                <v-list-item-title>{{ conn.name }}</v-list-item-title>
                <v-list-item-subtitle v-if="conn.type === 'sqlite'">sqlite · {{ conn.database }}</v-list-item-subtitle>
                <v-list-item-subtitle v-else
                  >{{ conn.type }}{{ conn.tls?.mode && conn.tls.mode !== 'off' ? ' · TLS' : '' }}{{ conn.ssh ? ' · SSH' : '' }} ·
                  {{ conn.user }}@{{ conn.host }}:{{ conn.port || (conn.type === 'mariadb' ? 3306 : 5432) }}</v-list-item-subtitle
                >
                <template #append>
                  <v-btn icon="mdi-pencil" size="small" variant="text" @click="editConnection(conn)" />
                  <v-btn icon="mdi-delete" size="small" variant="text" color="error" @click="deleteConnection(conn.id, conn.name)" />
                </template>
              </v-list-item>
            </v-list>
            <div v-else class="text-center py-8 text-medium-emphasis">
              No connections yet.
              <v-btn variant="text" prepend-icon="mdi-plus" @click="newConnection">Add one</v-btn>
            </div>
          </v-card-text>
        </v-window-item>
      </v-window>
    </v-card>
  </v-dialog>

  <!-- Reuse ConnectionDialog for editing -->
  <ConnectionDialog v-model="showConnectionDialog" :conn="editingConnection" @saved="onConnectionSaved" @deleted="onConnectionDeleted" />
</template>

<script setup lang="ts">
import { ref, computed } from 'vue'
import { useTheme } from 'vuetify'
import { api } from '../api.ts'
import ConnectionDialog from './ConnectionDialog.vue'
import type { PublicConnection } from '../../../shared/types.ts'

const props = defineProps<{ modelValue: boolean; connections: PublicConnection[] }>()
const emit = defineEmits<{
  'update:modelValue': [boolean]
  'connection-saved': [PublicConnection]
  'connection-deleted': [string]
}>()

const maxRows = defineModel<number>('maxRows', { required: true })

const tab = ref('general')
const theme = useTheme()
const currentTheme = computed(() => {
  try {
    const stored = localStorage.getItem('webgrip.theme')
    if (stored) return stored
  } catch {}
  return 'auto'
})

function updateTheme(value: string) {
  if (value === 'auto') {
    const preferDark = matchMedia('(prefers-color-scheme: dark)').matches
    theme.change(preferDark ? 'dark' : 'light')
    try {
      localStorage.removeItem('webgrip.theme')
    } catch {}
  } else {
    theme.change(value)
    try {
      localStorage.setItem('webgrip.theme', value)
    } catch {}
  }
}

const showConnectionDialog = ref(false)
const editingConnection = ref<PublicConnection | null>(null)

function newConnection() {
  editingConnection.value = null
  showConnectionDialog.value = true
}

function editConnection(conn: PublicConnection) {
  editingConnection.value = conn
  showConnectionDialog.value = true
}

function onConnectionSaved(conn: PublicConnection) {
  emit('connection-saved', conn)
  showConnectionDialog.value = false
}

function onConnectionDeleted(id: string) {
  emit('connection-deleted', id)
  showConnectionDialog.value = false
}

async function deleteConnection(id: string, name: string) {
  if (!confirm(`Delete the connection "${name}"?`)) return
  await api.del('/connections/' + id)
  emit('connection-deleted', id)
}
</script>
