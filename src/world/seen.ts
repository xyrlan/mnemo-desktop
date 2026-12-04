// Which turns ended while nobody looked. A session whose turn ended while the maintainer was on
// another one is marked `unseen` until it is looked at; one read an hour ago is not. Both are
// `idle`, and without the mark both would sit in the roster's "Your turn" band, below every
// session still working.
//
// The mark is cleared by looking (`looking`), never by time passing. It is kept here, in the
// app, from what it saw the world do while it ran: a session first seen with its turn already
// over is never marked, so nothing that was so at startup, or when a source starts again, is
// news. It does not survive a restart: while the app is closed nothing can tell a turn that
// ended unread from one the maintainer read in a terminal outside it.
//
// A turn nobody started (a child's report card, a wake, a sweep: the notifier's `quietPrompt`)
// leaves the mark like any other. The notifier keeps quiet about those because a chime and a
// card interrupt; this mark interrupts nothing, and such a turn still said something new — a
// parent's word on its child's report is exactly what the maintainer has not read. It also
// keeps the mark the same on every system: which prompts nobody sent is known only from hooks,
// and Windows and dispatched children have none.

import { sessionOf } from './store'
import type { Session, SessionState, World } from './types'

/** What the maintainer is looking at. */
export interface Look {
  /** The app's window has focus. */
  focused: boolean
  /** The session on Console's stage (an id or a short id), or null when Console is not the view
   *  or its stage is empty. */
  staged: string | null
  /** The session peeked at over Console's stage (`route.peek`), or null when there is no peek. */
  peeked?: string | null
}

export const NOBODY: Look = { focused: false, staged: null }

/** Whether the maintainer is looking at `s`: the window has focus and `s` is on Console's stage,
 *  or peeked at over it (as herdr-app counts a peek). The one place that says what looking is. */
export function looking(world: World, s: Session, look: Look): boolean {
  const names = (id: string | null | undefined) => !!id && sessionOf(world, id)?.id === s.id
  return look.focused && (names(look.staged) || names(look.peeked))
}

/** A session's turn is over and it waits on nobody: where the mark shows. */
const OVER: ReadonlySet<SessionState> = new Set(['idle', 'ready', 'stalled'])

/** Its turn ended between two worlds: it was acting (or asking) and now it is over. */
const ended = (was: SessionState, now: SessionState) => (was === 'working' || was === 'need') && OVER.has(now)

/** What the first worlds of a source say is how it found things, not what changed: the live
 *  world comes together over its first reads (the fleet, the hosted terminals, the feed), and a
 *  state it settles from in that time is no turn that ended. */
export const SETTLE_MS = 10_000

export interface Seen {
  /** A world as its source made it: the same world with what was not seen marked. */
  world(world: World): World
  /** The look may have changed: the last world with its marks again, or null when no mark went. */
  look(): World | null
}

/** Keeps the marks for the worlds handed to it, reading what is looked at from `look`. */
export function createSeen(look: () => Look): Seen {
  let source: World['source'] | null = null
  let since = 0
  let was = new Map<string, SessionState>()
  const unseen = new Set<string>()
  let last: World | null = null
  // A session's marked copy, kept so a world handed over again draws the same objects.
  const marked = new WeakMap<Session, Session>()

  /** Drops the marks of what is looked at, what ended and what left. True when one went. */
  const clear = (world: World, at: Look): boolean => {
    let went = false
    for (const id of unseen) {
      const s = sessionOf(world, id)
      if (s && s.state !== 'ended' && !looking(world, s, at)) continue
      unseen.delete(id)
      went = true
    }
    return went
  }

  const mark = (world: World): World => {
    let changed = false
    const sessions = world.sessions.map((s) => {
      const u = unseen.has(s.id) && OVER.has(s.state)
      if (u === s.unseen) return s
      changed = true
      let copy = marked.get(s)
      if (!copy) marked.set(s, (copy = { ...s, unseen: u }))
      return copy
    })
    return changed ? { ...world, sessions } : world
  }

  return {
    world(world) {
      // Another source is another start: nothing it says at first is news.
      if (world.source !== source) {
        source = world.source
        since = world.at
        was = new Map()
        unseen.clear()
      }
      const settling = world.at - since < SETTLE_MS
      const now = new Map<string, SessionState>()
      for (const s of world.sessions) {
        const before = was.get(s.id)
        // First sight: only what the source itself marks (the sample does; the live world never).
        // A turn that ended under the maintainer's eyes is cleared at once, below.
        if (before === undefined ? s.unseen : !settling && ended(before, s.state)) unseen.add(s.id)
        now.set(s.id, s.state)
      }
      was = now
      clear(world, look())
      last = world
      return mark(world)
    },
    look() {
      if (!last || !clear(last, look())) return null
      return mark(last)
    },
  }
}
