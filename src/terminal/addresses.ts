// The addresses a terminal links besides URLs (#594): a session's id, and a pull request or
// issue by its number. mnemo's notices name a child by its short id (`d34c58bb finished
// (mnemo-desktop#583)`) and sessions talk of `PR #592`: a click opens what they name.
//
// A word is a link only when what it names is known. An id is one of a session in the world:
// eight hex characters are also how a commit is written. A bare `#N` is one of the repo of the
// session whose terminal shows it, as that repo's origin names it on GitHub; when the terminal
// is no session's, or its repo has no GitHub origin, `#N` links nothing. `owner/repo#N` says its
// repo itself; `repo#N` (a mnemo notice's) links when `repo` is the terminal's own repo's name.

import { sessionOf } from '../world/store'
import type { World } from '../world/types'

/** What a word names: a session, and whether it is a root (put on stage) or a child (peeked at
 *  over the stage), or a page on GitHub. */
export type Address = { kind: 'session'; id: string; root: boolean } | { kind: 'github'; url: string }

/** Where the word is shown. `repo`: `owner/name` of the repo of the session whose terminal
 *  shows it, null when that is not known. */
export interface Here {
  world: World
  repo: string | null
}

/** A word of a line, `[start, end)` in it, without the punctuation around it. */
export interface Word {
  text: string
  start: number
  end: number
}

const OPENING = '([{<"\'`'
const CLOSING = ')]}>"\'`,.;:!?'

/** The words of a line: what stands between spaces, with the brackets, quotes and backticks
 *  around it and the punctuation after it taken off. */
export function wordsOf(line: string): Word[] {
  const out: Word[] = []
  for (const m of line.matchAll(/\S+/g)) {
    let start = m.index
    let end = start + m[0].length
    while (start < end && OPENING.includes(line[start])) start++
    while (end > start && CLOSING.includes(line[end - 1])) end--
    if (end > start) out.push({ text: line.slice(start, end), start, end })
  }
  return out
}

/** GitHub's owner and repo names: letters, digits, `-`, `_` and `.`, never `.` or `..` alone. */
const NAME = /^[A-Za-z0-9._-]+$/
const isName = (s: string) => NAME.test(s) && s !== '.' && s !== '..'

const page = (repo: string, n: string) => ({ kind: 'github' as const, url: `https://github.com/${repo}/issues/${n}` })

/** What a word names, or null when it is no link. A pull request's number opens its issues page,
 *  which GitHub sends on to the pull request: a number alone does not say which it is. */
export function addressOf(word: string, here: Here): Address | null {
  const s = sessionOf(here.world, word)
  if (s) {
    const root = !s.parent || !sessionOf(here.world, s.parent)
    return { kind: 'session', id: s.id, root }
  }
  const m = /^(?:([^/#\s]+)\/)?([^/#\s]+)?#([1-9][0-9]{0,9})$/.exec(word)
  if (!m) return null
  const [, owner, repo, n] = m
  if (owner !== undefined) return repo !== undefined && isName(owner) && isName(repo) ? page(`${owner}/${repo}`, n) : null
  if (!here.repo) return null
  if (repo === undefined) return page(here.repo, n)
  return repo.toLowerCase() === here.repo.split('/')[1]?.toLowerCase() ? page(here.repo, n) : null
}

/** Whether a word could only be a link knowing the terminal's repo: `#N` or `repo#N`. */
export const needsRepo = (word: string): boolean => /^(?:[^/#\s]+)?#[1-9][0-9]{0,9}$/.test(word)

/** The links of a line, where they stand in it. */
export function addressesIn(line: string, here: Here): Array<Word & { address: Address }> {
  return wordsOf(line).flatMap((w) => {
    const address = addressOf(w.text, here)
    return address ? [{ ...w, address }] : []
  })
}
