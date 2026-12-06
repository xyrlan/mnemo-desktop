// Families put away (src/roster/aside.ts), on the synthetic world: `Why is the bundle` (working),
// `Dark theme contrast` and `Flaky snapshot` (their turn, seen) were put away in a last run, so
// they are out of the roster's bands, behind one line after them. The app kept them in
// `localStorage` as it keeps the grouping.
import { scenario } from '../scenario.mjs'
import { next, sessionTitled } from '../fixtures/next.mjs'

const AWAY = ['Why is the bundle', 'Dark theme contrast', 'Flaky snapshot']

const away = (setup, storage = {}) => ({ ...setup, storage: { ...setup.storage, 'mnemo.roster.aside': JSON.stringify(AWAY.map(sessionTitled)), ...storage } })
const on = (title) => next({ v: 'console', s: sessionTitled(title) })
const opening = async (page) => {
  await page.locator('[data-roster] .roster-aside-line').click()
  await page.mouse.move(0, 0)
  await page.waitForTimeout(500)
}

// The line closed: "Put away 3" after every band.
scenario('next-aside', away(on('Idempotent retries')))

// The line open: the three families under it, each on two rows.
scenario('next-aside-open', { ...away(on('Idempotent retries')), drive: opening })

// By project: the same line after every project.
scenario('next-aside-project', away(on('Idempotent retries'), { 'mnemo.roster.group': 'project' }))
