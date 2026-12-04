import { sampleWorld } from './sample'
import { createSeen, looking, NOBODY, SETTLE_MS, type Look } from './seen'
import { sessionOf } from './store'
import type { Session, SessionState, World } from './types'

// Two sessions of the sample, `a` and `b`, in a world of their own: the tracker is handed worlds
// one after another as a source would, `t` ms after the first.
const sample = sampleWorld()
const [A, B] = sample.sessions.filter((s) => s.role === 'parent' && s.live)
const T0 = sample.at

function worldAt(t: number, states: { a?: SessionState; b?: SessionState }, source: World['source'] = 'live'): World {
  const sessions: Session[] = []
  if (states.a) sessions.push({ ...A, state: states.a, unseen: false })
  if (states.b) sessions.push({ ...B, state: states.b, unseen: false })
  return { ...sample, source, at: T0 + t, sessions, pending: [] }
}

const LATER = SETTLE_MS + 1_000

/** A tracker whose look is whatever `look.now` holds. */
function tracker(start: Look = NOBODY) {
  const look = { now: start }
  return { seen: createSeen(() => look.now), look }
}

const unseen = (w: World, s: Session) => sessionOf(w, s.id)?.unseen

describe('looking', () => {
  const w = worldAt(0, { a: 'idle', b: 'idle' })

  test('is the window with focus and the session on Console’s stage', () => {
    expect(looking(w, A, { focused: true, staged: A.id })).toBe(true)
  })

  test('a session not on stage is not seen', () => {
    expect(looking(w, A, { focused: true, staged: B.id })).toBe(false)
    expect(looking(w, A, { focused: true, staged: null })).toBe(false)
  })

  test('a session on stage while the window has no focus is not seen', () => {
    expect(looking(w, A, { focused: false, staged: A.id })).toBe(false)
  })

  test('a session peeked at over the stage is seen, as the one on stage still is', () => {
    expect(looking(w, A, { focused: true, staged: B.id, peeked: A.id })).toBe(true)
    expect(looking(w, B, { focused: true, staged: B.id, peeked: A.id })).toBe(true)
    expect(looking(w, A, { focused: true, staged: B.id, peeked: A.short })).toBe(true)
  })

  test('a peek while the window has no focus is not', () => {
    expect(looking(w, A, { focused: false, staged: B.id, peeked: A.id })).toBe(false)
    expect(looking(w, A, { focused: true, staged: B.id, peeked: null })).toBe(false)
  })

  test('the stage may name it by its short id', () => {
    expect(looking(w, A, { focused: true, staged: A.short })).toBe(true)
  })
})

describe('a turn that ends', () => {
  test('while the session is not on stage leaves the mark', () => {
    const { seen } = tracker({ focused: true, staged: B.id })
    seen.world(worldAt(0, { a: 'working', b: 'idle' }))
    const w = seen.world(worldAt(LATER, { a: 'idle', b: 'idle' }))
    expect(unseen(w, A)).toBe(true)
    expect(unseen(w, B)).toBe(false)
  })

  test('while it is on stage but the window has no focus leaves the mark', () => {
    const { seen } = tracker({ focused: false, staged: A.id })
    seen.world(worldAt(0, { a: 'working' }))
    expect(unseen(seen.world(worldAt(LATER, { a: 'idle' })), A)).toBe(true)
  })

  test('while it is on stage with focus leaves no mark', () => {
    const { seen } = tracker({ focused: true, staged: A.id })
    seen.world(worldAt(0, { a: 'working' }))
    const w = seen.world(worldAt(LATER, { a: 'idle' }))
    expect(unseen(w, A)).toBe(false)
  })

  test('from a question answered between two reads leaves the mark too', () => {
    const { seen } = tracker()
    seen.world(worldAt(0, { a: 'need' }))
    expect(unseen(seen.world(worldAt(LATER, { a: 'idle' })), A)).toBe(true)
  })

  test('into a pull request left open, or a stall, is marked as well', () => {
    const { seen } = tracker()
    seen.world(worldAt(0, { a: 'working', b: 'working' }))
    const w = seen.world(worldAt(LATER, { a: 'ready', b: 'stalled' }))
    expect(unseen(w, A)).toBe(true)
    expect(unseen(w, B)).toBe(true)
  })

  test('into a session that has ended is not: it is no one’s turn', () => {
    const { seen } = tracker()
    seen.world(worldAt(0, { a: 'working' }))
    expect(unseen(seen.world(worldAt(LATER, { a: 'ended' })), A)).toBe(false)
  })

  test('a session that only asks has not ended its turn', () => {
    const { seen } = tracker()
    seen.world(worldAt(0, { a: 'working' }))
    expect(unseen(seen.world(worldAt(LATER, { a: 'need' })), A)).toBe(false)
  })
})

describe('the mark', () => {
  test('goes when the session is looked at, and only then', () => {
    const { seen, look } = tracker()
    seen.world(worldAt(0, { a: 'working' }))
    seen.world(worldAt(LATER, { a: 'idle' }))
    // time passing clears nothing
    expect(unseen(seen.world(worldAt(LATER + 3_600_000, { a: 'idle' })), A)).toBe(true)
    // on stage, but the window is elsewhere
    look.now = { focused: false, staged: A.id }
    expect(seen.look()).toBeNull()
    look.now = { focused: true, staged: A.id }
    const w = seen.look()
    expect(w && unseen(w, A)).toBe(false)
    // and it does not come back by itself
    look.now = NOBODY
    expect(unseen(seen.world(worldAt(LATER + 3_700_000, { a: 'idle' })), A)).toBe(false)
  })

  test('goes when the session is peeked at over another one on stage', () => {
    const { seen, look } = tracker({ focused: true, staged: B.id })
    seen.world(worldAt(0, { a: 'working', b: 'idle' }))
    expect(unseen(seen.world(worldAt(LATER, { a: 'idle', b: 'idle' })), A)).toBe(true)
    look.now = { focused: true, staged: B.id, peeked: A.id }
    const w = seen.look()
    expect(w && unseen(w, A)).toBe(false)
  })

  test('is hidden while the session works again, and shows when that turn ends too', () => {
    const { seen } = tracker()
    seen.world(worldAt(0, { a: 'working' }))
    seen.world(worldAt(LATER, { a: 'idle' }))
    expect(unseen(seen.world(worldAt(LATER + 1, { a: 'working' })), A)).toBe(false)
    expect(unseen(seen.world(worldAt(LATER + 2, { a: 'idle' })), A)).toBe(true)
  })

  test('goes when the session ends or leaves the world', () => {
    const { seen } = tracker()
    seen.world(worldAt(0, { a: 'working', b: 'working' }))
    seen.world(worldAt(LATER, { a: 'idle', b: 'idle' }))
    seen.world(worldAt(LATER + 1, { a: 'ended' }))
    const w = seen.world(worldAt(LATER + 2, { a: 'idle', b: 'idle' }))
    expect(unseen(w, A)).toBe(false)
    expect(unseen(w, B)).toBe(false)
  })

  test('hands back the same world and sessions when nothing is marked', () => {
    const { seen } = tracker()
    const w = worldAt(0, { a: 'idle', b: 'working' })
    expect(seen.world(w)).toBe(w)
  })

  test('marks the same session object each time the same world comes back', () => {
    const { seen } = tracker()
    seen.world(worldAt(0, { a: 'working' }))
    const w = worldAt(LATER, { a: 'idle' })
    expect(sessionOf(seen.world(w), A.id)).toBe(sessionOf(seen.world(w), A.id))
  })
})

describe('at startup and restore', () => {
  test('nothing already over is marked', () => {
    const { seen } = tracker()
    const w = seen.world(worldAt(0, { a: 'idle', b: 'ready' }))
    expect(w.sessions.every((s) => !s.unseen)).toBe(true)
  })

  test('what the first reads settle from is no turn that ended', () => {
    const { seen } = tracker()
    seen.world(worldAt(0, { a: 'working' }))
    expect(unseen(seen.world(worldAt(SETTLE_MS - 1, { a: 'idle' })), A)).toBe(false)
  })

  test('a session first seen after the start, already over, is not marked', () => {
    const { seen } = tracker()
    seen.world(worldAt(0, { a: 'idle' }))
    expect(unseen(seen.world(worldAt(LATER, { a: 'idle', b: 'idle' })), B)).toBe(false)
  })

  test('another source starts over: its first world marks nothing, and old marks go', () => {
    const { seen } = tracker()
    seen.world(worldAt(0, { a: 'working' }))
    seen.world(worldAt(LATER, { a: 'idle' }))
    const w = seen.world(worldAt(LATER + 1, { a: 'idle' }, 'sample'))
    expect(unseen(w, A)).toBe(false)
    // and its own first reads settle as well
    expect(unseen(seen.world(worldAt(LATER + 2, { a: 'working' }, 'sample')), A)).toBe(false)
    expect(unseen(seen.world(worldAt(LATER + 3, { a: 'idle' }, 'sample')), A)).toBe(false)
  })

  test('a source that marks a session itself (the sample) is believed at first sight', () => {
    const { seen } = tracker()
    const w = worldAt(0, { a: 'idle', b: 'idle' })
    const marked = seen.world({ ...w, sessions: w.sessions.map((s) => (s.id === A.id ? { ...s, unseen: true } : s)) })
    expect(unseen(marked, A)).toBe(true)
    expect(unseen(marked, B)).toBe(false)
  })
})
