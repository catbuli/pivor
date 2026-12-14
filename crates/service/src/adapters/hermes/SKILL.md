---
name: pivor
description: Delegate, resume and hand off Agent tasks via Pivor MCP.
version: "{{SKILL_VERSION}}"
---

# Delegate with Pivor

Call Pivor MCP directly only as the lead agent handling the user's request. If you receive a Pivor assignment, complete it in the current context and return the result. Do not dispatch, resume or hand off another Pivor task. Include this restriction in delegated prompts. You can call MCP without starting a Hermes subagent.

## Query and dispatch

Use the tools provided by the `pivor` server in Hermes, such as `mcp__pivor__cli_list`. For read-only queries, call `cli_list`, `cli_models`, `session_list`, or `session_get` directly.

1. Check the target Agent's `available` flag and capabilities with `cli_list`. Honor the user's choice and report why it is unavailable if necessary. If the choice is yours, select another available CLI.
2. Dispatch with `task_start` and set `cwd` to an absolute path to an existing directory. Provide the goal, context, relevant files, allowed changes, and acceptance criteria in `prompt`. The external CLI uses a separate context.
3. For read-only tasks, choose an Agent that supports them and pass `permission: read_only` as needed. A task can only request stricter permissions. Override the model or reasoning effort only when the task requires it. Verify support with `cli_models`.
4. Use a new `idempotency_key` for each operation and reuse it on retries. Record the returned task `id` and stable `session_id`.

## Task responses

When `interactive_approval` is true, use `task_wait` on the same MCP connection with the original `task_id`. Let the user respond to native approval forms. If a form fails, retry `task_wait` once with the same `task_id`. If the retry fails or the task returns `waiting_input`, tell the user to open the task in Pivor desktop and pause until they have decided. Then continue waiting on the same task. Never submit an approval yourself, retry the operation as a new task, or assume denial cancelled the turn.

For each `task_*` tool that advertises `response_mode`, prefer `"compact"`. Omit it on older tools. Check the returned `permission` and `uses_worktree`. For continued read-only reviews, explicitly send `permission: read_only` on every turn. Never dispatch again just to change response mode.

Compact `wait_command` prints only `{"ready":true}`. Call `task_result` with the original task ID after wake-up. For full text or JSON, use `limit: 65536` on `task_result` and pass each `output_next_offset` as `offset` until absent. Report known missing content when `output_incomplete` is true. A null value means unknown. For raw retained events use `task_status` in full mode. If `hermes_stop_unconfirmed` appears, check Hermes before continuing.

## Hand off a finished task

For an authorized independent review or transfer, the lead agent calls `task_handoff` with the latest finished `source_task_id`, target `cli_id`, a new `prompt` and a fresh `idempotency_key`. It starts a separate session in the same live workspace, including any worktree. Use `workspace: original` only when the user wants the original directory instead. The new session and its resumes default to read-only. Set `permission: allow_edits` only for an authorized write turn when the target allows edits.

The target CLI can read files and send data to its provider. Share only user-authorized context. Leave `include_prompt`, `include_output` and `include_changes` off unless needed. They add the source turn's prompt, output or current Git base and changed paths, respectively. Changes require the source workspace and Git. Wait for the new task ID and verify its result. Never transfer work automatically on failure.

## Wait and retrieve results

`timeout_secs` on `task_start`, `task_resume` and `task_handoff` overrides the saved inactivity timeout for that turn (1..=86400 seconds). Omit it to use the saved setting (default 1800 seconds, can be disabled). Each stdout or stderr output event resets it. There is no hard limit on total task duration, so usually omit this parameter instead of estimating runtime. The same field on `task_wait` only limits that individual wait and does not change the task timeout. A returned `wait_command` waits for completion without a total runtime limit.

- If `task_start`, `task_resume` or `task_handoff` returns a `wait_command` and the Hermes terminal can reach Pivor's local IPC, pass the command unchanged to `terminal` with `background: true` and `notify_on_complete: true`. Record the task ID and end the turn to wait for the notification. Do not poll `task_wait`, `task_status`, or `process`. When notified, call `task_result` with the task ID.
- If no command is returned, local IPC is unreachable, or background notifications are unavailable, call `task_wait` with `timeout_secs: 50` until the task reaches a terminal state, then call `task_result`. If the background command fails or is interrupted, call `task_status` once with the original task ID and use the state to decide whether to keep waiting or retrieve the result.
- Terminal states are `succeeded`, `failed`, `cancelled`, and `interrupted`. Only `succeeded` indicates success. Preserve file paths, code blocks, and conclusions and include the Agent, task ID, state, and exit code if available. Verify code changes against the actual diff and test results. Report errors as returned.

## Resume and cancel

Use `task_resume` for follow-ups or corrections in the same session, passing the task `id` of the latest finished turn. Each turn gets a new task ID and keeps the stable `session_id`. In a new chat, use `session_list` to find the session and `session_get` to check `latest_task_id` and the native session status. If resuming fails, report why and let the user decide whether to start a new task.

When the user asks to stop, call `task_cancel` and report the returned state. Ending the wait process only stops the wait. When a task is `interrupted`, the Hermes gateway may still be running it. Verify its state before taking further action.

Pivor maintains this skill and syncs it to the current template when you update the connection.
