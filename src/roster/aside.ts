// The families put away: out of the roster's bands, still running, behind one line that opens
// them. It is the roster's own state, kept across launches as the grouping is (`group.ts`); the
// route does not carry it.
//
// A family put away comes back by itself when it needs the maintainer (`plan` in `model.ts`
// draws it back at once), and by hand when it is put on stage. Either way it leaves the set
// here (`keepAside`), so it stays back once he has answered it and it works again. One whose
// family ended leaves the set too, and is drawn as ended.

import { create } from 'zustand'
import { routeStore } from '../world/route'
import { rootOf, sessionOf, worldStore } from '../world/store'
import type { Session, World } from '../world/types'
import { comesBack } from './model'

const KEY = 'mnemo.roster.aside'

const kept = (): ReadonlySet<string> => {
  try {
    const list: unknown = JSON.parse(localStorage.getItem(KEY) ?? '[]')
    return new Set(Array.isArray(list) ? list.filter((x): x is string => typeof x === 'string') : [])
  } catch {
    return new Set()
  }
}

/** `ids`: the roots put away. `open`: the line that holds them is open (not kept). */
export const asideStore = create<{ ids: ReadonlySet<string>; open: boolean }>(() => ({ ids: kept(), open: false }))

export const useAside = (): ReadonlySet<string> => asideStore((s) => s.ids)
export const useAsideOpen = (): boolean => asideStore((s) => s.open)

function keep(ids: ReadonlySet<string>): void {
  asideStore.setState({ ids })
  try {
    localStorage.setItem(KEY, JSON.stringify([...ids]))
  } catch {
    // storage refused: the store is the set
  }
}

/** Puts a root, with its family, away. */
export function putAway(id: string): void {
  const ids = asideStore.getState().ids
  if (!ids.has(id)) keep(new Set([...ids, id]))
}

/** Brings a root, with its family, back to its band. */
export function bringBack(id: string): void {
  const ids = asideStore.getState().ids
  if (!ids.has(id)) return
  const next = new Set(ids)
  next.delete(id)
  keep(next)
}

/** Opens or closes the line of the families put away. */
export const toggleAside = (): void => asideStore.setState((s) => ({ open: !s.open }))

/** The roots of `ids` that come back in this world with `here` on stage. Ids the world does not
 *  hold are kept: the world may not have arrived yet. */
export function cameBack(world: World, ids: ReadonlySet<string>, here: Session | null): string[] {
  const stage = here ? rootOf(world, here) : null
  const out: string[] = []
  for (const id of ids) {
    const s = sessionOf(world, id)
    if (s && comesBack(world, s, stage)) out.push(id)
  }
  return out
}

/** Takes out of the set every family that came back, whenever the world or the stage changes.
 *  Returns how to stop. */
export function keepAside(): () => void {
  const check = () => {
    const ids = asideStore.getState().ids
    if (!ids.size) return
    const world = worldStore.getState().world
    const back = cameBack(world, ids, sessionOf(world, routeStore.getState().route.session) ?? null)
    if (!back.length) return
    const next = new Set(ids)
    for (const id of back) next.delete(id)
    keep(next)
  }
  check()
  const offWorld = worldStore.subscribe((s, p) => void (s.world !== p.world && check()))
  const offRoute = routeStore.subscribe((s, p) => void (s.route.session !== p.route.session && check()))
  const offSet = asideStore.subscribe((s, p) => void (s.ids !== p.ids && check()))
  return () => {
    offWorld()
    offRoute()
    offSet()
  }
}
