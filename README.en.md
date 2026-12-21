<div align="center">

<img src="apps/desktop/src-tauri/icons/128x128@2x.png" width="88" height="88" alt="Pivor" />

<h1>Pivor</h1>

<p><strong>Local MCP server for orchestrating coding agent CLIs</strong></p>

<p>
  <a href="https://github.com/catbuli/pivor/releases"><img src="https://img.shields.io/github/v/release/catbuli/pivor?display_name=tag&style=flat-square&color=10b981&label=Release" alt="Release" /></a>
  <a href="https://github.com/catbuli/pivor/actions/workflows/check.yml"><img src="https://img.shields.io/github/actions/workflow/status/catbuli/pivor/check.yml?style=flat-square&label=CI" alt="CI" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-Apache%202.0-1d2025?style=flat-square" alt="License: Apache 2.0" /></a>
  <a href="https://github.com/catbuli/pivor/releases"><img src="https://img.shields.io/badge/Platform-macOS%2013%2B%20Apple%20Silicon-1d2025?style=flat-square&logo=apple&logoColor=white" alt="Platform" /></a>
</p>

<p>
  <a href="README.md">简体中文</a> · <strong>English</strong>
</p>

<p>
  <a href="#features">Features</a> ·
  <a href="#architecture">Architecture</a> ·
  <a href="#quick-start">Quick Start</a> ·
  <a href="#supported-agent-clis">Supported CLIs</a> ·
  <a href="#mcp-tools--cli">MCP Tools</a> ·
  <a href="#build-from-source">Build from Source</a>
</p>

</div>

---

Keep working in your usual MCP client and delegate code reviews, isolated changes, debugging, or long-running tasks to **Codex**, **Antigravity**, **Claude Code**, **ZCode**, **DeepSeek Harness**, and **Hermes** installed on your machine.

Pivor runs in the background to handle concurrent scheduling, native session resume, cross-Agent handoffs, Git worktree isolation, and one-time approvals, paired with a lightweight desktop app for configuration, monitoring, and live topology viewing.

| Scenario | How Pivor Handles It |
| --- | --- |
| Switching windows and copying diffs across Agents | Dispatch, resume, and hand off from one primary client via 12 MCP tools |
| Parallel edits overwriting each other | Built-in same-directory write protection plus dedicated Git worktrees and `pivor/*` branches |
| Closing a window or disconnecting kills long tasks | Detached Rust background service with inactivity warnings, auto-stop, and process tree cleanup |
| Worrying about key custody or cloud uploads | Loopback-only, zero telemetry; never stores API keys or credentials (each CLI manages its own) |

---

## Features

- **Unified MCP Entry Point**: Supports both `stdio` and Streamable HTTP, compact responses, and structured `output_schema` validation, exposing 12 tools and 3 collaboration prompt templates.
- **Named Agent Presets**: Save preferred models, reasoning effort, permissions, worktree settings, and role instructions for any installed CLI, then delegate directly by name or role.
- **Cross-Agent Handoff & Context Summary**: Hand off a completed turn to another Agent or CLI for independent review or follow-up. Handoffs default to read-only, selectively sharing the turn, session, or authorized upstream chain, with an optional built-in **Context summary** step to compress history.
- **Detached Rust Background Service**: Closing the desktop window or disconnecting a client never interrupts running tasks. Includes concurrent scheduling, same-directory write protection, inactivity warnings and automatic stops, paginated output reading, and process tree cleanup.
- **Native Session Resume & Cross-Chat Search**: Continue conversations using each CLI's native session ID. Search past sessions by directory, CLI, named Agent, or keyword even after switching chats.
- **Git Worktree Isolation & Human Approval**: Automatically or manually isolate write tasks in a dedicated Git worktree and `pivor/*` branch with desktop diff inspection and cleanup. Optional per-CLI approval lets you approve or deny edit operations one at a time in your conversation or the desktop app.
- **Live Topology View & Native Desktop App**: Built with Tauri 2 + React in a macOS System Settings-inspired layout, featuring a live Agent collaboration topology view, English / Simplified Chinese UI, light and dark themes, system tray status, native notifications, and update checks.
- **One-Click Client Setup**: Scans, backs up, and writes MCP configs and delegation skills (`SKILL.md`) for supported clients, with built-in protocol self-checks and connection diagnostics.
- **Local-First & Zero Telemetry**: Listens only on loopback with separate random bearer tokens. Never uploads your code or configuration and never stores model provider API keys or account tokens.

---

## Architecture

```mermaid
flowchart LR
    subgraph Entry["Entry Points"]
        Client["Primary MCP Client<br/>Antigravity · Codex · Claude, etc."]
        Bridge["pivor mcp<br/>stdio bridge"]
        Desktop["Tauri 2 Desktop App<br/>Settings · Topology · Approvals"]
    end

    subgraph Service["pivor serve (Detached Rust Service)"]
        API["MCP / Management API"]
        Core["Scheduler · Write Lock<br/>Git Worktree · Approvals"]
        DB[("SQLite<br/>Settings · Tasks · Sessions")]
        Adapters["CLI Adapters"]
    end

    subgraph CLIs["Local Agent CLIs"]
        Codex["Codex (codex)"]
        Agy["Antigravity (agy)"]
        Claude["Claude Code (claude)"]
        ZCode["ZCode (zcode)"]
        DSH["DeepSeek Harness (dsh)"]
        Hermes["Hermes (hermes)"]
    end

    Client -- "stdio" --> Bridge --> API
    Client -- "HTTP /mcp" --> API
    Desktop <-- "HTTP + SSE" --> API
    API --> Core
    Core <--> DB
    Core --> Adapters
    Adapters --> Codex & Agy & Claude & ZCode & DSH & Hermes
```

---

## Quick Start

### 1. Install Pivor

Download a release from [GitHub Releases](https://github.com/catbuli/pivor/releases) (prebuilt binaries currently target **macOS 13.0+ Apple Silicon**):

- **Desktop App (includes bundled CLI)**: Download `Pivor_<version>_aarch64.dmg` and drag `Pivor.app` into **Applications**.
- **Standalone CLI**: Download `pivor-aarch64-apple-darwin.tar.gz`, extract it, and place `pivor` on your `PATH`.

> [!NOTE]
> Verify downloads against `SHA256SUMS.txt` from the same release. Default builds use ad-hoc signing; if macOS blocks the first launch, go to **System Settings → Privacy & Security** and click **Open Anyway**.

### 2. Connect Your MCP Client

Make sure the local Agent CLIs you want to use are installed and authenticated, then connect your primary client using either method:

- **Desktop App**: Open Pivor, select your client under **Local CLIs**, and click **Install MCP**.
- **CLI**: Start the service (by opening the app or running `pivor serve`), then run:

```sh
pivor connect --scan              # Scan supported local clients
pivor connect                     # Interactive selection and installation
pivor connect --client codex      # Install for a specific client (codex / antigravity / claude / zcode / deepseek / hermes)
```

Reload MCP or start a new chat in the target client to activate the tools. For manual stdio setup, point `command` to the absolute path of `pivor` with `args` set to `["mcp"]`.

### 3. Delegate Tasks from Your Primary Client

CLIs with a read-only mode use it by default. To allow file edits, select the target CLI under **Local CLIs** in Pivor and enable **Allow edits**. Handoffs and every resumed turn in a handoff session still default to read-only; get user authorization and explicitly pass `permission: allow_edits` for each write turn.

Try asking your primary client directly:

- `Use Codex in read-only mode to review the current git diff and flag edge cases.`
- `Ask the Design Agent to review this settings page and prioritize usability issues.`
- `Dispatch a task to Antigravity in an isolated worktree to investigate and fix the error in src/.`
- `Find my previous Codex session for this repo and resume it to add unit tests.`
- `Ask Claude Code to review the changes in the Codex worktree in read-only mode. Leave out the Codex answer.`

---

## Supported Agent CLIs

Pivor receives tasks through MCP and starts a local CLI to execute them.

> **Legend**: ✅ Integrated · 🚧 Upstream capability available, not yet integrated · ❌ Unsupported by current invocation · ❔ Unconfirmed

| Feature | Codex | Antigravity | Claude Code | ZCode | DeepSeek Harness | Hermes |
| --- | :---: | :---: | :---: | :---: | :---: | :---: |
| Executable | `codex` | `agy` | `claude` | `zcode` | `dsh` | `hermes` |
| Adapter CLI version | `0.177.4` | `1.5.30` | `2.1.311` | `0.18.4` | `0.3.0-rc.4` | `v0.23.6` |
| CLI runtime verification | Verified | Verified | Pending | Verified | Core flows verified | Partial |
| Native account authentication | ✅ | ✅ | ❔ | ✅ | ✅ | ❔ |
| Read-only / plan mode | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ |
| Allow edits | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Browse models in Pivor | ✅ | ✅ | ✅ | ✅¹ | ✅ | ❌ |
| Per-task model override | ✅ | ✅ | ✅ | ✅² | ✅ | ✅ |
| Per-task reasoning effort | ✅ | ✅ | ✅ | ✅² | ✅ | ✅ |
| Native session resume | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Workspace file references | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Git worktree isolation for write tasks | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Output schema constraints | ✅ | ✅³ | ✅ | ❌ | ❌ | ❔ |
| Confirm cancellation of a running task | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ |
| Human approval | ✅ | ✅ | 🚧 | 🚧 | ✅ | 🚧 |
| Automatic review | 🚧 | 🚧 | 🚧 | ❌ | 🚧 | ❔ |
| Command network controls | ✅ | 🚧 | 🚧 | ❌ | ❌ | ❔ |
| Additional writable directories | ✅ | 🚧 | 🚧 | ❌ | 🚧 | ❔ |

<sub>¹ Built-in fixed Coding Plan catalog only (GLM-5.4 / GLM-5.3 / GLM-5.3-Flash). · ² Applies to new sessions only; resumed sessions keep native settings. · ³ Standard mode only; unsupported in ACP approval mode.</sub>

### MCP Client Setup

Connect Pivor from any of these clients to dispatch tasks to any available CLI above.

| Feature | Codex | Antigravity | Claude Code | ZCode | DeepSeek Harness | Hermes |
| --- | :---: | :---: | :---: | :---: | :---: | :---: |
| One-click MCP setup | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Delegation skill setup | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| macOS desktop version | ChatGPT `26.1204.51411` | Antigravity `2.39.0` | — | ZCode `4.2.1` | — | — |

<details>
<summary><strong>Platform-Specific Notes (DeepSeek Harness / ZCode / Claude Code / Hermes)</strong></summary>

#### DeepSeek Harness (`dsh`)
- **Verification scope**: On macOS arm64, `dsh 0.3.0-rc.4` and an isolated local mock model verified model discovery, new and resumed headless and ACP sessions, and one-time approvals and denials. The native account authentication verification used `0.2.2-rc.5`. Host sandbox restrictions prevented verification of cancellation while Bash was running on the newer release.
- **Single source of truth**: Providers, credentials, and model definitions live in Harness's `web` profile. Pivor generates a temporary patch per run and never modifies Harness's persistent patches or account settings.
- **Dynamic model catalog & overrides**: Models across all providers are discovered via an isolated `DSH_HOME` ACP session and listed as `provider/model` (cached in memory for 5 minutes, not persisted). Reasoning effort levels are fetched on demand when a route is selected. Both new sessions and native resumes support overrides; switching provider or model drops the previous route's Web default effort. Leave blank to follow the Web default.
- **Dual execution channels & approval**:
  - **Approval off (default)**: Runs on the `headless` channel using `read-only` or `workspace-write` with `--approval-policy never`.
  - **Approval on**: Switches to the standard ACP channel with a fixed `read-only + ask` baseline sandbox. Pivor disables the legacy `tool-working-directory` tool only when it appears in the ACP profile and keeps `working-directory` and `working-directory-context` in place. Escalated operations require absolute paths (`file_path` / `workdir`). Read-only tasks deny all escalations. When `write`, `edit`, or `bash` (`pwsh` on Windows, unverified on live Windows hosts) requests `workspace-write` access in an edit-capable task, approve or deny it once in your conversation or the desktop app. The newer `bash` accepts an omitted `description` and requires a nonempty string when one is supplied. `pwsh` still requires it. Full-access and automatic approval are never granted.
  - **Session isolation & protection**: The two channels keep separate native session stores and do not support cross-channel resume (restore the original approval switch to resume, or start a new session / `task_handoff`). If an approved tool cannot be confirmed stopped after an unexpected disconnect or cancel timeout, the task settles as `Interrupted` (`deepseek_stop_unconfirmed`) and retains directory write protection until its record is cleared.
  - **Other limits**: Context summary tasks always run on the read-only `headless` channel; `output_schema` is unsupported on both channels. The upstream sandbox restricts file operations only and does not restrict command network access. Upstream `headless` supports `--add-dir` (additional writable directories), which Pivor does not yet expose. Upstream Auto review is an experimental plugin disabled by default that runs approved actions with full access and no file sandbox; Pivor does not yet integrate it.

#### ZCode (`zcode`)
- **Authentication**: Authenticate the standalone `zcode` CLI in your terminal. When using the CLI bundled with `ZCode.app`, open **Local CLIs → ZCode → ZCode bundled CLI authorization** to reuse saved authorization or sign in via browser with BigModel (China) or Z.AI (Global). Signing out clears local Coding Plan authorization and keys shared by the ZCode desktop app and standalone CLI.
- **Models & reasoning effort**: For new sessions, choose `GLM-5.4`, `GLM-5.3`, or `GLM-5.3-Flash` with `low`, `high`, or `max` under **Model and reasoning effort** (uses your signed-in personal Coding Plan; leave blank to follow CLI defaults). Resumed sessions keep their native model and effort.

#### Claude Code (`claude`) & Hermes (`hermes`)
- **Claude Code**: Both the CLI and desktop Code mode share MCP configuration in `~/.claude.json`.
- **Hermes**: Disabled by default and runs with edits allowed when enabled. Because of its persistent gateway, if cancellation cannot be confirmed, verify in Hermes that the task has stopped before resuming.

</details>

---

## Collaboration & Handoff

### Named Agent Presets
For a named Agent, pick an available `agent_id` from `agent_list`. Omit `model` and `reasoning_effort` unless requesting an override so the preset applies directly. `has_instructions` indicates whether role instructions are configured, and `unavailable_reason` explains when an Agent cannot run. When resuming, pass `task_id` alone; if the original Agent was disabled, deleted, or rebound, Pivor resumes with the original CLI's current settings and reports `agent_fallback_reason`.

### Handoff Context & Context Summary
- `task_handoff` defaults to `history_scope: turn`. When using `session` or `chain`, enable at least one of `include_prompt`, `include_output`, or `include_steps`. Upstream history respects the permissions granted at every prior handoff.
- Combine `include_diff_stats: true` with `include_changes: true` in the source workspace to collect relative paths and line counts at dispatch time.
- **Agents → Built-in Agents → Context summary** is off by default. When enabled, eligible shared history is compressed by your chosen executor before execution; failures or cancellations fall back automatically to the original context, and you can select **Skip summary and proceed** while waiting.

---

## MCP Tools & CLI

### MCP Tools

| Tool | Purpose |
| --- | --- |
| `cli_list` | List CLI configurations, availability, and capabilities |
| `cli_models` | Query available models and reasoning efforts (pass `model` on DeepSeek for on-demand lookup) |
| `agent_list` | Read enabled named Agents, presets, and availability |
| `session_list` | Search sessions by directory, CLI, optional `agent_id`, and keywords (cursor-paginated) |
| `session_get` | Inspect session metadata, latest task ID, turn summaries, and Agent identity |
| `task_start` | Start a task via `agent_id` or `cli_id` (supports permissions, overrides, files, worktree, output schema, and idempotency key) |
| `task_resume` | Resume a native session with the latest finished `task_id`, overriding model, effort, files, or schema where supported |
| `task_handoff` | Hand off the latest finished task to an `agent_id` or `cli_id` in a new session (defaults to read-only) |
| `task_status` | Read task state, queue position, and incremental execution steps |
| `task_wait` | Bounded wait for progress (supports MCP progress notifications, approval forms, and background `wait_command`) |
| `task_result` | Read paginated output, exit info, raw errors, and normalized failure categories |
| `task_cancel` | Cancel a queued or running managed task |

Pivor also exposes three native MCP prompt templates: `code-review`, `second-opinion`, and `bug-triage`.

### Common CLI Commands

```sh
pivor serve                                           # Run the service in this terminal
pivor paths                                           # Show data directory, executable, and API compatibility version
pivor doctor                                          # Check service health and detected CLIs
pivor mcp-check                                       # Check the stdio MCP protocol and CLI list
pivor sessions --cwd /abs/path --cli codex            # Search past sessions
pivor session <session-id> --limit 20                 # Show session turn summaries
pivor update                                          # Check for updates from GitHub Releases
pivor stop                                            # Stop the service when idle (add --cancel-active to cancel active tasks)
```

---

## Build from Source

### Prerequisites

- Rust `1.92+`
- Node.js `24` and pnpm `10`
- Platform-specific [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/)

### Local Development & Testing

```sh
pnpm install --frozen-lockfile
pnpm run dev                  # Start frontend and Tauri desktop app

pnpm run service              # Run Rust service only (pair with pnpm run web for browser preview)
pnpm run web

pnpm build                    # Type-check and build frontend
pnpm test:desktop             # Offline desktop state logic tests
pnpm test:rust                # Full Rust workspace tests
pnpm bindings                 # Regenerate TypeScript contract bindings
```

### Bundle & Install Locally (macOS)

```sh
pnpm bundle:macos             # Build .app and DMG under target/release/bundle/
pnpm install:macos            # Build, install to /Applications/Pivor.app, and symlink ~/.local/bin/pivor
```

<details>
<summary><strong>Contributor Reference: Layout & Local HTTP API</strong></summary>

- **Rust workspace**: `crates/core` (`pivor-core`), `crates/service` (`pivor-service`, adapters under `crates/service/src/adapters/`), `crates/client` (`pivor-client`), and `crates/cli` (`pivor-cli`).
- **Desktop app**: [pages](apps/desktop/src/pages) (dashboard, activity, topology, agents, CLI, settings), [UI controls](apps/desktop/src/ui/components), [style presets](apps/desktop/src/ui/presenters), [shared components](apps/desktop/src/components), and [navigation types](apps/desktop/src/navigation.ts).
- **Local HTTP API**: Named Agents use compatibility version `5` (version `4` covers status queries and confirmed switch/shutdown). `GET /api/v1/clis` lists entry points and capabilities; `POST /api/v1/clis/{login,account,logout}` manages accounts for the `ZCode.app` bundled entry (see [manager/login.rs](crates/service/src/manager/login.rs)) and returns `unsupported_capability` for other CLIs.

</details>

---

## Documentation & License

- [Changelog](CHANGELOG.md)
- [Security Policy](SECURITY.md)
- [Third-Party Notices](THIRD_PARTY_NOTICES.md)

[CatBuli](https://github.com/catbuli) created Pivor. Its original code is licensed under the [Apache License 2.0](LICENSE). See [NOTICE](NOTICE) for attribution. Third-party product names and brand marks belong to their respective owners.
