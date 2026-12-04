// A turn nobody has seen (src/world/seen.ts), on the synthetic world: `Dark theme contrast`
// ended its turn while the maintainer was on another session. The sample marks no session, and
// the app marks only what it saw end while it ran, so the scenario has the sample's reader
// (src/world/capture.ts) mark that one as it loads — what a source that marks a session does.
// Roster: its own "Done" band above "Working", its entry saying "done" with the bright dot.
import { scenario } from '../scenario.mjs'
import { next, sessionTitled } from '../fixtures/next.mjs'

const UNSEEN = 'Dark theme contrast'

/** Marks the session titled `title` unseen as the sample is read. */
const marking = (title) => async (page) => {
  await page.route(/\/src\/world\/capture\.ts(\?.*)?$/, async (route) => {
    const res = await route.fetch()
    const body = await res.text()
    const from = 'unseen: !!s.unseen'
    if (!body.includes(from)) throw new Error('next-unseen: capture.ts no longer reads `unseen: !!s.unseen`')
    await route.fulfill({ response: res, body: body.replace(from, `unseen: !!s.unseen || String(s.title).startsWith(${JSON.stringify(title)})`) })
  })
}

// Console with another session on stage: the unseen one stands in "Done", above the session
// still working.
scenario('next-unseen', { ...next({ v: 'console', s: sessionTitled('Idempotent retries') }), before: marking(UNSEEN) })

// The same in Orbit and Score: the dot on its body and in its line.
scenario('next-unseen-orbit', { ...next({ v: 'orbit' }), before: marking(UNSEEN) })
scenario('next-unseen-score', { ...next({ v: 'score' }), before: marking(UNSEEN) })
