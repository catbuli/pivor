# Pivor

[简体中文](README.md) | English

[![Release](https://img.shields.io/github/v/release/catbuli/pivor?display_name=tag)](https://github.com/catbuli/pivor/releases)
[![CI](https://github.com/catbuli/pivor/actions/workflows/check.yml/badge.svg)](https://github.com/catbuli/pivor/actions/workflows/check.yml)
[![License: Apache 2.0](https://img.shields.io/badge/License-Apache%202.0-blue.svg)](LICENSE)
[![Platform](https://img.shields.io/badge/macOS-13%2B%20Apple%20Silicon-black)](https://github.com/catbuli/pivor/releases)

**Dispatch tasks across local coding Agent CLIs through a single local MCP server — without leaving your primary client.**

Pivor is not another AI chat window. It is a local-first dispatcher for coding Agent CLIs. Keep chatting in the MCP client you already prefer, and delegate code reviews, isolated implementation work, debugging, or long-running tasks to your locally installed **Codex CLI**, **Antigravity CLI**, **Claude Code**, **ZCode CLI**, **DeepSeek Harness**, and **Hermes Agent**, complete with native multi-turn session resume and Git worktree isolation.

---

## Features

- **Unified MCP Entry Point** supports stdio and Streamable HTTP, compact responses, and structured `output_schema` validation. It provides 12 tools and 3 collaboration prompt templates.
- **Named Agent Presets** save model, reasoning effort, permission, worktree preferences, and role instructions for an installed CLI. Delegate by name or role from your primary client to apply the preset.
- **Cross-Agent Handoff** sends a completed turn to a named Agent or CLI for independent review or further work in the same workspace or worktree. It starts read-only and can share the source turn, source session, or authorized upstream history, with optional execution steps and Git change statistics.
- **Detached Rust Background Service**: Closing the desktop window or disconnecting a client does not interrupt running tasks. Includes concurrent scheduling, same-directory write protection, inactivity warnings and automatic stops, paginated output reading, and orphaned process cleanup.
- **Native Session Resume & Cross-Chat Search** continues conversations using each CLI's native session ID. Search past sessions by directory, CLI, named Agent, or keyword even after switching chats.
- **Git Worktree Isolation & Human Approval**: Automatically or manually isolate write tasks in a dedicated Git worktree and `pivor/*` branch with desktop diff inspection and cleanup. Optional per-CLI approval lets you review edit operations in your conversation or the desktop app.
- **One-Click Client Setup**: Scans, backs up, and writes MCP configs and delegation skills (`SKILL.md`) for supported clients, with built-in protocol self-checks and connection diagnostics.
- **Lightweight Desktop App**: Built with Tauri 2 + React in a macOS System Settings-inspired layout, with English / Simplified Chinese UI, light/dark themes, system tray status, notifications, and update checks.
- **Local-First & Zero Telemetry**: Listens only on loopback with separate random bearer tokens. Never uploads your code or configuration and never stores model provider API keys; each CLI manages its own credentials.

---

## Supported Agent CLIs

Pivor receives tasks through MCP and starts a local CLI to execute them.

✅ Integrated · 🚧 Upstream capability or entry point available, not integrated in Pivor · ❌ Unsupported by the current invocation · ❔ Support unconfirmed

| Feature | Codex | Antigravity | Claude Code | ZCode | DeepSeek Harness | Hermes |
| --- | :---: | :---: | :---: | :---: | :---: | :---: |
| Executable | `codex` | `agy` | `claude` | `zcode` | `dsh` | `hermes` |
| Adapter CLI version | `0.177.4` | `1.5.30` | `2.1.311` | `0.18.3` | `0.2.2-rc.5` | `v0.23.6` |
| CLI runtime verification | Verified | Verified | Pending | Partial | Verified | Partial |
| Native account authentication | ✅ | ✅ | ❔ | ✅ | ✅ | ❔ |
| Read-only / plan mode | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ |
| Allow edits | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Browse models in Pivor | ✅ | ✅ | ✅ | ✅ Fixed plan catalog | ✅ | ❌ |
| Per-task model override | ✅ | ✅ | ✅ | ✅ New sessions | ✅ | ✅ |
| Per-task reasoning effort | ✅ | ✅ | ✅ | ✅ New sessions | ✅ | ✅ |
| Native session resume | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Workspace file references | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Git worktree isolation for write tasks | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Output schema constraints | ✅ | ✅ Standard mode only | ✅ | ❔ | ❔ | ❔ |
| Confirm cancellation of a running task | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ |
| Human approval | ✅ | ✅ | 🚧 | 🚧 | ✅ | 🚧 |
| Automatic review | 🚧 | 🚧 | 🚧 | ❔ | 🚧 | ❔ |
| Command network controls | ✅ | 🚧 | 🚧 | ❔ | ❔ | ❔ |
| Additional writable directories | ✅ | 🚧 | 🚧 | ❔ | ❔ | ❔ |

DeepSeek Harness keeps providers, credentials, and model definitions in its Web profile as the single source of truth. Pivor only generates a temporary patch for each run and never rewrites Harness's persistent patches or account settings. Under **Model and reasoning effort**, models from all providers are listed as `provider/model`; leave them blank to follow the Web default. Both new sessions and native resumes accept model and reasoning effort overrides. Switching provider or model does not carry over the Web default effort of the previous route, and the reasoning efforts of a route are fetched on demand when it is selected.

DeepSeek Harness picks its execution channel from the human approval switch. When approval is off (the default), it runs unattended on the `headless` channel, using read-only or `workspace-write` with `--approval-policy never` according to the task permission. When approval is on, it switches to the standard ACP channel with a fixed `read-only + ask` baseline sandbox: read-only tasks reject every escalation request, and edit-capable tasks ask you to approve or reject each `write`, `edit`, or `bash` escalation in your conversation or the desktop app. Each grant applies once, with no full-access or automatic approval. The two channels keep separate native session stores, and cross-channel resume is not supported yet: after toggling approval, restore the original switch to resume an existing session, or start a new session or use `task_handoff`. Context summary tasks always use the read-only `headless` channel, and `output_schema` is unsupported on both channels.

### MCP Client Setup

Connect Pivor from any of these clients to dispatch tasks to any available CLI above.

| Feature | Codex | Antigravity | Claude Code | ZCode | DeepSeek Harness | Hermes |
| --- | :---: | :---: | :---: | :---: | :---: | :---: |
| One-click MCP setup | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Delegation skill setup | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| macOS desktop version | ChatGPT `26.1204.51411` | Antigravity `2.39.0` | — | ZCode `4.1.2` | — | — |

---

## Architecture

```text
Your Primary MCP Client (Antigravity / Codex / etc.)
    │
    ├─ stdio ──▶ pivor mcp ──┐
    │                        ▼
    └─ HTTP /mcp ──────▶ pivor serve (Detached Rust Service + SQLite)
                             ├─ Task Queue / Directory Write Lock / Git Worktree
                             └─ CLI Adapters ──▶ Codex / Antigravity / Claude Code / ZCode / DeepSeek / Hermes
                             ▲
                             │ Local Management API + SSE
                       Tauri 2 Desktop App (Settings, Monitoring & Approvals)
```

---

## Quick Start

### 1. Install Pivor

Download a release from [GitHub Releases](https://github.com/catbuli/pivor/releases) (prebuilt binaries currently target **macOS 13.0+ Apple Silicon**):

- **Desktop App (includes bundled CLI)**: Download `Pivor_<version>_aarch64.dmg` and drag `Pivor.app` into Applications.
- **Standalone CLI**: Download `pivor-aarch64-apple-darwin.tar.gz`, extract it, and place `pivor` on your `PATH`.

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

Authenticate the standalone `zcode` CLI in your terminal. When using the CLI bundled with `ZCode.app`, open **Local CLIs → ZCode → ZCode bundled CLI authorization**. Pivor checks for and reuses saved authorization first. When authorization is needed, choose BigModel (China) or Z.AI (Global) and continue in your browser. The sign-out confirmation explains that signing out clears local Coding Plan authorization and keys shared by the ZCode desktop app and standalone CLI. If the bundled entry reports an authentication failure, you can open account settings from the task details.

### 3. Delegate Tasks from Your Primary Client

CLIs with a read-only mode use it by default. To allow file edits, select the target CLI under **Local CLIs** in Pivor and enable **Allow edits**. Handoffs and every resumed turn in a handoff session still default to read-only. Get user authorization and explicitly pass `permission: allow_edits` for each write turn.

- `Use Codex in read-only mode to review the current git diff and flag edge cases.`
- `Ask the Design Agent to review this settings page and prioritize usability issues.`
- `Dispatch a task to Antigravity in an isolated worktree to investigate and fix the error in src/.`
- `Find my previous Codex session for this repo and resume it to add unit tests.`
- `Ask Claude Code to review the changes in the Codex worktree in read-only mode. Leave out the Codex answer.`

---

## Handoff context

`task_handoff` defaults to `history_scope: turn`. Use `session` or `chain` with at least one of `include_prompt`, `include_output`, and `include_steps`. Upstream history is limited by the permissions of every prior handoff. Use `include_diff_stats: true` with `include_changes: true` in the source workspace to collect relative paths and line counts when execution starts.

**Agents → Built-in Agents → Context summary** is off by default. When enabled, eligible history selected for sharing is sent to your chosen executor for compression. A failed or cancelled summary automatically falls back to the original handoff context. Task History shows the summary status and the linked system task. While the target is waiting, select **Skip summary and proceed** to use the original context.

## MCP Tools & CLI

### MCP Tools

| Tool | Purpose |
| --- | --- |
| `cli_list` | List CLI configurations, availability, and capabilities |
| `cli_models` | Query available models and reasoning efforts for a CLI |
| `agent_list` | Read enabled named Agents, their presets, and availability. Returns `[]` when no Agents are configured |
| `session_list` | Search sessions by working directory, CLI, optional `agent_id`, and prompt keywords (cursor-paginated) |
| `session_get` | Inspect session metadata, latest task ID, turn summaries, and Agent identity |
| `task_start` | Start a task with either `agent_id` or `cli_id`, with optional permissions, model overrides, file references, a worktree, an output schema, and an idempotency key |
| `task_resume` | Resume a native session using the latest finished `task_id`. Supports explicit model and reasoning effort overrides, file references, and output schemas where the CLI allows |
| `task_handoff` | Use either `agent_id` or `cli_id` to start a separate session linked to the latest finished task. Defaults to read-only |
| `task_status` | Read task state, queue position, and incremental execution steps |
| `task_wait` | Bounded wait for progress (supports MCP progress notifications, approval prompts, and background `wait_command`) |
| `task_result` | Read paginated output, exit information, the original error, and the failure category when available |
| `task_cancel` | Cancel a queued or running managed task |

For a named Agent, use an available `agent_id` from `agent_list`. Omit `model` and `reasoning_effort` unless the user requests an override. The list indicates whether role instructions exist through `has_instructions`. If the requested Agent is unavailable, report its `unavailable_reason`. When the user names a CLI, select its `cli_id` with `cli_list`.

Use `task_id` as the sole target identifier when resuming. If the original Agent was disabled, deleted, or rebound to another CLI, Pivor continues the native session with the original CLI's current settings. If the previous turn was read-only and the request omits permissions, the fallback keeps it read-only. `session_get` and all `task_*` responses, including compact responses, carry the actual `agent_id`, `agent_name`, and any applicable `agent_fallback_reason`.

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

### Local Development

```sh
pnpm install --frozen-lockfile
pnpm run dev
```

For browser-only UI preview, run `pnpm run service` and `pnpm run web` in separate terminals.

`pnpm test:desktop` checks desktop state logic with simulated timers and events. `pnpm build` type-checks and builds the frontend. Both commands can run offline.

The desktop app keeps reusable controls in [ui/components](apps/desktop/src/ui/components), their slot styles and appearance presets in [ui/presenters](apps/desktop/src/ui/presenters), and shared app components in [components](apps/desktop/src/components).

The local HTTP API for named Agents uses compatibility version `5`. Compatibility with version `4` is limited to reading service status and confirmed switching or shutdown. `GET /api/v1/clis` reports entry points and capabilities. POST requests to `/api/v1/clis/login`, `/api/v1/clis/account`, and `/api/v1/clis/logout` manage accounts for the `ZCode.app` bundled entry. Requests for a CLI without this capability return `unsupported_capability`. Task preflight reports `cli_unavailable` for an unavailable entry point and `cli_startup_failed` for a startup failure.

### Bundle & Install Locally (macOS)

```sh
pnpm bundle:macos        # Build .app and DMG under target/release/bundle/
pnpm install:macos       # Build, install to /Applications/Pivor.app, and symlink ~/.local/bin/pivor
```

---

## Documentation & License

- [Changelog](CHANGELOG.md)
- [Security Policy](SECURITY.md)
- [Third-Party Notices](THIRD_PARTY_NOTICES.md)

[CatBuli](https://github.com/catbuli) created Pivor. Its original code is licensed under the [Apache License 2.0](LICENSE). See [NOTICE](NOTICE) for attribution.

Third-party product names and brand marks belong to their respective owners.
