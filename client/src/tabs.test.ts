// @vitest-environment happy-dom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { closeTab, flushTabs, loadTabs, newTab, queueSaveTabs, type TabState } from './tabs.ts'

const tab = (id: string, name = id, sql = '', db: string | null = null, schema: string | null = null) => ({ id, name, sql, db, schema })

// the server: answers GET with `saved` (null: none) and records the PUTs
function stubServer(saved: unknown = null, status = 200) {
  const fetch = vi.fn(async (_url: string, init?: RequestInit) => {
    if (init?.method === 'PUT') return new Response(JSON.stringify({ ok: true }), { status: 200 })
    return new Response(JSON.stringify(saved), { status })
  })
  vi.stubGlobal('fetch', fetch)
  return fetch
}

const onError = vi.fn()

beforeEach(() => {
  vi.useFakeTimers()
})
afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
  localStorage.clear()
  onError.mockReset()
})

describe('newTab', () => {
  it('numbers consoles after the highest one in use', () => {
    expect(newTab([]).name).toBe('Console 1')
    expect(newTab([tab('a', 'Console 1'), tab('b', 'Console 4'), tab('c', 'mine')]).name).toBe('Console 5')
    const t = newTab([], { sql: 'select 1', db: 'app', schema: 'public' })
    expect(t).toMatchObject({ sql: 'select 1', db: 'app', schema: 'public' })
    expect(t.id).not.toBe(newTab([]).id)
  })
})

describe('loadTabs', () => {
  it('loads the tabs saved on the server, per connection', async () => {
    const saved: TabState = { tabs: [tab('a', 'A', 'x', 'shop', 'sales'), tab('b', 'B', 'y')], active: 'b' }
    const fetch = stubServer(saved)
    expect(await loadTabs('c1')).toEqual(saved)
    expect(fetch).toHaveBeenCalledWith('/api/editors/c1', expect.objectContaining({ method: 'GET' }))
  })

  it('repairs a missing active tab', async () => {
    stubServer({ tabs: [tab('a')], active: 'gone' })
    expect((await loadTabs('c1')).active).toBe('a')
  })

  it('keeps the tabs the browser had before they were saved on the server', async () => {
    stubServer(null)
    localStorage.setItem('webgrip.tabs.c1', JSON.stringify({ tabs: [{ id: 'a', name: 'A', sql: 'x' }], active: 'a' }))
    expect(await loadTabs('c1')).toEqual({ tabs: [tab('a', 'A', 'x')], active: 'a' })
  })

  it('starts with one tab holding the text of the single-editor version', async () => {
    stubServer(null)
    localStorage.setItem('webgrip.sql.c1', JSON.stringify('select 1'))
    const s = await loadTabs('c1')
    expect(s.tabs).toEqual([{ id: s.active, name: 'Console 1', sql: 'select 1', db: null, schema: null }])
  })

  it('falls back to the browser when the server cannot be read, and ignores a broken saved state', async () => {
    stubServer({ tabs: [] }, 500)
    localStorage.setItem('webgrip.tabs.c1', JSON.stringify({ tabs: [tab('a')], active: 'a' }))
    expect((await loadTabs('c1')).tabs).toEqual([tab('a')])
    stubServer({ tabs: [] })
    localStorage.clear()
    expect((await loadTabs('c1')).tabs).toHaveLength(1)
  })
})

describe('queueSaveTabs / flushTabs', () => {
  const state: TabState = { tabs: [tab('a', 'A', 'select 1', 'shop', null)], active: 'a' }

  it('sends the tabs of a connection after a pause, once for a burst of changes', async () => {
    const fetch = stubServer()
    queueSaveTabs('c1', state, onError)
    queueSaveTabs('c1', { ...state, tabs: [tab('a', 'A', 'select 2', 'shop', null)] }, onError)
    expect(fetch).not.toHaveBeenCalled()
    await vi.advanceTimersByTimeAsync(500)
    expect(fetch).toHaveBeenCalledOnce()
    expect(fetch).toHaveBeenCalledWith(
      '/api/editors/c1',
      expect.objectContaining({ method: 'PUT', body: JSON.stringify({ tabs: [tab('a', 'A', 'select 2', 'shop', null)], active: 'a' }) }),
    )
  })

  it('sends the pending tabs at once on flush, and nothing twice', async () => {
    const fetch = stubServer()
    queueSaveTabs('c1', state, onError)
    await flushTabs()
    await vi.advanceTimersByTimeAsync(1000)
    expect(fetch).toHaveBeenCalledOnce()
  })

  it('keeps the request alive when the page unloads', () => {
    const fetch = stubServer()
    queueSaveTabs('c1', state, onError)
    void flushTabs(true)
    expect(fetch).toHaveBeenCalledWith('/api/editors/c1', expect.objectContaining({ method: 'PUT', keepalive: true }))
  })

  it('reports a failed save', async () => {
    vi.stubGlobal('fetch', async () => new Response(JSON.stringify({ error: 'Unknown connection' }), { status: 404 }))
    queueSaveTabs('c1', state, onError)
    await flushTabs()
    expect(onError).toHaveBeenCalledWith(expect.objectContaining({ message: 'Unknown connection' }))
  })
})

describe('closeTab', () => {
  const state = { tabs: [tab('a'), tab('b'), tab('c')], active: 'b' }
  it('activates the next tab, or the previous one at the end', () => {
    expect(closeTab(state, 'b')).toEqual({ tabs: [tab('a'), tab('c')], active: 'c' })
    expect(closeTab({ ...state, active: 'c' }, 'c').active).toBe('b')
  })
  it('keeps the active tab when closing another one', () => {
    expect(closeTab(state, 'a')).toEqual({ tabs: [tab('b'), tab('c')], active: 'b' })
  })
  it('replaces the last tab with an empty one', () => {
    const s = closeTab({ tabs: [tab('a', 'Console 3', 'x')], active: 'a' }, 'a')
    expect(s.tabs).toEqual([{ id: s.active, name: 'Console 1', sql: '', db: null, schema: null }])
  })
})
