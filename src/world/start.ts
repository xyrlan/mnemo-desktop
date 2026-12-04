// Starts the world the page asked for, and the actions that go with it.

import { setActions } from './actions'
import { fromCapture } from './capture'
import { startLive } from './live'
import { routeStore } from './route'
import { sampleActions, sampleWorld } from './sample'
import { createSeen, type Look } from './seen'
import { worldSource, worldStore } from './store'
import type { World } from './types'

/** What the maintainer looks at now: whether the window has focus, Console's stage and the
 *  session peeked at over it. */
function lookNow(): Look {
  const r = routeStore.getState().route
  let focused = false
  try {
    focused = document.hasFocus()
  } catch {
    // no document: nobody looks
  }
  // A peek exists only in Console, as the stage does.
  return { focused, staged: r.view === 'console' ? r.session : null, peeked: r.view === 'console' ? r.peek : null }
}

/** Every world on its way to the store gets its unseen turns marked (`./seen`), and the marks
 *  are read again whenever the window takes focus or the stage changes. */
function marking(put: (world: World) => void): { set: (world: World) => void; stop: () => void } {
  const seen = createSeen(lookNow)
  const again = () => {
    const world = seen.look()
    if (world) put(world)
  }
  const off = routeStore.subscribe((s, p) => void (s.route !== p.route && again()))
  window.addEventListener('focus', again)
  return {
    set: (world) => put(seen.world(world)),
    stop() {
      off()
      window.removeEventListener('focus', again)
    },
  }
}

/** Called once by the frame. Returns how to stop. */
export function startWorld(): () => void {
  const marks = marking(worldStore.getState().set)
  const stop = start(marks.set)
  return () => {
    stop()
    marks.stop()
  }
}

function start(set: (world: World) => void): () => void {
  const source = worldSource()
  if (source === 'live') return startLive(set)

  const undo = setActions(sampleActions(() => worldStore.getState().world, set))
  if (source === 'sample') {
    set(sampleWorld())
    return undo
  }
  // capture: the machine's real sessions as the prototypes' script last wrote them. The file
  // is gitignored and absent from a release; without it the sample is drawn.
  let live = true
  fetch('/world.capture.json')
    .then((r) => (r.ok ? r.json() : Promise.reject(new Error(String(r.status)))))
    .then((json) => live && set(fromCapture(json, 'sample')))
    .catch(() => live && set({ ...sampleWorld(), errors: ['No capture here (scripts/world-sample.mjs --real): this is the sample.'] }))
  return () => {
    live = false
    undo()
  }
}
