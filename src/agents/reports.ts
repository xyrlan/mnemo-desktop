import { listen } from '@tauri-apps/api/event'

/** Emitted by `src-tauri/src/commands.rs` for every terminal pane whose program reports. */
export const PANE_REPORT = 'pty://status'

/**
 * Where the program in a terminal pane says it is: Claude Code's own OSC 7501 report, read
 * beside the PTY (`src-tauri/src/pty/screen.rs`, which says what each state was measured to
 * mean). `kind` says what a `blocked` one waits for; `msg` is what it does, asks or failed at,
 * as Claude Code words it ("approve Bash: npm test", "answer: Which file?").
 */
export type PaneReport = {
  state: 'idle' | 'working' | 'done' | 'blocked' | 'error'
  kind?: 'permission' | 'question' | 'auth'
  msg?: string
}

const STATES: ReadonlySet<string> = new Set(['idle', 'working', 'done', 'blocked', 'error'])
const KINDS: ReadonlySet<string> = new Set(['permission', 'question', 'auth'])

/** The payload as a pane id and its report (`null`: it reports nothing now), or `null` when it is
 *  not one. */
export function parsePaneReport(p: unknown): { id: number; report: PaneReport | null } | null {
  if (typeof p !== 'object' || p === null) return null
  const o = p as Record<string, unknown>
  if (typeof o.id !== 'number' || !Number.isInteger(o.id) || o.id <= 0) return null
  if (o.report === null) return { id: o.id, report: null }
  if (typeof o.report !== 'object') return null
  const r = o.report as Record<string, unknown>
  if (typeof r.state !== 'string' || !STATES.has(r.state)) return null
  const report: PaneReport = { state: r.state as PaneReport['state'] }
  if (r.state === 'blocked' && typeof r.kind === 'string' && KINDS.has(r.kind)) report.kind = r.kind as PaneReport['kind']
  if (typeof r.msg === 'string' && r.msg) report.msg = r.msg
  return { id: o.id, report }
}

/**
 * Calls `cb` with each pane's report from now on; the returned function stops it. A pane that
 * attaches (a reloaded page) is told the report standing, so nothing is missed for long; a pane
 * whose program never reports never calls it.
 */
export function subscribePaneReports(cb: (paneId: number, report: PaneReport | null) => void): () => void {
  let stopped = false
  let unlisten: (() => void) | undefined
  listen<unknown>(PANE_REPORT, (msg) => {
    if (stopped) return
    const r = parsePaneReport(msg.payload)
    if (r) cb(r.id, r.report)
  }).then(
    (u) => {
      if (stopped) u()
      else unlisten = u
    },
    (err) => console.warn('pane reports: not listening', err),
  )
  return () => {
    if (stopped) return
    stopped = true
    unlisten?.()
  }
}
