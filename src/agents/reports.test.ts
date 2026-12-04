import { beforeEach, expect, test, vi } from 'vitest'

type Handler = (e: { payload: unknown }) => void
const listeners: Array<{ name: string; handler: Handler; unlisten: ReturnType<typeof vi.fn> }> = []
let release: (() => void) | undefined
vi.mock('@tauri-apps/api/event', () => ({
  listen: (name: string, handler: Handler) => {
    const unlisten = vi.fn()
    listeners.push({ name, handler, unlisten })
    return new Promise<() => void>((resolve) => {
      release = () => resolve(unlisten)
    })
  },
}))

import { PANE_REPORT, parsePaneReport, subscribePaneReports } from './reports'

const flush = () => new Promise((r) => setTimeout(r, 0))
// As `commands.rs` emits them: the pane and its report, `null` once it has none.
const question = { id: 7, report: { state: 'blocked', kind: 'question', msg: 'answer: Do you prefer red or blue? (Red · Blue)' } }

beforeEach(() => {
  listeners.length = 0
  release = undefined
})

test('each pane report reaches the callback, parsed, until it unsubscribes', async () => {
  const seen: unknown[] = []
  const off = subscribePaneReports((id, r) => seen.push([id, r]))
  expect(listeners.map((l) => l.name)).toEqual([PANE_REPORT])
  release!()
  await flush()
  listeners[0].handler({ payload: question })
  listeners[0].handler({ payload: { id: 7, report: null } })
  listeners[0].handler({ payload: { id: 7, report: { state: 'thinking' } } })
  expect(seen).toEqual([
    [7, question.report],
    [7, null],
  ])
  off()
  expect(listeners[0].unlisten).toHaveBeenCalledOnce()
  listeners[0].handler({ payload: question })
  expect(seen).toHaveLength(2)
})

test('unsubscribing before the listener is up still releases it, and nothing arrives', async () => {
  const cb = vi.fn()
  const off = subscribePaneReports(cb)
  off()
  listeners[0].handler({ payload: question })
  release!()
  await flush()
  expect(listeners[0].unlisten).toHaveBeenCalledOnce()
  expect(cb).not.toHaveBeenCalled()
})

test('parsePaneReport keeps every state Claude Code reports, a kind only on blocked, and refuses the rest', () => {
  expect(parsePaneReport(question)).toEqual(question)
  for (const state of ['idle', 'working', 'done', 'blocked', 'error']) expect(parsePaneReport({ id: 1, report: { state } })).toEqual({ id: 1, report: { state } })
  for (const kind of ['permission', 'question', 'auth']) expect(parsePaneReport({ id: 1, report: { state: 'blocked', kind } })?.report?.kind).toBe(kind)
  expect(parsePaneReport({ id: 1, report: { state: 'blocked', kind: 'dialog' } })).toEqual({ id: 1, report: { state: 'blocked' } })
  expect(parsePaneReport({ id: 1, report: { state: 'working', kind: 'permission', msg: 'Reading x' } })).toEqual({ id: 1, report: { state: 'working', msg: 'Reading x' } })
  expect(parsePaneReport({ id: 1, report: { state: 'done', msg: '' } })).toEqual({ id: 1, report: { state: 'done' } })
  expect(parsePaneReport({ id: 1, report: { state: 'done', msg: 3 } })).toEqual({ id: 1, report: { state: 'done' } })
  expect(parsePaneReport({ id: 1, report: null })).toEqual({ id: 1, report: null })
  expect(parsePaneReport({ id: 1, report: { state: 'clear' } })).toBeNull()
  expect(parsePaneReport({ id: 1, report: {} })).toBeNull()
  expect(parsePaneReport({ id: 1 })).toBeNull()
  expect(parsePaneReport({ id: 0, report: null })).toBeNull()
  expect(parsePaneReport({ id: 1.5, report: null })).toBeNull()
  expect(parsePaneReport({ id: '1', report: null })).toBeNull()
  expect(parsePaneReport(null)).toBeNull()
  expect(parsePaneReport('working')).toBeNull()
})
