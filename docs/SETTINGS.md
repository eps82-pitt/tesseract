# Settings: spec

Builds on SPEC.md (same owners, style, safety and design rules). Build this only after the Workspace features exist.

## Shape
Settings becomes a full view, not a small dialog: section list on the left, one section at a time on the right, a search box on top. Ctrl+, opens it, Escape returns. Every change saves at once (no Save button) and shows "Saved" briefly; anything destructive or account-related asks first with an in-page dialog. Sections: Accounts, Agents (with limits), Projects, Notifications, Appearance (with terminal and editor), General (startup and closing, phone access, shortcuts, history, backup, updates). `settingsView.open` still takes the older names `usage`, `terminal`, `shortcuts` and `history`. Rarely used settings sit in closed parts that the search opens. Only connected services and installed agents are listed; the rest is under "Add a service".
All values are validated in `settings.rs`; unknown or bad saved values fall back to defaults; old settings files keep working.

## Accounts
Order: Claude, Codex, Gemini, Copilot, Grok, Perplexity, Kimi, OpenCode, then Free models, then GitHub. Free models comes last in the model picker and usage too.
A row per connected service: logo, name, account and plan, and a Manage button for signing in again, adding an account and signing out. The state shows only when something is wrong.
The app never reads, copies, stores or shows login tokens or credential files. It only runs each tool's own commands. Emails are shown only here, never logged or saved in jobs.
- claude: `claude auth status --json` (`loggedIn`, `email`, `subscriptionType`), `claude auth login`, `claude auth logout`.
- codex: `codex login status`, `codex login`, `codex logout`.
- copilot: `copilot login`; there is no status command, so show "Connected" after a successful credits reading or job, else "Unknown".
- github: `gh auth status --json hosts` if supported, else its text without the token line; `gh auth login --web`, `gh auth logout`, `gh auth switch --user <name>`.
- gemini: `agy login`, `agy logout`; state from `agy login --status` (exit 0 is signed in).
- grok, kimi, opencode: `grok login`, `kimi login` (no sign-out command), `opencode auth login`; state from the model list. perplexity: an API key, encrypted by Windows for this user (`keys.rs`) and never returned to the page.
- Sign in opens the app's own terminal running that command, because these tools are interactive. The row refreshes when the command ends. A tool that is not installed shows Install instead. Status checks: 15 s limit, run when the section opens and, for accounts that are not connected, when the window gets the focus.

**Switching.** Extra accounts are named profiles, each with its own config folder under `<userData>/accounts/<agent>/<uuid>`, passed by environment: `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `COPILOT_HOME`. "Default" sets nothing and uses the normal login. GitHub uses `gh auth switch`. Add (name it, then sign in), rename, choose, remove (asks; signs out first, then deletes only that profile folder after checking it is directly inside `accounts/<agent>`; never the default). A job records its profile, and replies use the same one. Switching is always manual: never rotate accounts automatically or suggest it when a limit is reached. Limits and samples are kept per profile. Terminal-session watching stays on the default Claude folder.

## Setup guide
`welcome.js` opens by itself while `welcomed` is false, which is only the case for a new user: settings saved by an older version count as welcomed. Steps: welcome, connect your AI, permissions, how agents work, appearance, projects. Then a short tour points at the real controls. Every choice is saved at once with the normal settings. Skipping or finishing sets `welcomed`. Settings > Accounts > Open setup guide opens it again.

## Gemini
Replace the "not set up" stub. CLI `agy` 1.6 (installed by winget as `Google.AntigravityCLI`; also look in `%LOCALAPPDATA%\Microsoft\WinGet\Links` and its package folder, since PATH may be stale).
Verified with a real signed-in run (samples: `docs/samples/gemini-run.jsonl`, `docs/samples/gemini-usage.json`; copy what tests need into `test/`):
- Run: `agy acp`, see SPEC.md. `session/set_mode` takes `plan`, `accept-edits` or `auto`, `session/set_model` the full model id with its effort. `--dangerously-skip-permissions` only for Allow everything.
- The older `stream-json` lines (`init`, `step_update`, `result`) are still read for helper logs.
- Follow-ups: `session/resume`, also for conversations started before.
- Signed in: `agy login --status` exits 0. Sign in: `agy login`.
- Models: `agy models` prints `id<TAB>name (Effort)`, for example `gemini-4-hydrogen-high<TAB>Gemini Hydrogen (High)`. The effort is the last part of the id. Show one model per name ("Gemini Helium", "Gemini Hydrogen") with its efforts in the effort control; "Default" means high.
- Limits: `agy usage --json` gives `command.data.groups[].buckets[]` with `window` (`5h`, `weekly`), `remaining_fraction` and `reset_time`. It uses no tokens. Poll like Claude's `/usage`.

## Free models: a key per service (replaces OmniRoute, decided 2026-12-24)
Agent `free`, "Free models". It runs in OpenCode, like Perplexity, which talks to every service itself; no server of our own. Services are a fixed table in `crates/config/src/providers.rs`, checked by hand on each service's own pages.
- Bridge: `freeModels({action, provider?, key?})`, actions `status`, `left` (adds `left:{<service>:{limit,left}}`, the free requests left today; only OpenRouter tells), `save`, `remove`, `test` (each for one provider) and `install` (OpenCode through winget in the app terminal). Every answer is `{ok, error?, note?, installed, providers}`, and `install` adds the terminal's `id` and `title`; `accounts()` has the same fields in its `free` row.
- Provider: `{id, name, cost:'free'|'trial'|'paid', limits, privacy, card:boolean, signup, keyPage, steps:[string], hint, keySaved:boolean, models:[{id,name}]}`. `limits`, `privacy` and `steps` are plain sentences for the user; `hint` is what a key looks like, such as `gsk_…`; `signup` and `keyPage` are https links.
- OpenCode's own free models are a service without a key (`opencode`, `noKey:true`), last in the list once OpenCode has listed them. They start off, and need no Test or Remove; "Refresh models" asks OpenCode again.
- `save` first asks the service for its models with that key. A refused key is not saved. The answer also gives the models, of which only free ones that can use tools are kept.
- Keys are encrypted by Windows for this user (`keys.rs`), one file per service, sent only to that service and to OpenCode through its environment, and never returned to the page, logged or saved in jobs.
- Model ids are `<provider>/<model>`. They work in every project; prompts and code go to outside companies, which each service's privacy text says. Never use subscription logins here.
- Settings > Accounts: one "Add a service" dropdown lists every service with a Free, Free trial or Paid label. Picking one shows its limits, the steps, links to sign up and to the key page, and a field for the key. Services in use are listed with Test and Remove in a closed "Free models" group.

## Agents
- `enabledAgents`: turned-off agents disappear from the picker, sidebar usage and handoffs. At least one stays on.
- `defaultChoice {agent, model, effort}` for all projects, and per project. This prefills the picker; the user can always change it.
- Permissions: claude as now; codex `read-only` or `workspace-write`; copilot edits allowed or read-only; gemini plan, accept-edits, auto. Each also has "Allow everything" as its last option, which skips every check for that agent in every project: off by default, confirmed first, never imported. See SPEC.md, Project access.
- Handoffs: `handoffs {enabled, first:'codex'|'copilot'}`. Pass `MISSION_CONTROL_HANDOFF=off|codex|copilot` to Claude jobs. The delegate script lives outside this repo and will read it.
- `instructions`: up to 4,000 characters for all agents plus per-project text. Added to the start of a new job's prompt under "Standing instructions from the user:"; the job's own title and stored prompt stay as typed. Not repeated on replies.

## Usage
- `saveUsage`: on by default ("Reduce AI usage"). New tasks ask for focused reads and short answers. Subagents get at most Medium, and Low when read-only with none chosen, where the model supports it (`savings.rs`).
- `runCooler`: on by default ("Run cooler"). The agents, the checks and everything they start share at most half of the processor, through one Windows job object (`cool.rs`). It counts at once, also for running tasks. The user's own terminals are not capped.
- `warnAt` 50 to 95 or off, default 80: one notification per agent, window and reset period, and none on first launch for limits already passed.
- `onLimit`: `ask` (default), `wait`, `stop`. A job that ends on a usage limit gets status `needs-you`, need.kind `limit`, with buttons "Continue after reset (time)", "Use another agent", "Leave it". `wait` does the first by itself: the job becomes queued with `notBefore` at the reset time plus one minute, survives a restart, resumes the same session, and shows "Continues at 5:13 PM". At most three automatic continuations per job. Subagents of the job go on meanwhile, except with `stop` or "Leave it" and "Use another agent". "Use another agent" fills the composer with the prompt and a note that earlier changes may already be in the folder.

## Projects and Git
- `projects[path]`: default choice, instructions, `runCommand` (a Run button opens it in the terminal), and optional one-line `checkCommand`. The app runs this in the selected shell after a writable main task changes files. Suggestions run only if the user saves them. Opened from a project's menu and from Settings. `name` (up to 100 characters) is what Tesseract calls the project; the folder keeps its name, and the folder's name or an empty one removes it. A project's menu also has "Open file location" and "Rename".
- `branchPerTask` (off by default, also per project) and `branchName`, default `{agent}/{title}`, made safe and unique. When on, a new job in a Git project runs in its own worktree at `<userData>/worktrees/<project>-<id>` on a new branch from the current commit, so parallel tasks cannot overwrite each other. Uncommitted changes are not carried over; say so before starting when there are any. The job's Changes, Files, Terminal and "Open in" use that folder. The finished job offers "Open changes", "Merge into <branch>" (only when the main folder is clean; stop and explain on conflict, leaving nothing half-merged) and "Remove copy" (asks when it holds uncommitted or unmerged work; never forces without that answer). Branches are never deleted automatically.

## Notifications
Per event (finished, failed, needs you, limit warning) on or off, sound on or off, quiet hours from and to (may cross midnight; needs-you notices wait until they end).

## Startup and closing
Open with Windows (`app.setLoginItemSettings`, packaged app only; explain when run from source), start hidden in tray, and what closing does while tasks run: ask, keep in tray, quit.

## Appearance
Theme dark, light or match Windows (live changes); accent from six tested choices with 4.5:1 text contrast in both themes; density comfortable or compact; text size as now.

## Terminal and editor
Shell: detected ones only (Windows PowerShell, PowerShell 7, Command Prompt, Git Bash); terminal font size 10 to 24. "Open in": detected ones of VS Code, Cursor, Visual Studio, File Explorer.

## Shortcuts
A list of every app shortcut, each changeable by pressing new keys. Refuse duplicates and keys Windows or text editing need; reset one or all.

## History and updates
- Keep tasks: 100, 300 (default) or 1,000, and "Clear finished tasks" (asks; app records only, never project files or the agents' own histories). A search box above the task list covers every task's title, prompt, result and messages, never command output.
- Export and import settings as JSON, without keys, accounts or project paths unless ticked. An import never lowers how many finished tasks are kept. A damaged `settings.json` is kept as `settings.json.damaged`.
- About: app version and each agent tool's version with "Check for updates": show the installed and newest version of each tool and offer its own update command in the terminal (winget's for a tool winget installed). The app itself has no update server yet, so say "Updates are installed by hand for now".

## Bridge additions
`accounts()`, `accountAction({agent, action, profile?, name?})`, `freeModels({action, provider?, key?})`, `projectSettings({project, values})`, `limitChoice({id, choice})`, `worktree({id, action})`, `clearHistory()`, `searchJobs(text)`, `exportSettings(options)`, `importSettings()`, `versions()`. Exact parameters, validated in main, plain-English errors.

## Decisions where this differs from SPEC.md (this file wins)
- Retention: up to 1,000 stored tasks. Summaries only stay in memory, so the 250 MB budget must also hold with 1,000 tasks.
- Attachments: each message gets its own folder `<userData>/attachments/<job id>/`, and only that folder is passed to the agent. Move files there when the task starts.
- Copilot cannot resume. For it, "Continue after reset" starts a new task with the original prompt plus "Some of this may already be done; check the folder first", linked to the old one.
- `termOpen` gains `shell` (an id from the detected list) and `openIn` accepts any detected editor id. Never accept a path from the page.
- Worktree folder: `<userData>/worktrees/<first 24 safe characters of the folder name>-<first 8 of the job id>`. Turn on `core.longpaths` for that worktree's commands.
- Merge conflict: `git merge --abort`, then confirm the branch, commit and clean state equal those recorded before. If not, stop and show exactly what to check. Never reset or clean.
- `state().usage` reports the profile in use for each agent (`profile` id beside its limits). Samples are stored under `<agent>/<profile>.<window>`; existing samples belong to the default profile.
- Profiles exist for claude, codex and copilot only. Gemini has one account (sign out and in to change it). GitHub uses `gh auth switch`, which also changes git pushes and the credits reading; say so before switching.
- Free models: usage shows jobs and tokens today and over 7 days (from the saved task history), and for each service what is left today if it tells, otherwise the jobs of today and its limit in words. Never a guessed number.
- Finding tools: `agy.exe` from PATH, then `WinGet\Links\agy.exe`, then `WinGet\Packages\Google.AntigravityCLI_*\agy.exe`.

## Finished modules to connect (do not rewrite)
`accounts.rs`, `gemini.rs`, `versions.rs` are written, reviewed and tried against the real tools. They start tools through `run_tool` in `proc.rs`, because Windows cannot run `codex.cmd`, `copilot.cmd` or `npm.cmd` directly. Pass full paths from `findCli` in `files` (`claude, codex, gemini, copilot, github: gh, npm, winget`).
`worktrees.rs` and `rules.rs` are finished too. `merge()` returns `needsCommit` when the task's copy has uncommitted work: offer "Commit and merge" there, using the task title as the message.

## App updates
`update.rs` asks GitHub for the newest release when the installed app starts and every 6 hours, downloads the installer in the background and compares it with the SHA-256 GitHub lists. Once it is ready, a dialog asks once per version whether to update now, but never while a task runs or another dialog is open. It installs when Tesseract quits, or at once from that dialog or "Restart to update", which refuses while a task runs and opens Tesseract again afterwards. `npm run release` publishes a version.
