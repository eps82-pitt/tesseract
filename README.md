# Tesseract

A small Windows desktop app for running Claude, Codex, Gemini, Copilot, Grok, Perplexity, Kimi and OpenCode on your projects and seeing what each one is doing.

Open a folder, type a task, pick a model and press **Start**. The agent works by itself, and Tesseract tells you when it is done or needs an answer.

![Tasks from several agents, with subagents branching out below the task that started them](docs/images/tasks.png)

## What it does

- **All your agents in one window.** Tesseract runs each company's own command-line tool, so it uses the plans you already have.
- **Help when it pays off.** With **Subagents** on, the main agent works alone on connected work and starts others for independent parts, wide searches or a review. Agents that write at the same time can each get their own copy of the project. The **Team** tab shows what each one is doing and how many tokens it used.
- **Checks before "done".** Set a check command for a project, such as `npm test`, or accept the one Tesseract suggests. Tesseract runs it after a task changes files and sends failures back to the agent, up to twice.
- **Skills, plugins and connections in one place.** Turn skills and plugins on or off just for Tesseract, add popular ones from GitHub with a switch, and set up an MCP connection once for all agents. Type `/` to use a skill.
- **Long chats that stay cheap.** When a chat gets long, it goes on in a fresh session with the important parts. You still see one chat, and you can switch to another agent in it.
- **Plan.** Start a task at a set time while Tesseract is open.
- **Preview.** Open your project's local page, click something on it and leave a note for the agent.
- **Voice typing.** Click the microphone and speak. Or press Ctrl+Alt+D to dictate into any app while Tesseract runs. The first use downloads Whisper (about 195 MB); your voice stays on your computer.
- **You stay in charge.** An agent that needs permission asks you: allow once, always allow, or deny. You can also send it a message while it works.
- **Usage at a glance.** See how much of your 5-hour and weekly limits is left, and how many free OpenRouter requests are left today.
- **Review and commit.** Read the changes of the last turn or all of them, click a line to leave a note for the agent, then choose files, commit, pull and push.
- **Undo.** In a Git project, one click takes back what a task did in its last turn, or just one file. Files you changed afterwards stay as they are.
- **Editor basics.** File tree, search, quick edits and a terminal.
- **Light on memory.** Around 120 MB when idle.
- **Runs cooler.** Agents and checks share at most half of the processor. You can turn this off.
- **Updates itself.** It asks when a new version is ready, then updates and reopens, or waits until you quit.

| Review changes | Check your limits |
| --- | --- |
| ![Changes view with file differences and a commit box](docs/images/changes.png) | ![Usage card with the 5-hour and weekly limits](docs/images/usage.png) |
| **Decide what agents may do** | **Choose your models** |
| ![A task asking for permission, with Allow once, Always allow and Deny](docs/images/approval.png) | ![Agents and models with a checkbox for each](docs/images/models.png) |

![Team chart: the main agent, its managers and their workers](docs/images/team.png)

## Set it up

You need Windows 10 or 11 (64-bit), [Git](https://git-scm.com/download/win), and at least one of the agents below.

### 1. Install Tesseract

Download `Tesseract-Setup-….exe` from the [latest release](https://github.com/eps82-pitt/tesseract/releases/latest) and run it.

The installer is not signed, so Windows may say "Windows protected your PC". Choose **More info**, then **Run anyway**.

### 2. Install the agents you want

The setup guide opens the first time you start Tesseract. Choose **Install**, then **Sign in**, next to each agent you use. You can open the guide again, or add agents later, in **Settings > Accounts**.

To do it yourself instead, run the lines you want in PowerShell. These commands for Claude, Codex and Copilot need [Node.js](https://nodejs.org) 22 or newer:

| Agent | Command | You need |
| --- | --- | --- |
| Claude | `npm install -g @anthropic-ai/claude-code` | A paid Claude plan or API account |
| Codex | `npm install -g @openai/codex` | A ChatGPT account |
| Gemini | `winget install --id Google.AntigravityCLI --exact` | A Google account |
| Copilot | `npm install -g @github/copilot` | GitHub Copilot |
| Grok | `winget install --id xAI.GrokBuild --exact` | A Grok account |
| Perplexity | `winget install --id Anomaly.OpenCode --exact` | A Perplexity API key, paid per use |
| Kimi | `winget install --id MoonshotAI.KimiCodeCLI --exact` | A Kimi account |
| OpenCode | `winget install --id Anomaly.OpenCode --exact` | An account or key for DeepSeek, Qwen, Mistral or another provider |

If you installed one yourself, restart Tesseract so it finds it.

### 3. Sign in

If you skipped the guide, open **Settings > Accounts** and choose **Sign in** next to each agent. For Perplexity, paste your API key there. Tesseract opens that tool's own sign-in and never sees your password.

For Copilot credits and GitHub account switching, also install the [GitHub CLI](https://cli.github.com).

### 4. Start your first task

Choose **Open folder**, type what you want done, choose a model and press **Start**.

## Good to know

- **Agents can change files and run commands** in the project you choose. Use Git, and review the changes before you commit. **Settings > Agents** sets what each one may do, from read-only to **Allow everything**. Each project can also allow other folders.
- **Branch per task** (Settings > Projects) gives each task its own copy, so tasks running side by side cannot overwrite each other.
- **Your data stays on your computer**, in `%APPDATA%\Tesseract`. Your prompts and code go only to the agents you use. Tesseract itself only looks for updates, on GitHub, npm and winget.
- **Free models** are optional. Under **Settings > Accounts > Add a service**, pick a service marked Free or Free trial (such as OpenRouter), create your own account and paste its API key. They run in [OpenCode](https://opencode.ai). Prompts and code go to outside companies that may keep them, so do not use them for private projects.

## If something is wrong

| Problem | Try |
| --- | --- |
| An agent says "Not installed" | Run its command in PowerShell (`claude`, `codex`, `agy`, `copilot`, `grok`, `kimi` or `opencode`). If that works, restart Tesseract. |
| An agent is signed out | **Settings > Accounts > Sign in** |
| No usage is shown | It appears after the first task or within a few minutes. |
| Tesseract does not update | **Settings > General > Check for updates**, or install the latest release over the old one. |

Still stuck? [Open an issue](https://github.com/eps82-pitt/tesseract/issues) with what you did and what you saw.

## Build it yourself

You need [Rust](https://rustup.rs) and [Node.js](https://nodejs.org).

```powershell
git clone https://github.com/eps82-pitt/tesseract.git
cd tesseract
npm start          # run it
npm test           # run the tests
npm run dist       # build the installer into dist\
```

Rust and [Tauri](https://tauri.app), with a page in plain JavaScript. `crates/engine` runs the agents, `ui` is the page. Opening `ui/index.html` in a browser shows the interface with made-up data. How it all works is in [docs/SPEC.md](docs/SPEC.md) and [docs/SETTINGS.md](docs/SETTINGS.md).

## License

[MIT](LICENSE). The bundled terminal, [xterm.js](ui/vendor/LICENSE), is also MIT.

Tesseract is not made or endorsed by Anthropic, OpenAI, Google, GitHub or Microsoft. Their names and logos belong to them.
