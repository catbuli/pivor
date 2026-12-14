# Changelog

Release notes for Pivor.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.0-beta.2] - 2026-12-14

### 简体中文

#### 新增

- **跨 Agent 任务交接**。新增 `task_handoff` MCP 工具，可将已完成的回合交给另一个 CLI 在同一工作区或 Git Worktree 中继续推进或独立复核，默认以只读权限执行并保留来源链路。
- **人工审批与回合权限记录**。为 Codex 与 Antigravity 新增写操作人工审批，可在原会话或桌面端逐次确认；任务历史按回合记录并展示实际生效的执行权限。
- **结构化输出校验与精简返回**。支持对 `output_schema` 的任务结果进行结构化校验，并新增精简返回模式以降低上下文占用。
- **任务无响应保护与告警**。新增任务无响应提醒与超时自动终止；自动解析并展示各回合实际使用的模型与推理强度，仪表盘新增任务告警提醒。

#### 改进

- **等待体验与服务生命周期**。`task_wait` 等待上限延长至 50 秒并优化轮询间隔；统一 CLI 与桌面端的后台服务生命周期管理，改进本机 CLI 路径探测与 MCP 路径校验。
- **桌面端托盘与性能**。重新设计 macOS 原生系统托盘菜单，减少冗余 UI 刷新以降低空闲与运行时的资源占用。

#### 修复

- **MCP 连接状态与自检**。从客户端请求自动记录 MCP 连接状态，并强化 `mcp-check` 只读协议校验与响应验证。

### English

#### Added

- **Cross-agent task handoffs.** Added the `task_handoff` MCP tool to pass a completed turn to another CLI in the same workspace or Git worktree, defaulting to read-only mode while preserving handoff provenance.
- **Interactive approvals and per-turn permissions.** Added interactive write approvals for Codex and Antigravity, confirmable in the host session or desktop app, and recorded effective permissions per turn.
- **Structured output validation and compact responses.** Added validation for `output_schema` task outputs and compact MCP task responses to reduce context overhead.
- **Inactivity protection and alerts.** Added task inactivity warnings and automatic timeouts, resolved and displayed actual model and reasoning effort per turn, and added dashboard task alerts.

#### Changed

- **Wait behavior and service lifecycle.** Extended `task_wait` to 50 seconds with tighter polling, unified CLI and desktop background service lifecycle management, and improved executable discovery and MCP path verification.
- **Desktop tray and performance.** Redesigned the native tray menu and reduced redundant UI refreshes across the desktop app.

#### Fixed

- **MCP connection tracking and verification.** Recorded MCP connections from client requests and enforced read-only `mcp-check` protocol and reply verification.

## [0.1.0-beta.1] - 2026-12-09

### 简体中文

- **本地任务委派**。提供 stdio 和 Streamable HTTP 入口、10 个 MCP 工具与 3 个协作模板。客户端断开后，已派发的任务可在后台继续运行。
- **六种 Agent CLI 接入**。支持 Codex、Antigravity、Claude Code、ZCode、DeepSeek Harness 和 Hermes。可一键安装 MCP 配置和委派技能。DeepSeek Harness 可使用 API Key 或官方账号运行任务，并沿用 Web 设置的模型和推理强度。
- **原生会话与任务结果**。可按目录、Agent 和关键词检索会话，再用原生会话 ID 续接。任务支持引用工作区文件和分页读取长输出。使用支持输出 Schema 的 Codex、Antigravity 或 Claude Code 版本时，可指定任务结果的结构。
- **调度与执行权限**。支持 1–8 个并发任务，默认 4 个。同目录及父子目录默认启用写保护，写任务可使用独立 Git Worktree。Codex 的「允许修改」模式可配置网络和额外可写目录。
- **桌面监控**。可查看任务进度、文件差异和失败原因，管理服务及清理历史。桌面支持中英双语、深浅色主题、系统托盘和任务通知。取消 Hermes 任务后，请在 Hermes 内确认网关任务是否结束。
- **安装包**。提供 macOS 13 及以上 Apple Silicon 桌面安装包和独立 CLI。桌面与 CLI 均可检查版本，签名构建支持应用内更新。

### English

- **Local task delegation.** Use 10 MCP tools and three collaboration templates over stdio or Streamable HTTP. Dispatched tasks can keep running in the background after the client disconnects.
- **Six Agent CLI integrations.** Connect Codex, Antigravity, Claude Code, ZCode, DeepSeek Harness, or Hermes. Install MCP configuration and delegation skills in one step. DeepSeek Harness supports API key or official account authentication and uses the model and reasoning effort selected in its Web settings.
- **Native sessions and task results.** Find sessions by directory, agent, or keyword and resume them with their native session IDs. Tasks accept workspace file references, and long outputs are available in pages. On supported versions of Codex, Antigravity, and Claude Code, you can specify an output schema for task results.
- **Scheduling and execution permissions.** Run 1–8 tasks concurrently, with a default of four. Writes in the same or nested directories are serialized by default. Write tasks can use separate Git worktrees. Codex Allow edits mode supports configurable network access and additional writable directories.
- **Desktop monitoring.** View task progress, diffs, and failure details, manage the service, and clean up task history. The desktop includes English and Simplified Chinese, light and dark themes, tray status, and task notifications. After cancelling a Hermes task, check whether it has ended in Hermes.
- **Installation.** Desktop and standalone CLI builds are available for Apple Silicon Macs running macOS 13 or later. Both can check for releases, and signed desktop builds support in-app updates.

[Unreleased]: https://github.com/catbuli/pivor/compare/v0.1.0-beta.2...HEAD
[0.1.0-beta.2]: https://github.com/catbuli/pivor/compare/v0.1.0-beta.1...v0.1.0-beta.2
[0.1.0-beta.1]: https://github.com/catbuli/pivor/releases/tag/v0.1.0-beta.1
