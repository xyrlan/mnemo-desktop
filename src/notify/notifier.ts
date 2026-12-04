import { createStore, type StoreApi } from 'zustand/vanilla'
import type { AgentEvent } from '../agents/events'
import type { PolledMove } from '../fleet/create'
import type { RepoNode } from '../fleet/types'
import { alertFor, alertOf, cardKey, onScreen, placeOf, quietPrompt, type Alert, type Shown } from './decide'

/** A card in the stack: one per `key` (a dispatched child's worktree, else a session), the newest
 *  alert about it. A newer alert keeps the card's `id`, so the stack updates it in place. */
/** `unopened`: its click found nothing to open (its figure is on no deck or dock yet), so it
 *  stayed, saying so. */
export type Card = Alert & { id: number; key: string; unopened?: true }

export type Cards = { cards: Card[] }

/** Everything the notifier reads or does outside itself, so tests drive it without Tauri. */
export type NotifierDeps = {
  subscribe(cb: (e: AgentEvent) => void): () => void
  /** What polling saw move that no hook told of: the only news where there are no hooks. And
   *  what a pane reported of its session (`reported`), the news wherever a pane reports. */
  polled(cb: (m: PolledMove) => void): () => void
  /** Whether session `sessionId`'s pane reports where it is (`FleetHandle.reported`). */
  reported(sessionId: string): boolean
  repos(): readonly RepoNode[]
  /** The session on screen (`shownSession`), or null. */
  shown(): Shown | null
  focused(): boolean
  /** Calls `cb` when the session on screen or the window's focus may have changed. */
  onLook(cb: () => void): () => void
  native(title: string, body: string): Promise<void>
  sound(): void
  /** Opens session `sessionId` (working in `worktree`) in the Nexus: its figure's drawer tab
   *  (`openFigure`). False when there was nothing to open. */
  open(sessionId: string, worktree: string | null): boolean
  now(): number
}

/** At most this many cards; the oldest goes first. */
export const MAX_CARDS = 4
/** A finished turn's card leaves on its own after this; an ask stays until it is answered. */
export const DONE_TTL_MS = 20_000
/** Two alerts closer than this chime once. */
export const SOUND_GAP_MS = 1_500
/** After a chime and a native notification about a card's key, what follows within this only
 *  updates the card: another finished turn, or the same ask again. A new ask still tells you. */
export const COALESCE_MS = 60_000

export type Notifier = {
  cards: StoreApi<Cards>
  /** The card was clicked: its session opens in the Nexus, and the card goes. When it cannot
   *  open, the card stays, marked `unopened`. */
  open(id: number): void
  dismiss(id: number): void
  stop(): void
}

/**
 * Tells you when an agent finishes its turn or starts waiting on you, unless you are looking at
 * it (the window has focus and the Nexus drawer shows it): a card in the stack and a short sound, and
 * a native notification when the window is not focused — with focus, the card already says it.
 *
 * A turn no person started (`quietPrompt`: a child's report card, a wake, a sweep, a peer message,
 * a background task of its own finishing) tells nothing when it ends: the sidebar still marks its
 * worktree unread. Those prompts leave the card alone too, since nobody answered it. An ask in
 * such a turn still tells you.
 *
 * Hooks are heard only on macOS and Linux, and never from a dispatched child; polling hears the
 * rest, up to a poll late. Where both hear a move, the fleet passes on only the first: a poll
 * finds the agent already where the hook put it. A poll that lands just before the hook is the
 * one race, and the hook then only updates the card the poll made.
 *
 * A session whose pane reports where it is (Claude Code's own OSC 7501) is told by its reports
 * alone, on every system: they say whether it asks a permission or a question, where a hook's
 * words only suggest it. Its hooks still say which prompts nobody sent.
 */
export function createNotifier(deps: NotifierDeps): Notifier {
  const cards = createStore<Cards>(() => ({ cards: [] }))
  const timers = new Map<number, ReturnType<typeof setTimeout>>()
  let nextId = 1
  let lastSound = -Infinity
  // Per session, what started the running turn: a person (or someone unknown), or only prompts
  // nobody sent. No entry: the turn began before the app heard it, so it counts as a person's.
  const quiet = new Map<string, boolean>()
  // Per card key, when it last chimed, what it said, and whether a poll (which has no words for an
  // ask) said it.
  const told = new Map<string, { at: number; kind: Alert['kind']; message: string; polled: boolean }>()

  // One store update per change: a card replaced in place never leaves the stack in between.
  const set = (next: Card[]) => {
    for (const c of cards.getState().cards) if (!next.includes(c)) clearTimeout(timers.get(c.id)), timers.delete(c.id)
    cards.setState({ cards: next })
  }
  const drop = (keep: (c: Card) => boolean) => {
    const before = cards.getState().cards
    const after = before.filter(keep)
    if (after.length !== before.length) set(after)
  }
  const dismiss = (id: number) => drop((c) => c.id !== id)

  const at = () => ({ focused: deps.focused(), shown: deps.shown() })

  const onEvent = (e: AgentEvent) => {
    const repos = deps.repos()
    const key = cardKey(e.sessionId, placeOf(e.cwd, repos)?.path ?? null, repos)
    if (e.kind === 'prompt' && quietPrompt(e.message)) {
      if (!quiet.has(e.sessionId)) quiet.set(e.sessionId, true)
      return
    }
    // A person's prompt asks something new: its answer is news again.
    if (e.kind === 'prompt') quiet.set(e.sessionId, false), told.delete(key)
    if (e.kind === 'end') quiet.delete(e.sessionId)
    // It moved on — you answered it, it resumed (maybe as a new session in the same tree), or it
    // is gone: what its card said is no longer so.
    if (e.kind === 'prompt' || e.kind === 'start') return drop((c) => c.key !== key)
    if (e.kind === 'end') return drop((c) => c.sessionId !== e.sessionId)
    if (e.kind === 'stop') {
      const leave = quiet.get(e.sessionId) === true
      quiet.delete(e.sessionId)
      if (leave) return
    }
    if (deps.reported(e.sessionId)) return
    const alert = alertFor(e, repos)
    if (alert) tell(alert, key, false)
  }

  const onPolled = (m: PolledMove) => {
    const repos = deps.repos()
    const key = cardKey(m.sessionId, placeOf(m.cwd, repos)?.path ?? null, repos)
    // Back at work: what its card said is no longer so, and its next finish is news again.
    if (m.state === 'working') return told.delete(key), drop((c) => c.key !== key)
    // A child's finish is its parent's news, in the report card it gets; a turn a quiet prompt
    // started (a hook said so) tells nothing — its stop hook, still on its way, says the rest.
    if (m.state === 'done' && (m.child || quiet.get(m.sessionId) === true)) return
    // Done after an ask, with no work seen between: it was answered between two polls, as a
    // person's prompt would have said.
    if (m.state === 'done' && told.get(key)?.kind !== 'done') told.delete(key)
    // A reported error or login wait is no permission: the report's own words say what it is.
    const kind = m.state === 'done' ? 'done' : (m.waitingFor ?? (m.reported ? 'question' : 'permission'))
    const message = m.ask && kind === 'permission' ? `Needs your permission: ${m.ask}` : m.ask
    // A report says as much as a hook would, and more.
    tell(alertOf({ sessionId: m.sessionId, cwd: m.cwd, kind, message, at: m.at }, repos), key, !m.reported)
  }

  const tell = (alert: Alert, key: string, polled: boolean) => {
    const where = at()
    if (onScreen(alert, where)) return
    const before = cards.getState().cards.find((c) => c.key === key)
    // A hook's card says more than a poll's about the same thing.
    if (polled && before?.kind === alert.kind) return
    const card: Card = { ...alert, id: before?.id ?? nextId++, key }
    const next = [...cards.getState().cards.filter((c) => c.key !== key), card].slice(-MAX_CARDS)
    set(next)
    if (card.kind === 'done') timers.set(card.id, setTimeout(() => dismiss(card.id), DONE_TTL_MS))
    const now = deps.now()
    const last = told.get(key)
    const same = last?.kind === card.kind && (last.message === card.message || last.polled || polled)
    if (last && now - last.at < COALESCE_MS && (card.kind === 'done' || same)) return
    told.set(key, { at: now, kind: card.kind, message: card.message, polled })
    if (now - lastSound >= SOUND_GAP_MS) {
      lastSound = now
      deps.sound()
    }
    if (!where.focused) void deps.native(card.repo && card.repo !== card.name ? `${card.repo} · ${card.name}` : card.name, card.message).catch((err) => console.warn('notify: no native notification', err))
  }

  // What is on screen with focus is no longer news.
  const onLook = () => {
    const now = at()
    drop((c) => !onScreen(c, now))
  }

  const offs = [deps.subscribe(onEvent), deps.polled(onPolled), deps.onLook(onLook)]

  return {
    cards,
    dismiss,
    open(id) {
      const card = cards.getState().cards.find((c) => c.id === id)
      if (!card) return
      if (deps.open(card.sessionId, card.worktree)) return dismiss(id)
      // Nothing opened: the card stays, and says why, rather than leave with nothing to show.
      set(cards.getState().cards.map((c) => (c.id === id ? { ...c, unopened: true } : c)))
    },
    stop() {
      offs.forEach((off) => off())
      drop(() => false)
    },
  }
}
