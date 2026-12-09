# Changelog

Release notes for Pivor.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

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
