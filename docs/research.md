# Mission Control should surface unanswered questions

In [the mock-up](index.html), Reservation-Bot asks how to fix a login expiry. Its job is marked `failed`, the header always counts one wait, and selecting WellCast hides the question. **Design inference** — keep every unresolved request visible across projects, with the question, the agent and the time it has waited. The window can show where a response belongs while staying entirely watch-only.

## How ten products show parallel work

The observations below come from documentation, release notes, screenshot descriptions and support discussions. Each *Take* and *Avoid* is a design inference for this window.

**Claude Desktop · Code tab**  
The [desktop guide](https://code.claude.com/docs/en/desktop) shows a groupable session sidebar and split view. Manual mode prompts for permission. Off-screen completion can trigger a desktop alert.  
Normal mode summarizes tool calls, background tasks open to their output, and the Changes card shows pull request checks.  
*Take* concise step summaries. *Avoid* relying on a temporary alert to tell a returning user what finished.

**Codex app**  
The [launch post](https://openai.com/index/introducing-the-codex-app/) groups parallel threads by project and shows changes inline. The Windows screenshot description places an active thread between the project list and review pane.  
[App release notes](https://learn.chatgpt.com/docs/changelog) document approval prompts, pull request status badges on task rows and a sidebar with plans, sources, artifacts and summaries.  
*Take* a result badge beside the task. *Avoid* asking a non-expert to interpret a pull request state as evidence that tests passed.

**GitHub Copilot agents**  
[GitHub.com](https://docs.github.com/en/copilot/how-tos/copilot-on-github/use-copilot-agents/manage-and-track-agents) lists sessions across repositories. Session details show progress, duration and tool logs. Commits link back to logs.  
The [CLI sidebar](https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-command-reference#session-status-indicators) distinguishes working, unread completion, permission, choice and error or attention. The [app](https://docs.github.com/en/copilot/how-tos/github-copilot-app/agent-sessions) groups by repository and prompts for tool approval.  
*Take* separate labels for a choice and a permission request. *Avoid* making readers memorize `?` and `!`.

**Cursor Agents Window**  
[Cursor’s launch post](https://cursor.com/blog/cursor-3) puts local and cloud agents in one sidebar. Review includes code changes and cloud-agent demos or screenshots.  
A [support discussion](https://forum.cursor.com/t/notification-missing-for-action-needed-in-subagent-s/170906) describes grouping by status across workspaces. A November update says the parent now shows which child action needs approval.  
*Take* the request preview and show it on the parent job. *Avoid* a global alert count that leaves the user hunting for the project.

**Conductor**  
The [experimental sidebar](https://www.conductor.build/changelog/0.39.0-insta-summarize-command-palette-opus-4-6) grouped workspaces by status with counts, running indicators and separate icons for questions and plan approvals.  
[Later release notes](https://www.conductor.build/changelog/0.102.0-muse-code-in-conductor) describe hover previews of questions or plan titles, named tool steps, collapsed tool counts, artifacts and changed files.  
*Take* the actual question as the preview. *Avoid* hiding it behind hover.

**Vibe Kanban**  
The [workspace guide](https://www.vibekanban.com/docs/workspaces) shows workspaces, conversation, changes and details in four panels. A task can have several sessions. Running changes to Idle, and a raised hand signals clarification or approval.  
The [chat guide](https://www.vibekanban.com/docs/workspaces/chat-interface) shows 5/5 tasks, expandable steps, file counts, command exit codes and full output on demand.  
*Take* checklist counts when supplied. *Avoid* treating Idle as proof of success.

**Devin Desktop**  
The [Agent Command Center](https://docs.devin.ai/desktop/agent-command-center) groups and filters sessions by workspace, dims running sessions and offers background notices for completion or input needed.  
The [changelog](https://docs.devin.ai/desktop/changelog) describes a status board, Waiting for approval, a live Progress tab and file changes since the last visit.  
*Take* changes since the last visit. *Avoid* dimming the work this user wants to watch.

**Linear**  
[Workbench](https://linear.app/docs/workbench) groups chats by project. Needs input opens a question or approval request. Its screenshot pairs a draft pull request and ten passing tests with the code changes.  
[Agent sessions](https://linear.app/developers/agent-interaction) support evolving checklists, actions with results, questions, final responses and errors.  
*Take* test evidence beside the result. *Avoid* bringing the chat or approval controls into the watcher.

**Vercel deployments**  
The [deployment list](https://vercel.com/docs/deployments/managing-deployments) filters by branch, status and environment. The [troubleshooting guide](https://vercel.com/docs/deployments/troubleshoot-a-build) shows Error beside a deployment and a summary above expandable logs.  
The [deployment summary](https://vercel.com/docs/deployments) expands to show build output. The documented attention cue is a build error. These pages show no question for the viewer.  
*Take* the short failure explanation. *Avoid* calling the last log line the cause when it only reports an exit code.

**Langfuse**  
A [session row](https://langfuse.com/changelog/2026-12-01-unified-trace-session-view) opens messages in a drawer alongside the table. Tree, timeline and graph views show execution.  
[Step details](https://langfuse.com/changelog/2025-03-19-new-trace-view) expose inputs and outputs. [Filters](https://langfuse.com/changelog/2025-02-10-trace-log-level-filter) isolate warnings and errors. These sources show no prompt for user input.  
*Take* the persistent list beside selected details. *Avoid* requiring several technical views to follow one handoff.

## Patterns across products

- **Two ways to find work.** Claude, Codex and Linear organize sessions by project or group. Cursor and GitHub also document views spanning workspaces or repositories.
- **Attention has a reason.** Copilot and Conductor distinguish different kinds of requests. Linear opens the underlying question. Vercel and Langfuse surface diagnostic evidence for errors.
- **Results sit close to the work.** Linear shows tests alongside changes. Codex shows pull request state on rows. Vibe Kanban and Vercel let readers expand the evidence behind a summary.

## What users complained about

These are individual accounts. They establish neither frequency nor whether a reported bug persists.

- **Missed requests.** A [Claude Desktop user](https://github.com/anthropics/claude-code/issues/102703) reported a yes/no question labeled running for four hours. A [Reddit commenter](https://www.reddit.com/r/ClaudeAI/comments/1xmzp2n/comment/19s3z0eac4uxu/) juggling five sessions missed two permission prompts and had muted noisy alerts.
- **Misleading activity.** A [Codex user](https://github.com/openai/codex/issues/38177) saw a paused goal still spinning. A [Vibe Kanban mobile user](https://github.com/BloopAI/vibe-kanban/issues/3227) saw a finished turn appear active until switching sessions.
- **Hunting for the right session.** [Codex work fell below the fold](https://github.com/openai/codex/issues/33730), a [Cursor user](https://forum.cursor.com/t/agent-completion-notifications-are-difficult-to-find-when-the-workspace-containing-the-agent-is-collapsed-or-not-pinned/163553) expanded workspaces to locate a completion, and an [HN commenter](https://news.ycombinator.com/item?id=45489884#45531508) colored Claude Code tabs red to find them.

## Eight ranked changes for the mock-up

**Design inferences**, ranked by risk of missed work, then ease of checking progress and results. Selection, filtering and expansion affect only the local display.

1. **Keep a global “Needs you” list visible.** Replace the fixed count and job 5 banner with all outstanding questions, including project, agent, wait time and where to answer. Keep it visible in Focus and under every project filter so a blocked job cannot disappear. *Cursor, Conductor, Linear.*
2. **Name each state in words.** Give every job a label such as Running, Needs a choice, Needs permission, Failed or Done. Mark unseen results separately. Reservation-Bot needs a choice, and the current red failure border misstates the problem. *Copilot, Vibe Kanban, Linear.*
3. **Show the last observed event.** Pair elapsed time with “Last update 5 min ago.” If the log connection drops, show “Updates unavailable” and the last known state. A pulsing dot alone cannot establish progress. *Devin’s Progress tab and user reports about Codex and Vibe Kanban.*
4. **Default to one readable row per job.** Keep project, agent, full task title, state and current step visible above the selected detail. Make lanes optional history. Copilot’s three-minute job gets only 5% of its lane, and simultaneous jobs from one agent could overlap. *GitHub, Codex, Langfuse.*
5. **Lead with the finding or result.** Replace “Found it in one file” with “The session cookie expires after an hour.” Put “14 tests passed” or a specific failure above the steps so readers can judge the outcome immediately. *Linear, Vercel, Codex.*
6. **Connect verified handoffs.** Link WellCast’s “Handed the tests to Codex” to the child job and show its result on Claude’s step. Replace the fixed “3 of 5” tally with recorded links only. The Copilot example identifies no sender. *Cursor, Langfuse.*
7. **Show what changed since the last visit.** List new results and failures across projects above Usage in the right rail. In Focus, put the same list under a “Since you left” heading below running jobs so returning users can find work that ended while away. *Devin, Copilot, Cursor.*
8. **Fold routine steps together.** Group consecutive reads under a count, keep decisions and errors visible, and preserve expanded evidence when new events arrive. This keeps long sessions readable without losing the original output. *Claude Desktop, Conductor, Vibe Kanban.*
