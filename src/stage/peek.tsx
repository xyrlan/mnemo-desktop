// A peek: a session looked at over the stage, without taking the session on stage off it
// (`route.peek`). Checking on one child of a parent that dispatched several is a look, not a
// move: the parent stays on stage, its terminal stays attached at its size under the peek, and
// the instruments stay the parent's. The peek says the session's state and what it is doing
// now, and shows its terminal: the live one when the runtime can host it beside the staged one
// (`LiveTerminal place="peek"`), else the transcript drawn from the world. "go to" puts it on
// stage. Esc closes it and gives the keys back to where they were.
//
// Opened with `P` (the session in focus, else the next of the family on stage), or Alt+click on
// a roster entry or a family chip. The arrows walk it through the family, Enter is "go to"
// (`src/frame/keys.ts`).

import { useLayoutEffect, useMemo, useRef } from 'react'
import { Kbd, Label, StateMark } from '../ds'
import { drawsSession } from '../menu'
import { LiveTerminal, useCanHost } from '../runtime'
import { tilde } from '../world/format'
import { go, peekAt, useRoute } from '../world/route'
import { sessionOf, useWorld } from '../world/store'
import type { Session, World } from '../world/types'
import { NowLine, TranscriptLine } from './index'
import { parentOf, statusOf, transcriptOf } from './model'
import { useSent } from './said'

/** The session a peek shows now: the one `route.peek` names, in Console, when it is not the
 *  session on stage. */
export function usePeeked(): Session | null {
  const id = useRoute((r) => (r.view === 'console' && r.peek !== r.session ? r.peek : null))
  return useWorld((w) => sessionOf(w, id) ?? null)
}

/** The peek, over the stage, while one is open. */
export function Peek() {
  const s = usePeeked()
  return s ? <PeekDialog session={s} /> : null
}

function PeekDialog({ session: s }: { session: Session }) {
  const world = useWorld((w) => w)
  const root = useRef<HTMLElement>(null)
  const live = useCanHost(s)
  const parent = parentOf(world, s)

  // The keys come to the peek as it opens, and go back where they were as it closes: a walk
  // through the family keeps the same peek, and so the same way back.
  useLayoutEffect(() => {
    const was = document.activeElement
    root.current?.focus({ preventScroll: true })
    return () => {
      if (was instanceof HTMLElement && was.isConnected && was !== document.body) was.focus({ preventScroll: true })
    }
  }, [])

  const goTo = () => go({ session: s.id, peek: null, pending: null })

  return (
    <section ref={root} className="stage peek" data-peek={s.id} data-state={s.state} role="dialog" aria-label={`Peek: ${s.title}`} tabIndex={-1}>
      <header className="peek-head" {...drawsSession(s.id)}>
        <StateMark state={s.state} word />
        <span className="peek-title">{s.title}</span>
        {parent && <span className="peek-of">child of {parent.title}</span>}
        <span className="peek-short mn-mono">{s.short}</span>
        <span className="peek-actions">
          <button type="button" className="stage-hint" data-peek-go onClick={goTo}>
            <Kbd>Enter</Kbd>↗ go to
          </button>
          <button type="button" className="stage-hint" data-peek-close onClick={() => peekAt(null)}>
            <Kbd>Esc</Kbd>close
          </button>
        </span>
      </header>
      <NowLine world={world} session={s} />
      {live ? (
        <section className="stage-term" data-live aria-label="Terminal">
          <div className="stage-term-bar">
            <Label>terminal</Label>
            <span className="stage-term-cwd mn-mono">{tilde(s.cwd)}</span>
            <span className="stage-term-note">
              <Kbd>←</Kbd>
              <Kbd>→</Kbd> the family
            </span>
          </div>
          <div className="stage-live">
            <LiveTerminal key={s.id} sessionId={s.id} active={false} place="peek" />
          </div>
        </section>
      ) : (
        <PeekTranscript world={world} session={s} />
      )}
    </section>
  )
}

/** What the session did, drawn from the world: read, not answered. "go to" is where it is
 *  spoken to. */
function PeekTranscript({ world, session: s }: { world: World; session: Session }) {
  const sent = useSent(s.id)
  const lines = useMemo(() => transcriptOf(world, s, sent), [world, s, sent])
  return (
    <section className="stage-term" aria-label="Transcript">
      <div className="stage-term-bar">
        <Label>transcript</Label>
        <span className="stage-term-cwd mn-mono">{tilde(s.cwd)}</span>
        <span className="stage-term-note">not hosted here</span>
      </div>
      <div className="stage-term-scroll">
        <div className="stage-log" role="log" aria-label="What the session did">
          {lines.map((line) => (
            <TranscriptLine key={line.key} line={line} armedId={null} />
          ))}
        </div>
      </div>
      <div className="stage-status mn-mono">{statusOf(s)}</div>
    </section>
  )
}
