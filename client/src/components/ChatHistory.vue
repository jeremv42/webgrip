<template>
  <v-dialog v-model="open" max-width="640" scrollable>
    <v-card>
      <v-card-title class="d-flex align-center ga-2 pt-3">
        <span class="text-body-1">Chat history</span>
        <v-spacer />
        <v-btn icon="mdi-close" size="small" variant="text" title="Close" @click="open = false" />
      </v-card-title>
      <v-card-text>
        <v-text-field
          v-model="q"
          prepend-inner-icon="mdi-magnify"
          placeholder="Search in titles, messages, SQL and results"
          variant="outlined"
          density="compact"
          clearable
          hide-details
          class="mb-3"
        />
        <div v-if="error" class="text-error text-body-2">{{ error }}</div>
        <v-list v-else-if="items.length" density="compact" lines="two">
          <v-list-item
            v-for="h in items"
            :key="h.id"
            prepend-icon="mdi-message-text-outline"
            :title="h.title"
            :subtitle="subtitle(h)"
            :disabled="!connIds.includes(h.connId)"
            @click="emit('restore', h.id)"
          />
        </v-list>
        <div v-else-if="!loading" class="text-medium-emphasis text-body-2">
          {{ q.trim() ? 'No conversation matches.' : 'No conversation yet.' }}
        </div>
      </v-card-text>
    </v-card>
  </v-dialog>
</template>

<script setup lang="ts">
import { onBeforeUnmount, ref, watch } from 'vue'
import { api } from '../api.ts'
import type { ChatHistoryItem } from '../../../shared/types.ts'

defineProps<{
  // the connections that still exist: a conversation of another one cannot be restored
  connIds: string[]
}>()
const open = defineModel<boolean>({ required: true })
const emit = defineEmits<{ restore: [id: string] }>()

const q = ref('')
const items = ref<ChatHistoryItem[]>([])
const loading = ref(false)
const error = ref('')
let seq = 0 // only the latest request writes the list
let timer: ReturnType<typeof setTimeout> | undefined

async function fetchList() {
  const mine = ++seq
  loading.value = true
  error.value = ''
  try {
    const list = await api.get<ChatHistoryItem[]>('/chat/history', { q: q.value.trim() })
    if (mine === seq) items.value = list
  } catch (e) {
    if (mine === seq) error.value = (e as Error).message
  } finally {
    if (mine === seq) loading.value = false
  }
}

// reloaded on each opening, and while typing (after a short pause)
watch(open, (v) => {
  if (v) void fetchList()
})
watch(q, () => {
  clearTimeout(timer)
  timer = setTimeout(fetchList, 250)
})
onBeforeUnmount(() => clearTimeout(timer))

function subtitle(h: ChatHistoryItem) {
  const when = new Date(h.updatedAt).toLocaleString()
  const count = `${h.messageCount} message${h.messageCount === 1 ? '' : 's'}`
  return `${h.connName} · ${when} · ${count}`
}
</script>
