import { beforeEach, describe, expect, test, vi } from 'vitest'
import { sampleWorld } from '../world/sample'
import type { Session, World } from '../world/types'

const sample = sampleWorld()
const id = (start: string): string => sample.sessions.find((s) => s.title.startsWith(start))!.id
const patched = (start: string, patch: Partial<Session>): World => ({ ...sample, sessions: sample.sessions.map((s) => (s.title.startsWith(start) ? { ...s, ...patch } : s)) })

describe('the families put away', () => {
  beforeEach(() => {
    localStorage.clear()
    vi.resetModules()
  })

  const load = async () => {
    const aside = await import('./aside')
    const { worldStore } = await import('../world/store')
    const { routeStore } = await import('../world/route')
    return { ...aside, worldStore, routeStore }
  }

  test('are kept from one launch to the next, and the open line is not', async () => {
    const first = await load()
    first.putAway(id('Why is the bundle'))
    first.toggleAside()
    expect(first.asideStore.getState().open).toBe(true)
    vi.resetModules()
    const next = await load()
    expect([...next.asideStore.getState().ids]).toEqual([id('Why is the bundle')])
    expect(next.asideStore.getState().open).toBe(false)
    next.bringBack(id('Why is the bundle'))
    vi.resetModules()
    expect((await load()).asideStore.getState().ids.size).toBe(0)
  })

  test('anything else that was kept is read as none', async () => {
    localStorage.setItem('mnemo.roster.aside', '{"not":"a list"}')
    expect((await load()).asideStore.getState().ids.size).toBe(0)
    vi.resetModules()
    localStorage.setItem('mnemo.roster.aside', 'not json')
    expect((await load()).asideStore.getState().ids.size).toBe(0)
  })

  test('a family that came back leaves the set, so it stays back once answered', async () => {
    const m = await load()
    m.worldStore.getState().set(sample)
    const stop = m.keepAside()
    m.putAway(id('Dark theme contrast'))
    expect(m.asideStore.getState().ids.has(id('Dark theme contrast'))).toBe(true)
    // it needs you: back, and out of the set
    m.worldStore.getState().set(patched('Dark theme contrast', { state: 'need' }))
    expect(m.asideStore.getState().ids.size).toBe(0)
    // answered, it works again, and stays where it is
    m.worldStore.getState().set(patched('Dark theme contrast', { state: 'working' }))
    expect(m.asideStore.getState().ids.size).toBe(0)
    stop()
  })

  test('working, it stays in the set', async () => {
    const m = await load()
    m.worldStore.getState().set(sample)
    const stop = m.keepAside()
    m.putAway(id('Dark theme contrast'))
    m.worldStore.getState().set(patched('Dark theme contrast', { state: 'working' }))
    expect(m.asideStore.getState().ids.has(id('Dark theme contrast'))).toBe(true)
    stop()
  })

  test('put on stage, it leaves the set; a peek is no stage', async () => {
    const m = await load()
    m.worldStore.getState().set(sample)
    const stop = m.keepAside()
    m.putAway(id('Why is the bundle'))
    const route = m.routeStore.getState().route
    m.routeStore.setState({ route: { ...route, view: 'console', session: id('Order status history'), peek: id('Why is the bundle') } })
    expect(m.asideStore.getState().ids.has(id('Why is the bundle'))).toBe(true)
    m.routeStore.setState({ route: { ...route, view: 'console', session: id('Why is the bundle'), peek: null } })
    expect(m.asideStore.getState().ids.size).toBe(0)
    stop()
  })

  test('ended, it leaves the set; one the world does not hold yet is kept', async () => {
    const m = await load()
    m.putAway('not-arrived-yet')
    m.putAway(id('Dark theme contrast'))
    const stop = m.keepAside()
    m.worldStore.getState().set(patched('Dark theme contrast', { state: 'ended', live: false }))
    expect([...m.asideStore.getState().ids]).toEqual(['not-arrived-yet'])
    stop()
  })
})
