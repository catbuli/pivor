---
name: pivor
description: Delegate coding, review, debugging, and analysis to local Agent CLIs (Codex, Antigravity, ZCode, DeepSeek Harness, Hermes, Claude Code) through Pivor MCP. Wait in the background without polling, request stricter permissions for a task, and resume the same session. Use when the user requests a named Agent preset, a specific CLI or subagent, long-running background work, or a separate context.
user-invocable: true
---

# Pivor

Delegate execution to a local Agent CLI without repeating the assignment or answering on the Agent's behalf.

## Tools

All tools use the `mcp__pivor__` prefix:

- Read-only queries: `cli_list`, `cli_models`, `agent_list`, `session_list`, `session_get`
- Dispatch, resume and hand off with `task_start`, `task_resume` and `task_handoff`
- Fallback wait: `task_wait`
- Retrieve results: `task_result`
- Cancel: `task_cancel`

## Before dispatching

1. When the user names an Agent (for example, “Ask the Design Agent to review this”) or wants a preset for a role, call `agent_list` first. Match the name or role and use the returned `agent_id` for an enabled Agent with `available: true`. If the requested Agent is unavailable, report its `unavailable_reason`. If there is no enabled match, report that too. Leave any replacement to the user.
2. When the user explicitly names a CLI, such as Codex or Claude Code, check `available` and capabilities with `cli_list` and use that `cli_id`. If the requested CLI is unavailable, report why. Pass exactly one of `agent_id` and `cli_id` to `task_start` or `task_handoff`. If the user leaves the choice open, prefer `codex` when available.
3. For `task_start`, set `cwd` to an absolute path to an existing directory. Registration is optional by default.
4. Request stricter permissions only. For example, set `permission: read_only` when the target supports it and the CLI allows edits. Requests above the CLI's permission limit are rejected.
5. Use a unique `idempotency_key` per operation and reuse it on retries.
6. With `agent_id`, omit `model` and `reasoning_effort` and skip `cli_models` so the preset takes effect. Send an override only when the user explicitly requests it, checking CLI support with `cli_models` as needed. For direct CLI requests, pass overrides only when the user requests them and check valid values with `cli_models`.

## Task responses

When `interactive_approval` is true, use `task_wait` on the same MCP connection with the original `task_id`. Let the user respond to native approval forms. If a form fails, retry `task_wait` once with the same `task_id`. If the retry fails or the task returns `waiting_input`, tell the user to open the task in Pivor desktop and pause until they have decided. Then continue waiting on the same task. Never submit an approval yourself, retry the operation as a new task, or assume denial cancelled the turn.

For each `task_*` tool that advertises `response_mode`, prefer `"compact"`. Omit it on older tools. Check the returned `permission`, `uses_worktree`, and actual `agent_id` and `agent_name`. For continued read-only reviews, explicitly send `permission: read_only` on every turn. Never dispatch again just to change response mode.

Compact `wait_command` prints only `{"ready":true}`. Call `task_result` with the original task ID after wake-up. For full text or JSON, use `limit: 65536` on `task_result` and pass each `output_next_offset` as `offset` until absent. Report known missing content when `output_incomplete` is true. A null value means unknown. For raw retained events use `task_status` in full mode. If `hermes_stop_unconfirmed` appears, check Hermes before continuing.

## Hand off a finished task

For an authorized independent review or transfer, the lead agent calls `task_handoff` with the latest finished `source_task_id`, either `agent_id` or `cli_id`, a new `prompt` and a fresh `idempotency_key`. It starts a separate session in the same live workspace, including any worktree. Use `workspace: original` only when the user wants the original directory instead. The new session and its resumes default to read-only even if the target Agent preset allows edits. For each write turn, get the user's authorization and explicitly pass `permission: allow_edits` when the target CLI allows edits.

The selected CLI can read files and send data to its provider. Share only user-authorized context. Keep `include_prompt`, `include_output`, `include_steps`, and `include_changes` off unless needed. They share the prompt, output, key execution steps, and live Git baseline and changed paths respectively. Use `history_scope: turn` (default) for the source turn, `session` for bounded source-session history, or `chain` for bounded upstream history allowed by every prior handoff. Choose at least one of the prompt, output, or steps switches for `session` or `chain`. Use `include_diff_stats: true` only with `include_changes: true` in the Git-backed source workspace. Git context contains paths and optional line counts, with binary and untracked files marked separately.

If Context Summary is enabled in desktop settings, authorized history may also be sent to the configured summary executor. The target task proceeds with the original context when summarization is unavailable, fails, or is skipped. Wait for the new target task ID and verify its result. Never transfer work automatically on failure.

## Wait

`timeout_secs` on `task_start`, `task_resume` and `task_handoff` overrides the saved inactivity timeout for that turn (1..=86400 seconds). Omit it to use the saved setting (default 1800 seconds, can be disabled). Each stdout or stderr output event resets it. There is no hard limit on total task duration, so usually omit this parameter instead of estimating runtime. The same field on `task_wait` only limits that individual wait and does not change the task timeout. A returned `wait_command` waits for completion without a total runtime limit.

`task_start`, `task_resume` and `task_handoff` return an `id` and may include a `wait_command`.

- If there is a `wait_command`, run it with the `bash` tool and set `run_in_background: true`. End the turn immediately and wait for the completion notification without polling or repeatedly checking status. When notified, call `task_result`.
- If there is no `wait_command`, call `task_wait` with `timeout_secs: 50` until the task reaches a terminal state.

Terminal states are `succeeded`, `failed`, `cancelled`, and `interrupted`. An inactivity timeout is reported as `failed` with `error: "Task timed out"`.

## Summarize results

Only `succeeded` indicates success. Otherwise, report the state, exit code, and original error. Preserve the original code blocks, file paths, and conclusions. Include `cli_id`, `state`, `exit_code`, `task_id`, and `session_id`.

## Resume and cancel

- To continue the same session, call `task_resume` with the latest finished turn's `id` as `task_id`. Use `task_id` as the sole target identifier. Send `model` or `reasoning_effort` to explicitly override this turn when supported. Keep follow-ups in that session.
- If `agent_fallback_reason` is returned, tell the user why the original Agent is no longer valid and that Pivor continued the native session using the original CLI's current settings. On fallback, a previous read-only turn stays read-only if the request omits `permission`.
- If the user asks to stop, call `task_cancel` and report the returned state.

Template version: {{SKILL_VERSION}}. The Pivor installer maintains this file and overwrites manual edits when you update the connection.
