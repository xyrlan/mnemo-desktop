import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { HOME, go, routeStore } from '../world/route'
import { sampleWorld } from '../world/sample'
import { worldStore } from '../world/store'
import type { Session } from '../world/types'
import { Stage } from './index'
import { Peek } from './peek'
;(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true

const { hosted } = vi.hoisted(() => ({ hosted: new Set<string>() }))
vi.mock('../runtime', () => ({
  useCanHost: (s: Session | null | undefined) => !!s && hosted.has(s.id),
  useHosted: () => [],
  LiveTerminal: ({ sessionId, active, place }: { sessionId: string; active: boolean; place?: string }) => <textarea data-fake-terminal={sessionId} data-active={String(active)} data-place={place ?? 'stage'} />,
}))

let host: HTMLElement
let root: Root
const titled = (start: string): Session => worldStore.getState().world.sessions.find((s) => s.title.startsWith(start))!
const peek = () => host.querySelector<HTMLElement>('[data-peek]')

function mount(peekAt: string | null) {
  act(() => {
    go({ ...HOME, view: 'console', session: titled('Idempotent retries').id, peek: peekAt && titled(peekAt).id })
    root.render(
      <>
        <Stage />
        <Peek />
      </>,
    )
  })
}

beforeEach(() => {
  hosted.clear()
  worldStore.getState().set(sampleWorld())
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
})

test('it says the state, what the session does now, and draws the transcript when its terminal cannot be hosted', () => {
  mount('Webhook')
  const child = titled('Webhook')
  expect(peek()?.dataset.state).toBe(child.state)
  expect(peek()?.querySelector('.peek-title')?.textContent).toBe(child.title)
  expect(peek()?.querySelector('.stage-now')).not.toBeNull()
  expect(peek()?.querySelector('[role="log"]')?.children.length).toBeGreaterThan(0)
  expect(peek()?.querySelector('[data-fake-terminal]')).toBeNull()
  // Read, not answered: no reply box in a peek.
  expect(peek()?.querySelector('input')).toBeNull()
})

test('its live terminal when it can be hosted, in the peek’s place, not taking the keys; the staged one stays', () => {
  const parent = titled('Idempotent retries')
  const child = titled('Webhook')
  hosted.add(parent.id)
  hosted.add(child.id)
  mount('Webhook')
  const peeked = peek()?.querySelector<HTMLElement>('[data-fake-terminal]')
  expect(peeked?.dataset).toMatchObject({ fakeTerminal: child.id, place: 'peek', active: 'false' })
  const staged = host.querySelector<HTMLElement>('[data-stage] [data-fake-terminal]')
  expect(staged?.dataset).toMatchObject({ fakeTerminal: parent.id, place: 'stage', active: 'true' })
})

test('nothing is drawn for no peek, or a peek of the session on stage', () => {
  mount(null)
  expect(peek()).toBeNull()
  act(() => go({ peek: routeStore.getState().route.session }))
  expect(peek()).toBeNull()
})

test('the close button closes it and leaves the stage', () => {
  mount('Webhook')
  act(() => peek()!.querySelector<HTMLButtonElement>('[data-peek-close]')!.click())
  expect(peek()).toBeNull()
  expect(routeStore.getState().route).toMatchObject({ session: titled('Idempotent retries').id, peek: null })
})
