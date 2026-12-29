# Tesseract: spec

The app is called **Tesseract** everywhere the user can see it (window, tray, notifications, installer, sidebar). Internal names such as `window.mc`, `MC_*`, `MISSION_CONTROL_JOB` and `~/.claude/mission-control` stay as they are.

Its logo is a tesseract: a small square inside a larger one, corners joined, in even strokes that stay clear at 16 px.

A Windows desktop app (Rust and Tauri 2, with a page in plain JavaScript, no UI framework; xterm.js is vendored in `ui/vendor`). The user is not a programmer by habit: they open a project, type a task, watch AI agents work by themselves, and review the result. It covers the everyday parts of an editor (see Workspace); debugging and language features stay in VS Code.

## Files and owners
- Window, tray, dialogs and installer: `crates/app` (`shell.rs`, `system.rs`, `bridge.js`, `installer.nsh`)
- Engine: the other folders in `crates`, each with its own `tests`
- Interface: `ui/*.js`, `ui/index.html`, `ui/style.css`

| Crate | Holds |
|---|---|
| `base` | helpers (`js`, `env`, `proc`, `files`), agents, saved tasks, titles, rules, stuck tasks |
| `talk` | the conversations with the agents, their permission requests, sessions from outside the app |
| `work` | git, files, attachments, branch copies, terminals, desktop programs |
| `config` | settings, models, limits, notifications |
| `services` | keys, free model services, tool versions, app updates, accounts |
| `engine` | tasks, subagents, and every bridge method |

- The engine runs on one thread: a tokio current-thread runtime with a `LocalSet`. Shared state is `Rc` with `RefCell` or `Cell` inside.
- **Never hold a `RefCell` borrow across an `.await` or while calling a callback.** Copy what you need, drop the borrow, then call. This is the one mistake that crashes the app.
- Programs start through `proc.rs` only.
- Text lengths in rules are UTF-16 units, as in the page: `js::len`, `js::head`.
- No panics on outside input: no `unwrap`, no indexing that can fail.
- Tests use a temporary home folder and fake programs, never real agents or the internet.

## Agents
Wherever agents are listed (menus, usage, settings, accounts), the order is always Claude, Codex, Gemini, Copilot, Grok, Perplexity, Kimi, OpenCode, then Free models. It comes from `names` in `agents.rs`; the interface keeps the order it receives.
Each runs through its own official CLI, signed in by the user. Never read, copy or forward login tokens. Prompts always go through stdin, never the command line. Strip env vars starting with `CLAUDECODE` or `CLAUDE_CODE_` from children.
- claude: `claude -p --output-format stream-json --verbose --permission-mode <mode>`; follow-ups add `--resume <sessionId>`. Default mode `auto`, setting may be `acceptEdits` or `plan`. Only "Allow everything" skips the permission checks, see Project access (asked for by the user on 2026-12-21). Except in `plan`, common test commands (`claudeTestTools` in `agents.rs`) are allowed in advance with `--allowedTools`. Other permission requests go to the user, see Permission requests.
- codex: `codex app-server`, JSON lines over stdin (`thread/start` or `thread/resume`, then `turn/start`).
- copilot: `copilot --acp --stdio --no-ask-user --no-auto-update --disable-builtin-mcps`, the Agent Client Protocol. Without `--allow-tool=write` it asks for each file, and `talk.rs` allows those in the project.
- gemini: Antigravity CLI `agy acp`, the same protocol. If it is not found, `available:false` with `note:"Not set up yet"`.
- grok, kimi, opencode and perplexity (`extra.rs`): the same protocol, through `grok agent stdio`, `kimi acp` and `opencode acp`. Perplexity has no agent for Windows, so its models run in OpenCode with the user's API key, passed as `PERPLEXITY_API_KEY`. One setting each, `grokMode`, `perplexityMode`, `kimiMode`, `opencodeMode`: `edits` (default), `read-only` or `everything`. OpenCode allows everything by itself, so its rules are always passed in `OPENCODE_CONFIG_CONTENT`. OpenCode's own free models start off, because they may keep what they are sent. They belong to the agent `free`; the agent `opencode` has only the models of providers the user added, and is hidden without any.
- `talk.rs` holds both conversations and gives `parse.rs` the same rows for each. The task has finished only when the agent says so; quitting before that is a failure, whatever the exit code.
- **Messages while it works**: `reply` on a running task sends the message into the current run (Claude: another user message, Codex: `turn/steer`, Copilot: `_session/steering`, Gemini: a second prompt). Not while a permission request is open.
- Every agent can be replied to afterwards.
On Windows npm CLIs are `.cmd` files in `%APPDATA%\npm`; prefer those (VS Code puts a Copilot stub on PATH). Also look where winget and the Claude installer put them, because PATH is stale after an install.
**Setup.** With no agent ready, or on a first start without projects, the task list shows each agent with Install (`winget install --id …`, in the app terminal), Sign in or Ready. When the window gets the focus, at most every 30 seconds, `recheck` looks for new tools and asks again about accounts that are not connected.

## Handoffs
Claude hands work to helpers through a script that writes `~/.claude/mission-control/jobs/<id>.json`: `{id, helper, mode, folder, title, status: running|done|failed, started, ended?, result?, parent?}` and `<id>.log`. The engine sets env `MISSION_CONTROL_JOB=<job id>` on every agent it starts, and the script copies it to `parent`. Watch that folder and show these as jobs with `parentId`. A `running` file not updated for 2 hours counts as failed ("Stopped without finishing"). Claude sessions started in a terminal are read from `~/.claude/projects/*/*.jsonl` changed in the last 24 h (read-only, skip ones the app started, tolerate unknown lines, read only the tail of large files).

## Data
Job:
```
{ id, parentId|null, source:'app'|'handoff'|'terminal', agent:'claude'|'codex'|'copilot'|'gemini'|'grok'|'perplexity'|'kimi'|'opencode'|'free',
  project (folder path), title (up to 80 characters), prompt,
  status:'running'|'needs-you'|'done'|'failed'|'stopped',
  need:null|{kind:'question'|'limit'|'approval', text},
  started, ended|null, lastActivity (ISO strings), now (short current step),
  result (final answer, markdown text), steps:[Step], filesChanged:[path], usage:{input,output,costUsd|null}, canReply:boolean,
  context?:{used,size} (tokens in the model's window, only when the agent told both),
  interrupted?:true (Tesseract quit or crashed while it ran; gone once it continues, never set by Stop) }
```
Step: `{ id, at, kind:'read'|'edit'|'run'|'search'|'handoff'|'say'|'error', text, detail, ok:boolean|null }`. `text` is plain English: "Edited feed.js", "Ran the tests", "Searched for login". `detail` holds the command, diff or output, capped at 20 KB.
A final message ending in a question gives need.kind `question` and status `needs-you`. Commands Claude was refused do not: they show as blocked steps (`blocked:true`), apart from ones that ran and failed, and the task finishes normally. An answer that was cut off or interrupted counts as failed. Finished jobs persist in Electron's userData as one JSON file per job; keep the latest 300. On startup, app jobs left `running` become `stopped`. The file of a running job also holds `process: {pid, started}`; at the next start that program and what it started are ended, but only when ID and exact creation time still match. It stays in `store.rs` and never reaches the page. A record the disk refuses stays whole in memory and is tried again every 15 seconds. Running jobs are saved every 15 seconds when they changed, so a crash loses little. Clearing and pruning the history skip a task whose branch copy still exists, and removing one is refused.

App chats start with the first line of the prompt as a placeholder. Tesseract uses agent session titles or a leading `Tesseract title:` line from the agent's response, removed before displaying or saving the answer. Agents can rename the chat when the goal changes. The task panel keeps the full request under **Original prompt**. Subagents keep the name their parent gave them.

## Conversation
App tasks keep `messages: [{role:'user'|'assistant', text, at}]` apart from the steps, which lose their middle after 500 (`conversation.rs`). The first request stays in `prompt`. Each message names its sender and recipient ("Claude → Codex · Add the search box"). What agents send each other has role `agent` with `from` and `to` (`{id, agent, title}`, no title for a main task): briefs, follow-ups and reports in the conversation of the agent that leads, `send_message` in both. A `user` message with `from` came from that agent or from the app, not the user. The task panel shows them under **Conversation** with its own search; a match from the task list search opens it.

## Agents that get stuck
`stuck.rs` looks at the last 12 steps: 5 missing files in a row, or the same command failing 3 times (other tools 5), sets `job.stuck: {count, kind, message}`. Failing tests and refused steps do not count. The task keeps running, moves to Needs you and notifies once per run. It clears after a step that works, a reply, or when the run ends. A task without output for 10 minutes gets the same with kind `silent`, until output returns, unless it waits for permission or its subagents work. Nothing is ever ended for this.

A run ends when its program does; output that something left behind keeps open is read for 2 more seconds. Claude is ended 10 seconds after its final answer if it does not exit, which counts as success.

## Permission requests
Pending approval replaces the message box. The details scroll independently so the decision buttons stay visible.
For Claude, `approvals.rs`:
Claude runs with `--input-format stream-json --permission-prompt-tool stdio`, the channel its Agent SDK uses, so the user's and project's own rules, hooks and the permission mode decide first and only what is left is asked. `approvals.rs` handles it.
- The job stays `running` with `need:{kind:'approval', id, tool, command, reason, rule, text}`; the call waits. Several requests are shown one at a time.
- Allow once, Always allow, Deny. "Always" saves the rule Claude suggests in the project's `.claude/settings.local.json`, but only a narrow one: never a whole tool, nor a `*` rule for something that runs other code (python, node, npx, npm run). Then it falls back to that exact command, or is not offered.
- A branch copy lacks that file, so Tesseract saves the rule in the project itself and passes the file with `--settings`.
- No answer within 15 minutes of being shown, not counting the time the computer sleeps: denied with a message, and Claude continues. Read-only tasks never get to edit or leave plan mode; their other requests say so and can only be allowed once.
- Claude ending without a result is a failure, whatever its exit code. A result marked as an error only because auto mode could not check some actions (`auto_mode_unchecked`) still holds the whole answer: the task is done, with a step that says so.
- stdin stays open until Claude has answered and has no background work left, because later requests need it.

For the others, `talk.rs`, with the same card and choices:
- Codex asks when a command needs to leave its sandbox (`approvalPolicy: on-request`), Gemini and Copilot when their own rules do not already allow it. Read-only tasks are refused without asking, Allow everything never asks. Gemini has no tools of its own for listing and searching, so read-only Gemini may run `ls`, `git ls-files` and `git grep` in a few exact forms inside the project (`onlyLooks` in `gemini.rs`).
- These agents cannot remember a choice for one project, so Tesseract does: "Always" saves that exact command for that agent in `projects[path].allowedCommands`, never taken from an imported file. It is not offered for another folder, a website or typed input. For another folder the card says "Runs in: <folder>".
- Automatic edits of Kimi, Copilot and everything that runs in OpenCode still ask for paths with a `.git` or `.claude` folder in them (`extra.rs`), because hooks and rules there could let later tasks run commands without asking. For Kimi and Copilot `talk.rs` also asks when a link is on the way, and when Copilot moves a file, because it names only the new place.
- Gemini helpers may read Markdown instructions directly inside the user's `.codex` folder when the task names the file and the user's own `.codex/AGENTS.md` explicitly imports it by absolute path. Project instructions cannot grant that access. Read-only Git searches may cover multiple project paths.
- Gemini and Copilot end their turn after a refusal, so Tesseract tells them to go on without it.
- Settings > Projects lists everything always allowed in a project, Claude's own rules included, each with a remove button (`rules(project)`, `removeRule({project, agent, rule})`). Removing one also counts for tasks already running.
- While a request is open, no message can be sent to that task. A live message checks the same permissions as a new task.

## Project access
Two settings per project, both off at first and never taken from an imported file. They apply to every agent and to subagents; read-only tasks and subagents stay read-only.
- **Allow everything** (asks first, and the composer shows it): Claude `--permission-mode bypassPermissions` (its deny rules still apply), Codex `danger-full-access`, Gemini `--dangerously-skip-permissions`, Copilot `--allow-all`.
- The same choice exists per agent for all projects, in Settings > Agents > Permissions, saved as `'everything'` in `claudeMode`, `codexMode`, `geminiMode`, `copilotEdits` or the four in `extra.rs`. An agent has full access if either one is on. Free models only have the project setting. `effectiveOptions` in `jobs.rs` turns it into the `everything` launch option; it is never passed on as a mode name, and never taken from an imported file.
- **Other folders**: `--add-dir` for Claude, Gemini and Copilot, `sandbox_workspace_write.writable_roots` for Codex. Folders that no longer exist are skipped.

## Bridge: `window.mc` (contextIsolation on, nodeIntegration off, sandbox on)
```
state() -> { projects:[{path,name,isGit}], jobs:[Job], agents:[{id,name,available,note}], settings, usage }
start({project, agent, prompt}) -> {ok, id?, error?}
reply({id, text}) -> {ok, error?}      // continues the same job, or reaches it while it runs
answerPermission({id, request, choice:'once'|'always'|'deny'}) -> {ok, error?}
stop(id) -> {ok}                       // ends the whole process tree of that job only
remove(id) -> {ok}                     // finished jobs only; never touches project files
changes(projectPath) -> { isGit, branch, files:[{path,status:'added'|'modified'|'deleted'|'renamed',additions,deletions}] }
diff(projectPath, file) -> { text }    // unified diff; new files shown as added; max 200 KB
addProject() -> {ok, path?}            // native folder picker
removeProject(path) -> {ok}            // only forgets it
openIn(projectPath, 'vscode'|'explorer') -> {ok, error?}
saveSettings(partial) -> settings      // {claudeMode, theme:'dark'|'light', textSize:'small'|'normal'|'large', notify:boolean, defaultAgent}
onUpdate(cb) -> unsubscribe            // cb({type:'job', job}) | {type:'state'}
```
usage: `{ today:{claude:{tokens,jobs}, codex:{tokens,jobs}, copilot:{jobs}, gemini:{jobs}} }`. Only report numbers the CLIs really give.
First run: projects are the git folders directly inside `~/dev`, if it exists.

## Safety
Validate every bridge argument in the engine: project must be in the known list, job ids must exist, `diff` file must resolve inside the project. Block navigation and new windows; external https links open in the browser. Strict CSP, no remote content. The app never deletes project files, and only commits, pushes or edits a file when the user presses that button. It never force-pushes. Notify (if on) when a job finishes or needs the user and the window is not focused. Closing the window with jobs running asks whether to stop them or keep running in the tray. The app never quits, also not to update, while a task runs that could not be stopped.

## Memory budget
The app itself (with its WebView2 processes, not the agents) stays under 250 MB private memory with 300 stored jobs and 3 running, and does not grow over time.
- One window, one page. No language server. The page loads terminal code only when the first terminal opens; the file list and open file are dropped when their view closes. The 250 MB budget is for the app with no terminal open.
- In the tray, destroy the window and recreate it on open; the engine keeps running.
- Keep only running jobs in full. For finished jobs hold a summary; `state()` and updates send `steps` as `[]` and `prompt`/`result` cut to 300 characters unless the job is running. Running jobs carry steps without `detail`, and only for the job last opened with `job(id)`; the interface fetches output when a step is opened. `job(id) -> Job` on the bridge returns the full record from disk when one is opened.
- Never keep raw agent output. Read log files as streams, never whole. At most 500 steps per job: keep the first 50 and the latest 450.
- The interface shows 40 "Earlier" rows and a "Show more" button, and drops a job's details when its panel closes.
- "Earlier" can be collapsed (remembered); a search always shows its matches there.
- "Needs you" in the sidebar shows only while a task needs the user. "Finished" below it counts main tasks that ended (done or failed) and were not opened since; a click opens the newest one.

## Running at once
No limit (user, 2026-12-29). The setting `runLimit` (0-8, default 0: none) has no control in the interface; the older `maxRunning` is ignored, so saved limits end. With a limit, extra jobs wait with status `queued`, shown as "Waiting for a free slot", and start in order. `stop(id)` on a queued job cancels it. A follow-up that waits is saved as `job.followUp: {text, files, before}`; when it is cancelled or the app restarts, its text joins the conversation and the task is as it was before. Tasks whose project has a branch operation running wait for its end.

## Choosing a model
The composer's agent picker is one menu grouped by agent: Claude, Codex, Gemini, Copilot, each a heading with its mark and its models beneath (names only, no descriptions). The user picks the model; the app never picks for them. The button shows mark and model name. The last choice is remembered per project (`settings.modelByProject`). A second small control sets effort when the model supports it, default "Auto": `autoEffort` in `savings.rs` picks Low, Medium or High from the text of the task, without asking a model. A harder reply can raise it, never lower it. The job keeps the level as `effort` and `autoEffort: true`, and the task shows it.
- `state().agents[].models: [{id, name, note, efforts:[string]}]`; `start({project, agent, model, effort, prompt})`. Validate model and effort against the list. Replies keep the job's model and effort. Job gains `model`, `effort`, and rows and the panel show the model name.
- Lists come from each signed-in account, never from a fixed plan table, and the last answer is kept in `models.json` (`askmodels.rs`, no model runs). They are asked again at startup (Copilot only once), after an account change and with "Check again" in Settings > Agents > Models.
- Order in Settings, the menu and the subagent list (`inOrder` in `models.rs`): "Auto", then type by type with the newest version first. Types go from strongest to lightest, as on the maker's own model page; Copilot, Perplexity and OpenCode offer many makers, so theirs go from A to Z. Efforts always go from low to high (`sortEfforts` in `savings.rs`). A subagent without a chosen model gets the first one that cannot charge extra, in the tool's own order where the list is A to Z.
- Other lists: permissions from most careful to most free, projects and changed files from A to Z, tasks newest first, and actions that remove something last.
- Every model has a checkbox there (`settings.models['agent/id']`). Older versions and models that may cost extra start off. A model that is off is not in the menu, cannot start a task and is not offered to subagents; replies to earlier tasks still work.
- Agents that are not installed or signed out are not in the menu or the sidebar. With none ready, the menu offers "Set up agents".
- claude: the `initialize` answer of Claude Code's stream-json channel, passed as `--model`, efforts via `--effort`. Until it has answered: `opus`, `sonnet`, `fable`, `haiku`. Fable and Mythos start off because Claude Code charges usage credits for them without asking when the plan does not include them. Names carry the version ("Opus 5.6"), and a run that reports a newer model id updates it.
- codex: read `models_cache.json` in `~/.codex` or the chosen account's folder, entries with `visibility:"list"`, with only the newest version of each type on at first (6.2 Sol, not 6 Sol) and naming them that way, number first: slug, display_name, description, supported_reasoning_levels[].effort. Pass `-m <slug>` and `-c model_reasoning_effort=<effort>`. Read the file again when it changes. If missing, offer only "Default".
- copilot: "Auto", plus the models its ACP server (`copilot --acp --stdio`, `session/new`) lists on plans that let the user choose. The empty chat this leaves in Copilot's history is removed again, only that one and only while it has no messages.
- gemini: `agy models`, efforts from low to high.
Handoffs that Claude makes on its own use the helper's default model.

## New project
"New project" beside "Add project" (rename that one "Open folder"). It asks for a name in a small dialog, creates the folder in `settings.projectsFolder` (default `~/dev`, changeable in Settings), runs `git init`, adds it and selects it. `newProject(name) -> {ok, path?, error?}`: reject empty names, path separators, `..`, characters and reserved names Windows forbids, and names that already exist. Never overwrite.

## Usage limits
In the sidebar each agent has a small ring (about 18 px) filled by percent used of its 5-hour limit only (Copilot: monthly credits; Grok: its one plan limit), with the percent beside it; the weekly limit appears only in the card. It keeps the agent's color, turns yellow from 80% and red from 95%, always with the number. Free models have no common limit, so they show today's jobs instead of a ring. Hover, focus or click opens a card with:
- every limit window: name ("5-hour limit", "Weekly limit", "Monthly credits"), bar, percent used and percent left, reset time in local time;
- tokens and jobs today;
- the forecast: "At this pace you run out around 6:40 PM", or "At this pace you will not run out before it resets". Take pace from samples of the last 60 minutes in the same window (at least 3 samples over 10 minutes with a rise); otherwise say "Not enough activity to predict yet". Always worded as an estimate.
- how old the reading is. After its reset time a reading counts as unknown until a new one arrives. Unknown shows an empty ring and "Shows after the next job", never 0%.
Limits come as percentages, so never state "tokens left"; the card says "Claude and Codex report limits as percentages, not tokens".

`state().usage.limits: { [agent]: { windows:[{id, name, usedPercent, resetsAt, forecast:null|{runsOutAt}|{lasts:true}}], readAt, note } }`. Keep samples in one small file in userData, 8 days at most.
Sources, all local or through the user's own signed-in tool:
- claude: stream-json lines `{"type":"rate_limit_event","rate_limit_info":{"unifiedWindows":{"five_hour":{"utilization":0.21,"resetsAt":<unix s>},"seven_day":{...}}}}` (utilization is 0 to 1). Arrives only while the app runs a Claude job. Between jobs, every 5 minutes while the window is open, ask Claude Code's own `/usage` command (`claude -p --output-format json --no-session-persistence`, `/usage` on stdin): it answers locally, with no model call and no tokens. Never send a real prompt just to read limits.
- codex: `rate_limits` in `token_count` events of the newest `~/.codex/sessions/**/*.jsonl`: `primary` and `secondary` with `used_percent`, `window_minutes` (300 is 5-hour, 10080 is weekly), `resets_at` (unix s). Read only file tails, every 60 s at most.
- copilot: `gh api copilot_internal/user --jq .quota_snapshots.premium_interactions` (`percent_remaining`, `entitlement`, `remaining`) and `quota_reset_date`; at start and every 15 minutes while the window is open. Credits may be shown as numbers. If gh is missing or it fails: unknown with a note.
- grok: `_x.ai/billing` over its agent connection, without a session, a model call or tokens: `config.creditUsagePercent` and `config.currentPeriod` with `start` and `end`. Every 5 minutes while the window is open. `grok usage` refuses on installations without its background service.

## Light theme
All text needs 4.5:1. Known faults: "All projects", "Settings" and "Ctrl N" in the sidebar were nearly invisible.

## Workspace
Five features. Every new bridge method takes exactly the arguments listed, validates them in the engine (known project, `safeFile` for paths), and returns `{ok:false, error}` in plain English on failure.

### Views
A tab row under the composer: **Tasks | Files | Changes**. Tasks is the present feed. Files and Changes act on the selected project; with "All projects" selected they use the composer's project and select it in the sidebar. Changes shows a count when there are any. A terminal button sits at the right end of the row (also Ctrl+`). Shortcuts: Ctrl+P go to file, Ctrl+Shift+F search, Ctrl+S save, all listed in button tooltips. Same quiet look as the rest of the app: same colors, radii, icons (`glyph` strokes) and menus.

### Terminal
A panel along the bottom of the main area, resizable by dragging or arrow keys on the grip, hideable without ending its shells. Tabs for several terminals, "+" for a new one, close button per tab. Opens in the selected project's folder. Copy with Ctrl+C when text is selected (otherwise it interrupts), Ctrl+V pastes, right click pastes. Colors and text size follow the app theme. Links open through the existing external path only. App shortcuts, except Ctrl+`, do not fire while a terminal has focus.
- `termOpen({project, cols, rows}) -> {ok, id?, title?}`: `portable-pty`, `powershell.exe -NoLogo`, cwd the project, `clean_env`. At most 8.
- `termInput({id, data})`, `termResize({id, cols, rows})`, `termClose(id)` (ends that whole process tree only), `terminals() -> [{id, project, title, buffer}]` so a recreated window can restore them. Buffer: last 200 KB per terminal.
- Events through `onUpdate`: `{type:'term', id, data}` batched about every 16 ms, `{type:'term-exit', id, code}`. Pause the pty when the unsent backlog passes 1 MB.
- Quitting ends all terminals.
- CSP: xterm adds style elements, so `style-src` gains `'unsafe-inline'` (header and meta). `script-src 'self'` stays.

### Files
Left: a file tree (folders first, collapsed at first, lazily rendered). Right: the open file in an editor: monospaced textarea with line numbers, Tab inserts two spaces or a tab to match the file, Save button and Ctrl+S, a dot when unsaved, and a question (Save, Discard, Cancel; an in-page dialog, never `confirm`) before leaving unsaved edits, including when the window closes. Images show as previews. Binary or files over 1 MB say so and offer "Open in VS Code".
- `files(project) -> {ok, files:[relative paths with /], truncated}`: `git ls-files -z --cached --others --exclude-standard`, existing files only; without git, a walk that skips `node_modules`, `.git` and links. At most 20,000.
- `readFile(project, path) -> {ok, kind:'text'|'image'|'binary'|'large', text?, url?, stamp}`; `url` is a data URL for images up to 5 MB.
- `writeFile({project, path, text, stamp}) -> {ok, stamp?, conflict?}`: existing files only. If the file changed since it was read, do not write; return `conflict:true` and let the user choose reload or overwrite (overwrite sends the new stamp from a fresh read). Keep the file's line endings and BOM. Files that are not valid UTF-8 count as binary. Write to a temp file beside it, then rename.

### Search
In the Files view, a box above the tree: typing filters file names; Enter or Ctrl+Shift+F searches text in all files. Results grouped by file with line number and the match highlighted; clicking opens the file at that line.
- `search({project, text, matchCase}) -> {ok, results:[{path, line, text}], truncated}`: `git grep -n -I -z --fixed-strings --untracked` (`--no-index --exclude-standard` without git), text passed with `-e`. At most 1,000 results, each line cut to 300 characters.

### Images and files in prompts
In the composer and the reply box: paste an image, drop files, or press the paperclip. Each shows as a small chip with thumbnail or name and a remove button. Typing `@` lists the project's files to pick from and inserts `@path`. Attachments can be sent without text; the message then reads "See attached."
- `attach({name, data:Uint8Array}) -> {ok, file?}` for pasted or dropped content; `pickFiles() -> {ok, files}` native picker. Both copy into `<userData>/attachments/<uuid><safe ext>`, at most 20 MB each and 10 per message, and return `{id, name, image:boolean}`. Copies older than 30 days are removed at start.
- `start` and `reply` accept `files:[id]`. The prompt gets a closing "Attached files:" list of `original name: full path`. claude: `--add-dir <attachments>`. codex: images as `localImage` input. gemini and copilot: `--add-dir <attachments>` and images inside the message. When launching a `.cmd`, pass such paths through environment variables like `MC_LAUNCHER`, never as raw text on the command line. Queued jobs keep their files.

### Commit and push
The Changes view: branch name, a checkbox per changed file (all on; unticked files stay unticked when the view is left), click a file for its diff, a message box, **Commit**, and **Push** with the number of commits waiting. "New branch" asks for a name. After a push to a GitHub remote on a branch other than the default, show "Open pull request" linking to `https://github.com/<owner>/<repo>/compare/<branch>?expand=1`.
- `gitState(project) -> {ok, isGit, branch, detached, ahead, behind, upstream, remote, pullRequestUrl, files, more?}`; at most 1,000 files, `more` counts the others, which a commit leaves out; never return credentials embedded in a remote URL.
- `commit({project, files, message}) -> {ok, error?}`: only the chosen files (`git add -A -- <files>` then `git commit --only -F - -- <files>`, message on stdin, names through `--pathspec-from-file`; include both names of a rename). Ten-minute limit, because hooks run. Without a configured name and email it returns `needsIdentity:true`; the page asks and saves them with `setIdentity({project, name, email})` (`git config --local`). Never `--no-verify`. Other staged files stay staged.
- `push(project) -> {ok, error?, pullRequestUrl?}`: `git push`, or `git push -u origin HEAD` without an upstream. Never force. `GIT_TERMINAL_PROMPT=0`, two-minute limit. A rejected push says the remote has newer commits (`rejected:true`) and offers Pull. Disabled without a remote.
- `pull(project) -> {ok, error?}`: `git fetch`, then `git merge --ff-only`. Refused when both sides have new commits or uncommitted changes are in the way. Never merges, rebases or discards.
- `newBranch({project, name}) -> {ok, error?}`: `git check-ref-format --branch`, then `git switch -c`.
- Warn before committing files that look like secrets (`.env*`, `*.pem`, `credentials*.json`) and leave them unticked.
- Refuse commit and branch actions while a merge or rebase is in progress, and show git's own message in short on failure.

### Undo the last turn
"Undo changes" in a finished main task puts back the files its last turn changed, subagents included.
- `work::undo` saves the folder (tracked and untracked, not ignored) as commits under `refs/tesseract/<task id>/before` and `after`, through a temporary index. The user's index, stash, HEAD and files are not touched. The agent gets its prompt only after `before` is saved; `after` is saved when the whole family has ended. `job.undo = {files, shared}` shows the button.
- Not saved without `.git`, with more than 50 MB of untracked files, or when it takes over 20 seconds (that folder is then skipped until the app restarts).
- `undoChanges(id) -> {ok, restored, kept, failed}`: only files that still equal `after`; the others are named in `kept`. New files are deleted, unless they were ignored before the turn. Commits stay. Everything is written to a temporary folder first, then replaced file by file.
- Refused while the family runs, while another task works in the folder, or when another task worked there or combined a copy into it during that turn.
- The refs go when the task leaves the history.

### Branch copies
A copy counts as missing only when its folder or `.git` is gone; one Git cannot open is kept. Ignored files are counted apart (`ignored`) from `uncommitted`, and only matter before the copy is removed. After a merge conflict (always aborted), "Ask the agent to resolve" sends the task a message to merge the base branch into its copy.

## Subagents (asked for by the user on 2026-12-21; replaces "Claude handoffs" everywhere)
**What the user gets.** A "Subagents" switch in the composer, beside effort. On: the main agent may start other agents and chooses which agent and model suits each part. Off: it works alone. Every subagent is its own task, shown branching under the task that asked for it, however it was started.

**Switch.** `start({..., subagents:boolean})`, stored as `job.subagents`, kept for replies and automatic continuations. The composer starts from the project's last choice, then from the "Allow subagents by default" setting (stored in the existing `handoffs.enabled`). Remove `handoffs.first` from the interface; old files still load.

**Tool.** `subagents.rs`, run as Tesseract's own executable with `--subagent-tool`. Two faces over the same calls:
- MCP over stdio for Claude (`--mcp-config`, allowed with `--allowedTools`), Codex (`-c mcp_servers...`, forwarding only the needed variables; Codex runs MCP servers outside its sandbox), Gemini and Copilot (`mcpServers` in `session/new`).
- A plain command, for use by hand and in tests.
Calls: `list_subagents()` gives each enabled, installed agent with its models, one line on what it is best at and how much of its 5-hour and weekly limit is left. `start_subagent({agent, model?, effort?, title, task, readOnly?})` returns an id at once. `wait_for_subagents({ids})` returns as soon as another one finishes, after at most 4 minutes (Claude and Codex, the others 45 seconds), or when the user writes to the waiting task. Each wait costs the agent a turn, so short waits waste usage. Each result (status, last message, changed files) is sent once while others still run (`resultOmitted` after that), and all of them once every one is done. One wait takes up to 50 ids, so its answer stays below the size cap. It also returns when a subagent asks for permission, with `approval: {request, tool, command, reason, text}`, which `answer_subagent({id, request, choice: allow|deny})` answers. For a read-only subagent it may allow only web pages; the rest is for the user. One that failed at its usage limit carries `next`, which tells the caller to give the unfinished part to another agent.

**Connection.** The tool talks to the running app over a named pipe with a random name, using a random token made for each job and passed only by environment. The token dies with the job. The app, not the tool, starts the subagent through the normal job path, so profiles, limits, permissions, logs and Stop all apply. Never put the token in arguments, logs, job files or errors. Validate every field and cap message size.

**Rules enforced by the app, not only by the prompt.**
- Any main agent may start any agent and model that is on, its own included. Which one is its choice, by what suits the part and what usage is left.
- Any level: a subagent gets the same tool, see Teams. App jobs always get `MISSION_CONTROL_HANDOFF=off`, so the older delegate script can't be used around the switch.
- No limit on how many subagents a task starts or runs at once; the prompt asks for as many as the task needs without wasting tokens. They don't count towards `runLimit`, otherwise parents waiting for children could block each other for ever.
- A subagent works in its parent's folder (`job.folder` for a branch copy) and uses its own agent's permission setting, not its parent's. A read-only or plan parent only gets read-only subagents.
- A main agent may allow or deny a permission request of its own subagents, once; "Always allow" stays with the user. The user sees the same request and may answer first. Requests from read-only subagents, and ones over 20 KB, are only for the user (`waitingForUser`).
- Disabled agents, signed-out agents and agents at 100% of a limit are refused with a sentence the main agent can act on.
- Stopping or losing the parent stops its subagents. Quitting too. A main task at a usage limit only pauses: its subagents go on, unless `onLimit` is `stop` or the user stops it, and its continuation tells it to collect their results.
- The agent's own built-in subagents are off (Claude: disallow its agent tool; Codex: `agents.enabled=false`; Copilot: `--excluded-tools`), so nothing works out of sight. Gemini has no switch for one run, so it is told not to use them, and any use shows as a step.
- A subagent hitting a limit ends as failed with that reason, so the main agent can choose another. It never becomes a needs-you card or an automatic continuation. A question at the end of its report does not either: its parent reads it.

**Prompt.** With the switch on, the main agent gets `PROMPT` and each subagent the text for its role, see Teams. Follow-ups to the main agent get a short reminder.

**Branching view.** Children follow their parent with a visible connecting line. A child of a child stays in the same family, indented under its own parent; protect against loops. Each row shows its agent's logo and model. The parent shows "2 subagents · 1 running". The parent's panel lists its subagents and a subagent's panel links back to its parent. A family is grouped by its most urgent member. Chats outside the app count as parents: their helpers' `parent` is `terminal-<session id>`.

## Teams (asked for by the user on 2026-12-24; builds on Subagents)
**What the user gets.** With Subagents on, a task can work like a company: the main agent is the **lead**, it starts **managers** who each run one team (Design, Frontend, Backend, Quality assurance, or whatever the task needs), and managers start **workers**. The Team tab shows who is under whom and what each one is doing.

**Shape.** Each subagent job has `role: 'manager'|'worker'` and `team` (a short name, up to 40 characters). A manager must name its team; a worker without one gets its parent's. A main task has neither and shows as "Lead". Older jobs have neither and show as workers.

**No limits.** Every subagent gets the subagent tool, so any of them can start others, at any depth and in any number. Nothing in the app caps this: the prompts say when it is worth it, and the Team tab shows how many agents work and how many tokens they used, with Stop for any branch. `maxRunning` still only counts main tasks.

**Tool.** `start_subagent` also takes `team?` and `role?` (default `worker`). `message_subagent({id, text})` sends a follow-up to a subagent of the caller, running or finished, in the same conversation, so fixes go back to whoever wrote the code. Each task only reaches the subagents it started itself: a permission request goes to the direct parent, or to the user. Windows notifications come only from main tasks and from requests no parent can answer.

**Messages.** `send_message({to, text, waitForReply?})` texts any other working agent under the same main task, whoever started it, up to 4,000 characters. `list_subagents` gives the caller's own id (`you`) and who else is at work (`working`). The text arrives during the other agent's turn, says who sent it and that it is not from the user, and shows as a step in that task and in both conversations with sender and recipient, never as a message from the user. It ends that agent's wait. It never wakes a finished agent. With `waitForReply` the call returns on the next message to the caller, when the other agent ends, or after the same time as a wait. In a read-only main task it only reaches read-only subagents. Agents that cannot read while they work (Grok, Kimi, free models) can send but not receive; the sender is told.

**Free models** can lead and be subagents, in any project.

**Ending.** A stopped or failed task at any level stops everything under it, except a main task waiting at a limit. A task that finishes while its subagents still work is resumed once, when the last one below it has ended, and told to collect their results; not if it was stopped, continued or waits for the user. A finished subagent cannot be removed while the task that started it may still need it. Finished tasks of a team that still works are kept, whatever the history size. A finished subagent whose own subagents still work reports `stillWorking: n`.

With Save usage on, workers get at most medium effort and managers and reviewers high. A reviewer always gets at least medium when its model has it.

**Team tab** (`company.js`, `company.css`). One family at a time as an organization chart: the lead on top, its direct subagents below, side by side and in as many rows as the width needs, everyone deeper stacked under their own manager. The chart never runs off the sides; if it is too tall it shrinks, to 80% at most, and then scrolls down. A card shows the agent's logo, role or team, title, current step, state and time; clicking it opens the task panel beside the chart. Above it: a family picker (newest first, working ones before finished), the number of agents, how many work or need the user, tokens used, and Stop. It updates live without losing the scroll position.

## Alone first, checks and review (asked for by the user on 2026-12-26; wins over Subagents and Teams where they differ)
**Why.** Published measurements and the app's own history agree: a team costs 3 to 10 times the tokens, gains on independent parts and loses on connected ones, each extra layer of managers tends to cost quality, agents in one folder overwrite each other, reviews seldom reached the author, and "done" was never checked. So the lead works alone unless a part is independent, needs wide reading or a review. Still no limit on how many agents there are or how deep they go.

**Prompts** (`broker.rs`): `PROMPT`, `REMINDER` (each further message to the main agent) and `role_prompt`. Read-only Claude agents run in plan mode; their prompt also says to write no plan file and to answer in the last message.

**Reviewer.** `role: 'reviewer'` is always read-only. `reviews?: [id]` names subagents of the caller whose work it checks. The app puts the user's request (the main task's prompt and later messages, at most 8,000 characters, start and end kept; a longer one is also saved as a file the reviewer can read) and the files those agents changed before its task. Its finished result carries `next`, which tells the caller to check the findings and send them to those ids.

**Results.** `wait_for_subagents({ids, all?})`: with `all` it returns only when every one is done, one asks for permission, a message arrives, or the wait is over. A finished result also has `minutes`, `tokens` (input and output) and `failedCommands`, facts to hold against the report. `list_subagents` gives a model `record: {done, failed}` from the stored subagents once there are three; stopped ones and usage limits don't count. Empty `efforts` are left out.

**Plan.** `plan({text?})`: with text it replaces the plan (up to 20,000 characters), without it returns `{text, at, by}`. One per main task, stored as `job.plan`. The lead and managers write; everyone in the family reads. It is added to the prompt when a task goes on after a limit, a crash or a restart.

**Own copies.** `start_subagent({ownCopy: true})` gives a subagent its own Git worktree, for workers that write at the same time.
- It starts from the caller's folder as it is now, uncommitted and untracked files included, saved the way Undo does it: temporary index, commits under `refs/tesseract/<subagent id>/`. No branch is made; the user's index, HEAD, stash and branches are never touched. Ignored files such as `node_modules` are not in it, and its prompt says so.
- Refused without Git, without a commit, for a read-only agent, or when the folder can't be saved (Undo's limits). The answer says to start it without `ownCopy`.
- `job.copy = {path, folder, state:'open'|'combined'|'discarded'}`. Here `path` is the copy and `folder` is the caller's folder. Subagents it starts work in the same copy.
- `combine_subagent({id, discard?})`, only for the caller's own finished subagents: a three-way merge of start, caller's folder now and copy (`git merge-tree --write-tree --merge-base`), written file by file with Undo's protection for files edited meanwhile. Returns `{files, conflicts, ignored}`; `ignored` names up to 20 files or folders that Git ignores, which are not combined and go away with the copy (its agent is told). Files with conflicts get the usual markers and the caller resolves them. The copy's state then is the new start, so more work after `message_subagent` can be combined again. Combines into one folder run one at a time. If anything can't be written, nothing counts as combined. When Git cannot mark a conflict in the file (for example, a binary file), both folders stay as they were. Resolve the difference before trying again.
- A lead that finishes while copies with changes are open is resumed once and told to combine or discard them. What stays open is kept, and the user can combine or discard it: `combine({id, discard?})` on the bridge, same rules.
- A combined, discarded or unchanged copy's folder is removed when the family has ended. One that can't be removed stays combined, and more work goes on in it. If such an agent gets more work, the copy is made again at the same path from the caller's folder. A folder with uncombined work is never deleted without the user or lead discarding it. Only folders under `<userData>/worktrees` that pass `assert_safe_dir` are ever removed.

**Checks.** `projects[path].checkCommand`: one line, set only by the user, like `runCommand`. Empty: nothing runs. `checkHint(project) -> {ok, command}` suggests one from the project's files (`package.json` test script that is not npm's placeholder, `Cargo.toml`, `go.mod`, pytest settings, a `.sln`), without running anything. A finished task that changed files offers the suggestion once per project: "Use" saves it, "No thanks" saves an empty command.
- It runs in the task's folder when a main app task ends as done, its family has ended, and files changed in that turn. Not for read-only tasks. The first prompt tells the agent the command.
- The app runs it, hidden, in the user's shell, for at most 10 minutes, then ends the whole process tree. A failure that took under 2 minutes is run once more; passing then counts as passed with `flaky`. If it fails again, `output` holds the end of both runs with their exit codes.
- `job.check = {state:'running'|'passed'|'failed'|'timeout'|'stopped', command, at, ms, round, flaky?, code?, output, testsChanged?:[path]}`. `output` is the last 8,000 characters. `testsChanged` lists test files and test settings changed in that turn. `status` stays `done` meanwhile, and the finished notification waits for the outcome.
- After a failure or timeout the app sends the output to the agent, at most twice in a row (`round`), saying: fix the cause, never weaken the check, and if it failed before your change or can't be fixed, say so with evidence. A fix goes on with the same Undo turn. If it changed no files, the check does not run again. After that, or after the second fix, the user is told that checks still fail. A message from the user starts the count again; a new turn, Stop, `stopCheck(id)`, Undo, a branch copy action, removal or quitting ends a running check. When a subagent gets more work meanwhile, the check starts over once the whole family has ended.

**Reviewing a turn.** `turnChanges(id) -> {ok, turn, files:[{path, status, added, removed, diff}], more}` compares Undo's `before` and `after`, without files that are back as they were before; `turn` names that pair; it fails with a sentence when there is none. `undoChanges(id, path?, turn?)` with a path takes back that one file under the same rules and keeps the rest undoable; without one, or with null, all of them. With an older `turn` it changes nothing and says "These changes are no longer the latest. Look again before undoing."
- The task panel's changes have "Last turn" and "All changes" when a last turn is there. Each file under Last turn has Undo.
- Clicking a line of a diff opens a note field under it. Notes collect above the reply box, each removable, and go out with the next reply as `path:line`, the quoted line and the note. They are kept per task until sent.

## Voice typing
The composer and reply microphones toggle native dictation. Ctrl+Alt+D also toggles it in Windows while Tesseract is running, including minimized or in the tray. First use asks to download whisper.cpp and Whisper small (about 195 MB). Audio is transcribed locally. Recording stops after two minutes. The app inserts at the saved selection without sending. External typing requires the original foreground window. Bridge: dictate() toggles recording and voiceUpdate reports progress. The phone page has the same microphones; see Phone access.

## Skills, plugins, long chats and planned work (asked for by the user on 2026-12-28; wins over earlier sections where they differ)
Every bridge method answers `{ok:false, error}` in plain English on failure, is listed in `ARGUMENTS`, `bridge.js` and the demo (`sample.js`), and is checked in the engine. New engine code goes in its own file; `jobs.rs` only gets the calls. New interface parts get their own file in `ui/`. Settings are never taken from an imported file when they run or connect to something.

### Skills
One list for all agents, in Settings > Skills and plugins. A skill is a folder with a `SKILL.md`.
- **Every switch counts in Tesseract only** (user, 2026-12-28). It is saved in `<userData>/switches.json` and never moves or changes the user's own folders or the agents' own settings. What has no switch yet is as it is outside Tesseract.
- A skill added in Tesseract goes to `<userData>/own-skills/skills/<name>`, so only agents started here see it: Claude as the plugin folder `tesseract`, Codex through `skills/extraRoots/set`, Copilot through `COPILOT_SKILLS_DIRS`, OpenCode through `skills.paths`, Gemini by a list in the first message. Off moves it to `<userData>/skills-off/<name>`.
- A skill of the user that is off: Claude gets `skillOverrides` and Codex `skills.config` at each start. The others are told in the first message of a task not to use it; OpenCode also gets a deny rule.
- About ten checked skills and plugins from GitHub are in the same lists, off, until they are added. The switch of a skill adds the pinned commit; the switch of a plugin asks first and says what it needs or sends.
- A shared skill lives in `~/.agents/skills/<name>` (Codex, Copilot and OpenCode read it), so it keeps working without Tesseract. Claude (`~/.claude/skills` and the `skills` folder of every separate Claude account), Gemini and any other agent that needs it get a directory junction to it. No administrator rights.
- A skill that only one agent has shows "Only Claude" and so on, with "Share with all agents": the folder is moved and a junction is left in its place, undone when any step fails. Two real folders with the same content count as one skill and are joined only when the user asks. With different content the row says so and the user picks which one to keep; the other is moved to `<userData>/skills-replaced`, never deleted.
- Folders without `SKILL.md`, and skills synced from claude.ai (`synced`), are never changed. Synced ones are listed as "From claude.ai" and have a switch too.
- **Removing a junction never removes what it points to.** Check that it is a link and remove only the link. Every path must stay inside its skills folder after links are resolved.
- Add from a folder or an `https://github.com/` link (a repository or a folder in it): fetch to a temporary folder without running anything, list the skills found, show each one's files and text, and copy only after the user confirms. Regular files only, no links, at most 1,000 files and 20 MB. The source and commit are remembered, and "Check for updates" shows the changed files before replacing anything.
- Typing `/` at the start of the composer or the reply box lists the skills that are on; the choice is sent the way each agent expects it, otherwise as a request to use the skill at its path.
- Bridge: `library() -> {ok, skills, plugins, connections}`, `skillAction({action, name, ...})`.

### Plugins
Each agent keeps its own plugin format and manager; Tesseract is one window on them. It lists the plugins of Claude, Codex, Gemini and Copilot, grouped by name with the agents that have each, and adds and removes them only through the agent's own commands (`<cli> plugin ...`). On and off count in Tesseract only: Claude gets `enabledPlugins` and Codex `plugins` at each start. Gemini and Copilot cannot be told at a start, so their plugins have no switch and only show their state. A plugin added to Claude here is turned off in Claude itself; one added to Codex is also on in Codex itself. Adding offers every agent whose manager accepts that source and tells per agent whether it worked. What a manager can't do is not shown. The page says that a plugin can run programs. The skills inside a plugin can be shared with the other agents as copies.
- Bridge: `pluginAction({action, agent, name, source?})`.

### Connections (MCP)
Set up once, passed to every agent when a task starts, next to Tesseract's own server and never written into the agents' own settings. `{id, name, on, kind:'program', command, args, env}` or `{id, name, on, kind:'web', url, headers}` (https, or http on this computer).
- Values of `env` and `headers` are secrets: encrypted by Windows as in `keys.rs`, passed through the environment or stdin, never in arguments, config files, logs, jobs or answers to the page.
- The agents' own permission rules stay in force: nothing is allowed in advance. Read-only tasks do not get connections. The name `tesseract` is taken.
- Bridge: `connectionAction({action, ...})` with `save`, `remove`, `switch`, `test`.

### Long chats
Setting `shortenAt`: `off`, 100000, 150000 (default), 200000 tokens. One setting, "Shorten long chats", in Settings > Usage.
- **During a turn** Claude gets `--autocompact <n>` and Codex `model_auto_compact_token_limit`. A step says "Context shortened".
- **Between turns**, when the last known context is at or above two thirds of the limit (Claude and Codex shorten it just below the limit themselves), the next message starts a new session behind the same chat, with any agent. No model is asked for a summary. The new session gets: the user's first request (at most 4,000 characters) and the newest later messages (at most 12,000 together; a long message keeps its start and end), the plan, the last result, the files changed, and the path of a text file with the whole conversation to look things up in, readable for that agent only. It is told that this is earlier conversation, not new instructions.
- The user keeps seeing one chat with one quiet line, "Continued in a fresh session". `job.sessions: [{agent, model, sessionId, ended}]` keeps the earlier ones. If the new session can't start, the old one is used.
- **Another agent in the same chat**: `reply({..., agent?, model?, effort?})` does the same with the chosen agent. The reply box gets the model menu. "Use another model" at a limit goes on in the same chat this way. Account switching stays manual, and nothing changes agent by itself.

### Send after this turn
`reply({..., after:true})` on a working task keeps one message as `job.next: {text, files}`, shown above the reply box with Edit and Remove (`cancelNext(id) -> {ok, text, files}`). It is sent when the turn, its subagents and its check have ended well. After a failure, Stop, a limit or a question it stays and the user decides. It survives a restart, but is not sent by the restart.

### Project notes
Facts every agent should know, per project, at most 8,000 characters, kept in `<userData>/notes` and edited in the project's settings. They are added to the first prompt of each new task and subagent, marked as notes. Agents can suggest one with the tool `suggest_note({text})` (300 characters); it counts only after the user accepts it, so that text from a web page can't become a lasting instruction.
- Bridge: `notes(project) -> {ok, text, suggested}`, `saveNotes({project, text, accept?, dismiss?})`.

### Planned tasks
`<userData>/schedules.json`: `{id, project, agent, model, effort, subagents, readOnly, prompt, when:{kind:'once'|'daily'|'weekdays'|'weekly', date?, day?, time}, on, last?, next}` in local time. They run only while Tesseract runs, and the page says so. One missed by less than 12 hours starts once at the next start; older ones are skipped and say so. Never two runs of the same one at a time. A clock button in the composer plans the written task; the list is under Planned in the sidebar, which is hidden while there are no plans. A changed or missing agent, model or project turns it off with a reason.
- Bridge: `schedules()`, `scheduleAction({action, ...})` with `save`, `remove`, `switch`, `runNow`.

### Preview
A Preview button opens the project's local page in a window of its own, beside the app. It has no bridge and no access to Tesseract. Only `localhost`, `127.0.0.1` and `[::1]`; other links open in the user's browser. Point at something, click it, and write a note: the note goes to the reply box with the page address, a short selector, the text and the size of the element. Text from the page is marked as page content, not instructions, and is limited to 1,000 characters.
- Bridge: `preview({project, url})`, `previewPick(on)`; picks arrive through `onUpdate` as `{type:'pick', ...}`.

### Phone access
Settings > General > Phone access, off by default. A web page served by the app shows the tasks on the user's phone: list, conversation, what was done between the messages (files, commands, errors), screenshots and videos, live progress, start, add a project, reply, stop, allow once, deny, and planned tasks with run now, on, off and remove. It works while the computer is awake and Tesseract runs.
- Way in: the server listens only on `127.0.0.1:47821`. An optional add-on, downloaded when access is first turned on, makes it reachable at `https://tesseract.NAME.ts.net` for devices in the user's own Tailscale network. Never open to the internet. Tailscale itself is not needed on the computer, only on the phone. No administrator rights.
- Add-on: `connector/` (Go, Tailscale's `tsnet`), one file in the data folder's `phone`, about 22 MB. `connector/connector.json` pins its release and SHA-256; it is checked before every start and never runs changed. It runs while access is on and ends with the app, also after a crash. Its sign-in stays in `phone/network` when access is turned off. It follows the computer's own route, so also a VPN, and sends no logs. `TS_`, `TSNET_` and `TAILSCALE_` environment variables do not reach it.
- Add-on output: one JSON object per line with `state` (`starting`, `signin`, `approve`, `https`, `certificate`, `ready`, `error`) and `link`, `host` or `error`. It removes every `Tailscale-*` header it gets and says itself who is asking. If it ends, it is started again after 5 seconds, later less often.
- A new add-on: `npm run connector` (needs Go) builds it and pins it; `npm run release` publishes it before the app.
- Pairing: a code of 8 characters, shown as text and QR. Works once, for 10 minutes, and ends after 5 wrong tries. The phone gets a cookie and a key for its page; the computer keeps only their hashes in `phone.json`, with the Tailscale login it was paired from. Removing a phone ends its access at once. The steps for the phone (Tailscale, scan, Home Screen) stay visible until the first phone is connected, and whenever a code is shown: without Tailscale on the phone the address does not exist.
- Every request needs the exact host, the paired cookie, the page's key and the same Tailscale login; changes also need the page's own origin. Requests marked as Funnel are refused, and so are people the computer was shared with.
- The phone gets only what its page shows, never settings, accounts, keys or other files.
- Pictures and videos: those the messages name, those the task made or used since it started, and those a tool returned (kept 30 days in the data folder's `attachments`). Only real files on this computer with a known picture or video ending, no SVG, the newest 60. The phone asks for them by ID, never by path; what a tool answered in text stays on the computer.
- It can never choose "Always allow"; an approval too long to show in full can only be denied on the phone, and allowed on the computer. An answer counts only for the request that was shown, and a change to a plan only for the plan as shown.
- Add project, next to the project of a new task: a new folder by name (`newProject`), or a folder already in `settings.projectsFolder` (`projectFolders()` lists their names, `addFolder(name)` adds one of those; no links, hidden folders or projects). Other folders are added on the computer.
- Every start, added project, reply, stop and answer has a key of its own, so a repeated request does it once. After a restart of the app, a request from before it is refused.
- Notifications: the project's name in bold, then a few words on what the task did (the first real sentence of its answer, otherwise its title); "Failed:" or "Needs you:" and the title when it did not finish. Web Push to pages on the Home Screen, when the window is not in front or the computer was not used for a minute. The key is protected by Windows. The text is encrypted for the phone.
- Voice typing: the microphones next to the reply and new task boxes record on the phone, at most two minutes, and send the recording to the computer (`/voice`, only from a connected phone), where the same Whisper turns it into text. The recording is deleted afterwards. While recording, the bar shows the sound and the time, as in the Claude app: the cross throws the recording away, the check mark puts the text into the box, and Send or Start sends it as soon as it is text. When another page is open by then, the text waits in the draft and is not sent. Whisper is set up on the computer; the phone cannot start the download. One recording is turned into text at a time.
- Opening: the page comes from its copy on the phone, and the list as it was last time is shown until the computer answers. The phone keeps that list (what the overview sends: titles, the start of each answer, open requests) until it is disconnected or refused. Conversations are only kept while the page is open; the five tasks on top are fetched ahead. A task that is not there yet shows its title and "Loading…". `/sw.js` carries a hash of the page's files, so a new version of the app replaces the copy, and an open page changes to it when somebody comes back to it.
- Page: `crates/app/phone`, plain files packed into the app. Server: `crates/app/src/phone.rs`.
- Bridge: `phone({action, id})`, actions `status`, `on` (also tries again), `off`, `code`, `forget`; answers with `state`: `off`, `downloading` or one of the add-on's.
