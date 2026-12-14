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

- **Unified MCP entry point** with stdio and Streamable HTTP transports, 11 tools, and 3 collaboration prompt templates.
- **Cross-agent handoff** lets another CLI review or continue work in the same workspace. The new session starts read-only and records its source. Choose whether to share the previous turn’s prompt, output, or changed paths.
- **Detached Rust Background Service**: Closing the desktop window or disconnecting a client does not interrupt running tasks. Supports 1–8 concurrent tasks (default 4), same-directory write conflict protection, duplicate-dispatch prevention, paginated output reading, and orphaned process cleanup.
- **Native Session Resume & Cross-Chat Search**: Continues conversations using each CLI's native session ID. Even after switching chats, you can search past sessions by directory, agent, or keyword and pick up right where you left off.
- **Git Worktree Isolation**: Create a separate Git worktree and `pivor/*` branch for write tasks, automatically or on demand. Inspect diffs, copy merge commands, and clean up worktrees from the desktop app. For shared directories, Current Workspace Changes shows the entire workspace diff against HEAD.
- **Task Context and Failure Details**: Reference workspace files when starting or resuming a task. Failed tasks retain the original error and show a cause when one can be identified, such as authentication, permissions, rate limits, or timeouts.
- **One-Click Client Setup**: Scans, backs up, and safely writes MCP configs and delegation skills (`SKILL.md`) for supported clients, with built-in protocol self-checks and handshake diagnostics.
- **Lightweight Desktop App**: Built with Tauri 2 + React in a calm, macOS System Settings-inspired layout, featuring English / Simplified Chinese UI, light/dark themes, system tray status, task notifications, and update checks.
- **Local execution and zero telemetry.** Pivor listens only on the loopback interface and uses separate random bearer tokens for management and HTTP MCP. It never uploads your code or configuration and never stores model provider API keys. Each CLI manages its own credentials and may send task content to its model provider.

---

## Supported Agent CLIs

Pivor receives tasks through MCP and starts a local CLI to execute them.

✅ Integrated · 🚧 Upstream capability or entry point available, not integrated in Pivor · ❌ Unsupported by the current invocation · ❔ Support unconfirmed

| Feature | Codex | Antigravity | Claude Code | ZCode | DeepSeek Harness | Hermes |
| --- | :---: | :---: | :---: | :---: | :---: | :---: |
| Executable | `codex` | `agy` | `claude` | `zcode` | `dsh` | `hermes` |
| Adapter CLI version | `0.177.4` | `1.5.30` | `2.1.311` | `0.18.3` | `0.2.2-rc.5` | `v0.23.6` |
| CLI runtime verification | Verified | Verified | Pending | Partial | Verified | Partial |
| Native account authentication | ✅ | ✅ | ❔ | ❌ | ✅ | ❔ |
| Read-only / plan mode | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ |
| Allow edits | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Browse models in Pivor | ✅ | ✅ | ✅ | ❌ | ❌ | ❌ |
| Per-task model override | ✅ | ✅ | ✅ | ❌ | ❌ | ✅ |
| Per-task reasoning effort | ✅ | ✅ | ✅ | ❌ | ❌ | ✅ |
| Native session resume | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Workspace file references | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Git worktree isolation for write tasks | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Output schema constraints | ✅ | ✅ Standard mode only | ✅ | ❔ | ❔ | ❔ |
| Confirm cancellation of a running task | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ |
| Human approval | ✅ | ✅ | 🚧 | 🚧 | 🚧 | 🚧 |
| Automatic review | 🚧 | 🚧 | 🚧 | ❔ | 🚧 | ❔ |
| Command network controls | ✅ | 🚧 | 🚧 | ❔ | ❔ | ❔ |
| Additional writable directories | ✅ | 🚧 | 🚧 | ❔ | ❔ | ❔ |

### Human approval

Under Local CLIs, select the **CLI that will run the task**, enable **Request approval**, and save. This setting defaults to off and applies to new turns, including resumed turns. Only turns with edit access forward approval requests. Read-only turns decline operations that require approval.

- Codex uses App Server and Antigravity uses ACP. Each CLI decides when to request permission. Pivor forwards supported command and file-change requests. Each approval covers one operation and grants no extra directories, network access, or persistent permissions.
- Codex can combine approval with `output_schema`. Antigravity supports `--json-schema` in standard mode. With approval enabled it uses ACP, where native output constraints remain unverified. Pivor rejects requests with a schema before dispatch in that mode. Read-only turns use plan mode.
- Call `task_wait` on the originating MCP connection. Clients with working forms can show `approve_once` and `deny` in the current conversation. Interactive turns omit `wait_command`. Pivor offers each form once per connection. If the form fails, retry the wait once with the same `task_id`. Keep the original task.
- If you see `waiting_input`, review the task on the Pivor dashboard or in task history. Use desktop review if your client lacks forms, the connection has changed, or you use stateless HTTP MCP. The first valid decision from either surface wins.
- Denial affects only the current operation. Check `task_result` for the final outcome. Waiting keeps the concurrency slot and directory protection. Each request expires after 120 seconds. The task inactivity timeout still applies. Either timeout stops the task and preserves changes already made.
- In local tests, Codex CLI returned native form responses. When Antigravity CLI called Pivor over ACP, the first wait could fail while parsing the form. The original task remained available for desktop review. Individual desktop hosts still need separate verification.

### Inactivity warnings and automatic stop

Under **Settings → Tasks & Storage → Task Scheduling**, adjust or turn off either option independently. By default, Pivor shows one in-app warning after 5 minutes without output. Select **View task** to open that turn. Warnings pause while the task awaits approval. After 30 minutes without output, the service stops the task. On Unix, the process group gets up to 3 seconds to save the session before Pivor forcibly stops any remaining processes.

New output resets both timers. Saved settings apply to newly submitted turns. Set `timeout_secs` on a start, resume, or handoff request to override automatic stop for one turn (1–86400 seconds). If this interval is shorter than or equal to the warning interval, Pivor skips the warning for that turn.

### MCP Client Setup

Use Pivor from these clients to dispatch tasks to any available CLI in the table above.

Reload MCP after upgrading. If the new version cannot verify the running service or use its shutdown protocol, let tasks finish and stop the service in its original terminal or use a matching version of `pivor stop`.

Default stdio connections require no manual token setup. For manual HTTP connections to `/mcp`, use `mcp_token` from the local `runtime.json` as the bearer token. Keep the separate `token` for the management API at `/api/v1` private.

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

- **Desktop App (includes bundled CLI)**: Download `Pivor_<version>_aarch64.dmg`, open the disk image, and drag `Pivor.app` into Applications.
- **Standalone CLI**: Download `pivor-aarch64-apple-darwin.tar.gz`, extract it, and place `pivor` on your `PATH`.

> Run `shasum -a 256 <filename>` in your download directory and compare the result with the matching entry in `SHA256SUMS.txt` from the same release. Default builds use ad-hoc signing. If macOS blocks the first launch, go to **System Settings → Privacy & Security** and click **Open Anyway**.

### 2. Connect Your MCP Client

Install the Agent CLI you want to run tasks with. Sign in or configure an API key as required, then check that the CLI works in your terminal.

Open Pivor and select the client you use for chat under **Local CLIs** in the sidebar. Under **MCP Connection**, click **Install MCP**.

The desktop app and CLI share settings, task history and approvals by default. Each data directory has one service. Run `pivor paths` to see the directory. For an isolated environment, set `PIVOR_DATA_DIR` or pass `--data-dir <directory>` to the CLI. Installed MCP configurations keep using their original directory.

- On startup, the app and `pivor serve` report the origin of a running service and reuse it when versions match. A second `serve` returns immediately. When versions differ, both show the versions, origin and affected tasks. Confirming cancels the listed active tasks and starts the requested version. Declining or running without an interactive terminal leaves the existing service in place. You can review the switch again in the desktop service settings.
- The desktop app starts its bundled version if no service is running. Closing the window hides it in the tray. When the last app quits, a desktop-managed service finishes accepted tasks before stopping.
- For CLI-only use, run `pivor serve` in one terminal and leave it open. Run the commands below in another terminal. Use `pivor stop` to stop an idle service, or press `Ctrl+C` in the original terminal to cancel active tasks and stop. Quitting or updating the desktop app leaves CLI services running.

If you installed only the desktop app, replace `pivor` in the commands below with `/Applications/Pivor.app/Contents/MacOS/pivor`.

```sh
pivor connect --scan              # Read-only scan of supported local clients
pivor connect                     # Interactive selection and installation
pivor connect --client codex      # Install for a specific client (codex / antigravity / claude / zcode / deepseek / hermes)
pivor connect --client codex --check
```

Reload MCP or start a new chat in the target client to activate the tools.

The installer and the manual configuration shown in the app use the running service’s absolute `pivor` path and data directory. Switching services leaves existing client files unchanged. As long as the original executable still runs and the protocol is compatible, `pivor mcp` finds the new service through `runtime.json` in that directory. If only the executable path differs, a scan shows both paths. If the original executable is gone or incompatible, confirm replacement in the app or review `pivor connect --scan` and run `pivor connect --client codex --replace`. Then reload MCP.

#### Check the executable and connection files

Only the client that delegates tasks needs MCP. A CLI can run tasks without MCP installed. You can also manage a client from the sidebar when only its configuration is present.

Choose **Change** in **Execution Settings** to see each CLI path once, in search order, with its discovery source and recognized app bundle. Versions appear as each check finishes. You can pin a ready path while other checks are still running. **Default** marks the first match. The checkmark shows your selection.

- By default, Pivor uses the first match in the login shell PATH, service PATH, common directories, then known desktop app locations. Changes to the search order can change the default path. If the first match fails to start, Pivor prompts you to choose another path.
- Select any path, click **Pin this path**, then save your settings. Rescanning refreshes the list and keeps the pinned path. If it stops working, choose another path manually. To follow the search order again, click **Restore default** and save.
- **Custom path** accepts an absolute path or command name. Pivor checks only that path or the first match for the command, then pins the resolved absolute path. Existing custom commands still resolve by name until you make a new selection.

Pivor shows **Checking version…** while `--version` runs. It waits up to 30 seconds per path, then shows the detected version, the error, or **Version check timed out after 30 seconds**. A timeout keeps the current path. You can still select it, save it and try running a task. Switching executables leaves MCP, skills, accounts and session history in place.

Expand **Installation checklist and connection diagnostics** to see the execution directory and connection files. If only the login shell sets `CODEX_HOME` or `DSH_HOME`, tasks use that directory while MCP keeps its default location. When directories differ or a custom client location cannot be verified, review the full paths before installing. Scripts must pass the exact `config_path` returned by the scan.

```sh
pivor connect --scan
pivor connect --client codex --confirm-config "/Users/demo/.codex/config.toml"
```

`--confirm-config` confirms the scanned target. It cannot redirect the installation. Replacing a conflicting entry also requires `--replace`. To change the target, cancel, wait for running tasks to finish, restart the service with the appropriate environment variable and rescan. This may also change where tasks run. Rescanning alone only refreshes the login shell environment. You can also configure `pivor mcp` manually in the client.

### 3. Delegate Tasks from Your Primary Client

Try a read-only review in your chat first. For tasks that modify files, select the CLI that will run the task under **Local CLIs** in Pivor, set **Task permissions** to **Allow edits**, and click **Save settings**.

- `Use Codex in read-only mode to review the current git diff and flag edge cases.`
- `Dispatch a task to Antigravity in an isolated worktree to investigate and fix the error in src/.`
- `Find my previous Codex session for this repo and resume it to add unit tests.`
- `Ask Claude Code to review the changes in the Codex worktree in read-only mode. Leave out the Codex answer.`

---

## MCP Tools & CLI

### MCP Tools

| Tool | Purpose |
| --- | --- |
| `cli_list` | List enabled agents, availability, and capability flags |
| `cli_models` | Query available models and reasoning efforts for an agent |
| `session_list` | Search sessions by working directory, agent, and prompt keywords (cursor-paginated) |
| `session_get` | Inspect session metadata, latest task ID, and paginated turn summaries |
| `task_start` | Start a task with optional read-only downgrade, model or effort overrides, file references, a worktree, an output schema, and an idempotency key |
| `task_resume` | Continue a native session from its latest finished turn, with optional file references and an output schema where supported |
| `task_handoff` | Start a separate session with a selected CLI and link it to the latest finished task |
| `task_status` | Read task state, queue position, and incremental execution steps |
| `task_wait` | Bounded wait for progress (supports MCP progress notifications and background `wait_command`) |
| `task_result` | Read paginated output, exit information, the original error, and the failure category when available |
| `task_cancel` | Cancel a queued or running managed task |

Pivor also exposes three native MCP prompt templates: `code-review`, `second-opinion`, and `bug-triage`.

### Per-turn permissions and compact responses

Task details show the effective `permission` for each turn. Metadata includes its source, the CLI setting at submission, native mode, and execution directory. This records the policy Pivor selected at queue time. Missing historical values appear as “Not recorded”. Ordinary resumes use the current CLI setting when permission is omitted and keep the existing execution directory. For continued read-only reviews, pass `"permission": "read_only"` on every turn.

All `task_*` tools accept `"response_mode": "compact"`. Omit it or use `"full"` for the full task record. Select the mode per call without affecting idempotency.

- Compact receipts include the task ID, permission, and worktree status. A compact `wait_command` prints only `{"ready":true}`. Call `task_result` with the same task ID to check the outcome.
- `task_wait` returns state and the next action. For step summaries, call `task_status` and pass `next_after_sequence` as the next `after_sequence`. Check `has_more` for pending summaries and `events_gap` for evicted events.
- `task_result` defaults to 8 KiB per compact page and 64 KiB in full mode. Follow `output_next_offset` until absent. Compact `output_incomplete` is `true` for known missing content, `false` for no detected loss, and `null` when unknown. Use full mode for raw retained events.

### Output schema validation

Pass `output_schema` per turn when starting, resuming, or handing off a task to a CLI with native output constraints. The schema must be a non-empty JSON object that serializes to at most 64 KiB. Pivor checks it before enqueueing, supports references within the document, and disables external resource loading.

After execution, Pivor checks the complete captured final answer as JSON against the schema. Task details and both `task_result` response modes report `validation.status` independently of task state and preserve the original output. The status is `valid`, `invalid` (invalid JSON or a failed constraint), `missing` (no final answer), or `truncated` (incomplete capture). An invalid result includes a short JSON Pointer `path` and a `reason`. An empty path denotes the root.

### Hand off an implementation for independent review

The lead agent uses `session_get` to verify that the latest turn has finished, then passes its `latest_task_id` as `source_task_id`. Call `task_handoff` directly or save these arguments in `handoff.json` and run `pivor handoff handoff.json`.

```json
{
  "source_task_id": "<latest task ID>",
  "cli_id": "claude",
  "prompt": "Review the current changes independently. Identify potential regressions and missing tests.",
  "include_changes": true
}
```

- By default, the target runs in the source task’s working directory, including its managed worktree. A handoff never creates a worktree, even when automatic creation is enabled for write tasks. Only the owning session can clean up that worktree, once all tasks using it have finished. To use the original directory explicitly, set `"workspace": "original"` and omit `include_changes`.
- The target CLI can read workspace files and may send content to its model provider. Share only what the user authorizes. All three switches default to off and apply only to the first turn. Use `include_prompt` for up to 4 KiB of the source turn’s prompt and `include_output` for up to 8 KiB of output. Either also includes the source turn’s final state. Pivor does not automatically transfer the full conversation or native session ID.
- `include_changes` requires at least one Git commit. It provides the baseline and up to 32 changed paths (8 KiB total) under the task directory at execution time. The list may include other people’s changes and omits file contents. The baseline is HEAD in a regular directory or the common ancestor with the main checkout in a managed worktree.
- Every turn in the new session defaults to read-only. When the user authorizes edits and the target configuration allows them, set `"permission": "allow_edits"` on each write turn. Hermes cannot run read-only tasks.
- Wait for the new task `id` and retrieve its result. No native source session ID is required. To send verified findings back to the original agent, call `task_resume` with that session’s latest task ID and include the findings in the prompt. Pivor never transfers failed tasks automatically.
- In the desktop app’s task history, select **Handoff from …** to open the exact source turn. Use **Back to handoff** to retrace each step.

### Common CLI Commands

```sh
pivor serve                                           # Run the service in this terminal
pivor paths                                           # Show data directory, executable and API compatibility version
pivor doctor                                          # Check service health and detected CLIs
pivor mcp-check                                       # Check the stdio MCP protocol and CLI list
pivor mcp-check --cwd /abs/path                       # Also run a read-only Codex test task
pivor sessions --cwd /abs/path --agent codex          # Search past sessions
pivor session <session-id> --limit 20                 # Show session turn summaries
pivor update                                          # Check for updates from GitHub Releases
pivor stop                                            # Stop the service when idle
pivor stop --cancel-active                            # Cancel active tasks and stop the current service
```

`mcp-check` checks the protocol and `cli_list` without dispatching a model task by default, with a 25-second limit. With `--cwd`, the total limit is 120 seconds. The task runs read-only in the supplied directory. The check passes only when the task succeeds and its complete answer is exactly `PIVOR_READY` after trimming surrounding whitespace. A timeout ends the check, and the background service continues to manage any dispatched task. Self-check results are for local diagnostics. Actual connection records come from the MCP clients themselves.

For manual stdio MCP configuration, set `command` to the absolute path of `pivor` and `args` to `["mcp"]`. `pivor mcp`, `connect`, `doctor` and `mcp-check` only connect to a running service. If it is offline, open the app or run `pivor serve`, then reconnect.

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

`pnpm run dev` starts Vite while building the CLI, then launches Tauri when the CLI is ready. Development and installed apps manage the service the same way. Frontend hot reload stays enabled. For browser preview alone, run `pnpm run service` and `pnpm run web` in separate terminals.

A running service keeps its original build. After backend changes, run `cargo build --locked -p pivor-cli`, then restart a desktop-managed service from the service settings. For a CLI service, stop it in its terminal and run `pnpm run service` again.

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
