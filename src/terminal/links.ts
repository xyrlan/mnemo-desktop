import { externalUrl } from '../browser/open'
import type { Address } from './addresses'

/** What a click on a terminal link does: an http(s) target opens in the system browser. Anything
 *  else is refused, and so is the mouseup that ends a drag-select
 *  across the link, so selecting a URL to copy it does not also open it. */
export function openTerminalLink(
  uri: string,
  selecting: boolean,
  open: (url: string) => void,
): boolean {
  if (selecting) return false
  const url = externalUrl(uri)
  if (!url) return false
  open(url)
  return true
}

/** What a click on a terminal address does (`./addresses`), on the same terms as a URL's: a
 *  page on GitHub opens in the system browser; a session opens as a click on it in the roster
 *  does, a root on stage and a child in a peek over the stage. The mouseup that ends a selection
 *  opens nothing. */
export function openTerminalAddress(
  address: Address,
  selecting: boolean,
  d: { open(url: string): void; stage(session: string): void; peek(session: string): void },
): boolean {
  if (address.kind === 'github') return openTerminalLink(address.url, selecting, d.open)
  if (selecting) return false
  if (address.root) d.stage(address.id)
  else d.peek(address.id)
  return true
}
