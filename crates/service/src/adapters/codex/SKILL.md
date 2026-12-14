---
name: pivor
description: Delegate independent tasks to local Agent CLIs (Codex, Antigravity, ZCode, DeepSeek Harness, Hermes, Claude Code) through Pivor MCP, wait for results, resume native sessions, and verify changes. Use when the user names another CLI or requests Agent collaboration. Routine local tasks can stay with the lead agent.
---

# Pivor

The lead agent dispatches tasks directly through Pivor MCP. External CLIs use a separate context. Follow the current session's delegation permissions and call MCP directly without starting a Codex subagent. Pivor subtasks cannot dispatch further Pivor tasks.

## Tools and Agents

Tools are usually prefixed with `mcp__pivor__`. If they are not loaded, discover them first and use the parameters exposed in the current session.

- Read-only queries: `cli_list`, `cli_models`, `session_list`, `session_get`
- Dispatch, resume and hand off with `task_start`, `task_resume` and `task_handoff`
- Wait and retrieve results with `task_wait` and `task_result`. Use `task_status` only to troubleshoot an interrupted or stalled wait or when the user explicitly asks for intermediate progress.
- Cancel: `task_cancel`

Check that the target Agent is `available` with `cli_list`. Honor the user's choice and report why it is unavailable if necessary. If the user did not specify an Agent, choose based on the task and availability.

For `task_start`, set `cwd` to an absolute path to an existing directory. Override the model and reasoning effort only when the task requires it. Check support with `cli_models`. Prefer `permission: read_only` for analysis and review when supported. A task can only request stricter permissions than the Agent's current configuration.

## Prepare and dispatch

Provide the goal, relevant context and files, allowed changes, and acceptance criteria in `prompt`. The external CLI starts with a separate context. Include the information it needs and leave out unrelated chat history.

Dispatch with `task_start`. Use a unique `idempotency_key` for each operation and reuse it on retries. Record the returned task `id` and stable `session_id`. Use the task ID for follow-up queries.

Dispatch independent tasks in parallel and continue with work that does not depend on them. For concurrent write tasks, use separate directories or worktrees and avoid editing the same files. Directory conflict checks do not isolate shared Git state.

## Task responses

When `interactive_approval` is true, use `task_wait` on the same MCP connection with the original `task_id`. Let the user respond to native approval forms. If a form fails, retry `task_wait` once with the same `task_id`. If the retry fails or the task returns `waiting_input`, tell the user to open the task in Pivor desktop and pause until they have decided. Then continue waiting on the same task. Never submit an approval yourself, retry the operation as a new task, or assume denial cancelled the turn.

For each `task_*` tool that advertises `response_mode`, prefer `"compact"`. Omit it on older tools. Check the returned `permission` and `uses_worktree`. For continued read-only reviews, explicitly send `permission: read_only` on every turn. Never dispatch again just to change response mode.

Compact `wait_command` prints only `{"ready":true}`. Call `task_result` with the original task ID after wake-up. For full text or JSON, use `limit: 65536` on `task_result` and pass each `output_next_offset` as `offset` until absent. Report known missing content when `output_incomplete` is true. A null value means unknown. When a `task_status` check is warranted, use full mode if you need raw retained events. If `hermes_stop_unconfirmed` appears, check Hermes before continuing.

## Hand off a finished task

For an authorized independent review or transfer, the lead agent calls `task_handoff` with the latest finished `source_task_id`, target `cli_id`, a new `prompt` and a fresh `idempotency_key`. It starts a separate session in the same live workspace, including any worktree. Use `workspace: original` only when the user wants the original directory instead. The new session and its resumes default to read-only. Set `permission: allow_edits` only for an authorized write turn when the target allows edits.

The target CLI can read files and send data to its provider. Share only user-authorized context. Leave `include_prompt`, `include_output` and `include_changes` off unless needed. They add the source turn's prompt, output or current Git base and changed paths, respectively. Changes require the source workspace and Git. Wait for the new task ID and verify its result. Never transfer work automatically on failure.

## Wait and retrieve results

`timeout_secs` on `task_start`, `task_resume` and `task_handoff` overrides the saved inactivity timeout for that turn (1..=86400 seconds). Omit it to use the saved setting (default 1800 seconds, can be disabled). Each stdout or stderr output event resets it. There is no hard limit on total task duration, so usually omit this parameter instead of estimating runtime. The same field on `task_wait` only limits that individual wait and does not change the task timeout. A returned `wait_command` waits for completion without a total runtime limit.

`task_start`, `task_resume` and `task_handoff` return immediately. A queued or started task still needs to finish.

- In a `task_wait` loop, keep calling `task_wait` with `timeout_secs: 50` until the task reaches a terminal state or `waiting_input`. After each routine 50-second wait timeout, call `task_wait` again without an intervening `task_status` call or progress update.
- Call `task_status` once only if a wait is interrupted, appears stalled, or the user explicitly asks for intermediate progress. Return to `task_wait` if the task is still active.
- If a `wait_command` is returned and the current terminal can reach Pivor's local IPC, you can run the command unchanged. If the terminal returns a running session ID, continue waiting with its terminal tool. Use that tool's own parameters and do not assume clients' `run_in_background` options or completion notifications apply here.
- A wait timeout or interrupted terminal wait can leave the task running. Keep using the original task ID. Do not dispatch a duplicate task.

Terminal states are `succeeded`, `failed`, `cancelled`, and `interrupted`. Once the task ends, retrieve the result with `task_result`. Only `succeeded` indicates success. For failures, report the exit code and error. Treat incomplete output as provisional.

## Resume, cancel, and verify

Use `task_resume` for follow-ups or corrections, passing the task `id` of the latest finished turn. Each turn gets a new task ID and keeps the stable `session_id`. Resend any supported model, effort, or read-only overrides needed for this turn.

In a new chat, find the session with `session_list` using the working directory, Agent, and keywords. Use `session_get` to check `latest_task_id`, state, and whether a native session exists. If resuming fails, report why and do not silently start a new session.

When the user asks to stop, call `task_cancel` and report the returned state. A Hermes gateway task may still run when its state is `interrupted`.

Summarize the findings and include the Agent, task ID, and state. Verify code changes against the actual diff and relevant test results even when the CLI reports success.

Template version: {{SKILL_VERSION}}. The Pivor installer maintains this file and overwrites manual edits when you update the connection.
