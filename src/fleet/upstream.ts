/** What the fleet consumes from two other wave-A pieces, `worktrees` and `agent-hooks`, and the
 *  panes' own reports. One seam, so the fleet's tests mock a single module. */

export { listWorktrees, type WorktreeInfo } from '../worktrees/client'
export { subscribeAgentEvents, type AgentEvent } from '../agents/events'
export { subscribePaneReports, type PaneReport } from '../agents/reports'
