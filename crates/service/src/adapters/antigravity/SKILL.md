---
name: pivor
description: >-
  Delegate independent tasks to local Agent CLIs (Codex, Antigravity, ZCode,
  DeepSeek Harness, Hermes, Claude Code) through Pivor MCP (pivor_mcp). Wait in the
  background without polling, retrieve results, resume native sessions, request
  stricter task permissions, and select models and reasoning effort. Use when the
  user names an Agent preset or another CLI, asks for Agent collaboration or
  background execution, or wants to recover a previous session. Routine local
  tasks can stay with the lead agent.
---

# Pivor

The lead agent dispatches tasks directly through the `pivor_mcp` MCP server. External CLIs use a separate context. Let a background command wait for completion without polling. Call MCP directly without starting an extra subagent. Pivor subtasks cannot dispatch further Pivor tasks.

## Tools and Agents

Use `call_mcp_tool` with `ServerName: "pivor_mcp"` and one of these `ToolName` values:

- Read-only queries: `cli_list`, `cli_models`, `agent_list`, `session_list`, `session_get`
- Dispatch, resume and hand off with `task_start`, `task_resume` and `task_handoff`
- Wait and retrieve results: `task_wait`, `task_result`. Use `task_status` for progress
- Cancel: `task_cancel`

When the user names an Agent (for example, “Ask the Design Agent to review this”) or wants a preset for a role, call `agent_list` first. Match the name or role and use the returned `agent_id` for an enabled Agent with `available: true`. If the requested Agent is unavailable, report its `unavailable_reason`. If there is no enabled match, report that too. Leave any replacement to the user.

When the user explicitly names a CLI, such as Codex or Claude Code, check `available` and capabilities with `cli_list` and use that `cli_id`. If the requested CLI is unavailable, report why. Pass exactly one of `agent_id` and `cli_id` to `task_start` or `task_handoff`. If the user leaves the choice open, choose based on the task and availability.

With `agent_id`, omit `model` and `reasoning_effort` and skip `cli_models` so the preset takes effect. Send an override only when the user explicitly requests it, checking CLI support with `cli_models` as needed. For direct CLI requests, check support with `cli_models` when the task requires an override. Use `refresh: true` if needed when checking the CLI's model directory.

For `task_start`, set `cwd` to an absolute path to an existing directory. Prefer `permission: read_only` for analysis and review when supported. Requests must stay within the CLI's permission limit.

## Prepare and dispatch

Provide the goal, relevant context and files, allowed changes, and acceptance criteria in `prompt`. The external CLI starts with a separate context. Include the information it needs and leave out unrelated chat history.

Dispatch with `task_start`. Use a unique `idempotency_key` for each operation and reuse it on retries. Record the returned task `id` and stable `session_id`. Use the task ID for follow-up queries. Dispatch independent tasks in parallel. Give concurrent write tasks separate directories or worktrees.

## Task responses

When `interactive_approval` is true, use `task_wait` on the same MCP connection with the original `task_id`. Let the user respond to native approval forms. If a form fails, retry `task_wait` once with the same `task_id`. If the retry fails or the task returns `waiting_input`, tell the user to open the task in Pivor desktop and pause until they have decided. Then continue waiting on the same task. Never submit an approval yourself, retry the operation as a new task, or assume denial cancelled the turn.

For each `task_*` tool that advertises `response_mode`, prefer `"compact"`. Omit it on older tools. Check the returned `permission`, `uses_worktree`, and actual `agent_id` and `agent_name`. For continued read-only reviews, explicitly send `permission: read_only` on every turn. Never dispatch again just to change response mode.

Compact `wait_command` prints only `{"ready":true}`. Call `task_result` with the original task ID after wake-up. For full text or JSON, use `limit: 65536` on `task_result` and pass each `output_next_offset` as `offset` until absent. Report known missing content when `output_incomplete` is true. A null value means unknown. For raw retained events use `task_status` in full mode. If `hermes_stop_unconfirmed` appears, check Hermes before continuing.

## Hand off a finished task

For an authorized independent review or transfer, the lead agent calls `task_handoff` with the latest finished `source_task_id`, either `agent_id` or `cli_id`, a new `prompt` and a fresh `idempotency_key`. It starts a separate session in the same live workspace, including any worktree. Use `workspace: original` only when the user wants the original directory instead. The new session and its resumes default to read-only even if the target Agent preset allows edits. For each write turn, get the user's authorization and explicitly pass `permission: allow_edits` when the target CLI allows edits.

The selected CLI can read files and send data to its provider. Share only user-authorized context. Keep `include_prompt`, `include_output`, `include_steps`, and `include_changes` off unless needed. They share the prompt, output, key execution steps, and live Git baseline and changed paths respectively. Use `history_scope: turn` (default) for the source turn, `session` for bounded source-session history, or `chain` for bounded upstream history allowed by every prior handoff. Choose at least one of the prompt, output, or steps switches for `session` or `chain`. Use `include_diff_stats: true` only with `include_changes: true` in the Git-backed source workspace. Git context contains paths and optional line counts, with binary and untracked files marked separately.

If Context Summary is enabled in desktop settings, authorized history may also be sent to the configured summary executor. The target task proceeds with the original context when summarization is unavailable, fails, or is skipped. Wait for the new target task ID and verify its result. Never transfer work automatically on failure.

## Wait and retrieve results

`timeout_secs` on `task_start`, `task_resume` and `task_handoff` overrides the saved inactivity timeout for that turn (1..=86400 seconds). Omit it to use the saved setting (default 1800 seconds, can be disabled). Each stdout or stderr output event resets it. There is no hard limit on total task duration, so usually omit this parameter instead of estimating runtime. The same field on `task_wait` only limits that individual wait and does not change the task timeout. A returned `wait_command` waits for completion without a total runtime limit.

`task_start`, `task_resume` and `task_handoff` return immediately and may include a `wait_command`. A queued or started task still needs to finish.

- If a nonempty `wait_command` is returned, pass it unchanged to `run_command` with `BypassSandbox: false` and `WaitMsBeforeAsync: 10000`. If it goes into the background after 10 seconds, stop calling tools and end the turn. Wait for the system notification without polling `task_wait` or `manage_task`.
- Do not derive `NotificationTimeoutSeconds` from `timeout_secs` or an estimated runtime. Use an unbounded notification wait if the tool supports it; otherwise use its longest supported notification wait. A notification timeout only ends the wait: check the original task with `task_status` once and continue with `task_wait` if it is still active.
- When notified, call `task_result` for the compact ready marker. In full mode the `wait_command` JSON includes `id`, `session_id`, `cli_id`, `state`, `exit_code`, `provider_session_id`, `output`, `output_truncated`, and `error`. Call `task_result` if you did not use `wait_command`, stdout is missing or truncated, or you need event details to diagnose a failure.
- If no `wait_command` is returned, call `task_wait` with `timeout_secs: 50` until the task reaches a terminal state, then call `task_result`.
- An interrupted wait, a timeout, or empty output can leave the task running. Check `task_status` with the original task ID and resume waiting with the original `wait_command` if available or use `task_wait` if it is still running. If `wait_command` reports an inaccessible IPC directory, check `task_status` and use `task_wait` instead. Do not dispatch a duplicate task.

Terminal states are `succeeded`, `failed`, `cancelled`, and `interrupted`. Only `succeeded` indicates success. For failures, timeouts, or cancellations, report `state`, `exit_code`, `error`, and relevant details. Treat incomplete output as provisional.

## Resume, cancel, and verify

Use `task_resume` for follow-ups or corrections with the latest finished turn's `id` as `task_id`. Use `task_id` as the sole target identifier. Each turn gets a new task ID and keeps the stable `session_id`. Send `model` or `reasoning_effort` to explicitly override this turn when supported.

If `agent_fallback_reason` is returned, tell the user why the original Agent is no longer valid and that Pivor continued the native session using the original CLI's current settings. On fallback, a previous read-only turn stays read-only if the request omits `permission`.

In a new chat, find the session with `session_list` using the working directory, optional `agent_id`, and keywords. Use `session_get` to check `latest_task_id`, state, and whether a native session exists. If resuming fails, report why and do not silently start a new session.

When the user asks to stop, call `task_cancel` and report the returned state. Stopping the background wait only ends the wait. A Hermes gateway task may still run when its state is `interrupted`.

Keep the external CLI's code blocks, file paths, and conclusions in the summary. Include `cli_id`, `state`, `exit_code`, `task_id`, `session_id`, and `provider_session_id` if available. Verify code changes against the actual diff and relevant test results even when the CLI reports success.

Template version: {{SKILL_VERSION}}. The Pivor plugin installer maintains this file and overwrites manual edits when you update the connection.
