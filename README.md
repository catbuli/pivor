# Pivor

简体中文 | [English](README.en.md)

[![Release](https://img.shields.io/github/v/release/catbuli/pivor?display_name=tag)](https://github.com/catbuli/pivor/releases)
[![CI](https://github.com/catbuli/pivor/actions/workflows/check.yml/badge.svg)](https://github.com/catbuli/pivor/actions/workflows/check.yml)
[![License: Apache 2.0](https://img.shields.io/badge/License-Apache%202.0-blue.svg)](LICENSE)
[![Platform](https://img.shields.io/badge/macOS-13%2B%20Apple%20Silicon-black)](https://github.com/catbuli/pivor/releases)

**在不离开当前客户端的前提下，通过单一本地 MCP 服务调度本机多个编程 Agent CLI。**

Pivor 不是又一个 AI 聊天窗口，而是一个纯本地运行的 Agent CLI 调度中心。你可以在自己最顺手的 MCP 客户端里继续对话，把代码审查、独立开发、排错或长耗时任务派发给本机已安装的 **Codex CLI**、**Antigravity CLI**、**Claude Code**、**ZCode CLI**、**DeepSeek Harness** 与 **Hermes Agent**，并支持多轮原生会话续接与 Git Worktree 隔离。

---

## 核心特性

- **统一 MCP 入口**：提供 stdio 与 Streamable HTTP 双入口、10 个标准工具与 3 个协作 Prompt 模板，主 Agent 可直接派发、等待、取消和检索任务。
- **独立 Rust 后台**：关闭桌面窗口或断开客户端连接不会中断正在运行的任务；支持 1–8 并发（默认 4）、同目录写冲突保护、防重复派发、大输出分页读取与异常进程回收。
- **原生会话续接与跨聊天检索**：基于各 CLI 原生会话 ID 续接上下文，换了主聊天也能按目录、Agent 和关键词找回历史会话并继续推进。
- **Git Worktree 隔离**：可为写任务自动或按需创建独立 Worktree 与 `pivor/*` 分支。桌面端可查看改动、复制合并命令和清理 Worktree。共用目录时，「当前工作区改动」展示整个工作区相对 HEAD 的差异。
- **任务上下文与失败原因**：派发或续接时可引用工作区文件。任务失败时可查看原始错误，以及可识别的认证、权限、限流和超时等原因。
- **一键客户端接入**：自动扫描、备份并安全写入对应客户端的 MCP 配置与委派技能（`SKILL.md`），附带协议自检与历史握手诊断。
- **轻量原生桌面端**：采用 Tauri 2 + React，贴近 macOS 系统设置风格，支持中英双语、深浅色主题、系统托盘状态、任务通知与版本更新检查。
- **本地运行，零遥测**。Pivor 后台仅监听本机回环地址，使用随机令牌认证。Pivor 不上传代码或配置，也不保存模型平台密钥。各 CLI 自行管理登录凭据，执行任务时可能将任务内容发送给模型服务商。

---

## 支持的 Agent CLI

Pivor 通过 MCP 接收任务，再启动本机 CLI 执行。

✅ 已接入 · 🚧 官方已有能力或入口，Pivor 未接入 · ❌ 当前调用方式不支持 · ❔ 支持情况待核实

| 功能 | Codex | Antigravity | Claude Code | ZCode | DeepSeek Harness | Hermes |
| --- | :---: | :---: | :---: | :---: | :---: | :---: |
| 执行命令 | `codex` | `agy` | `claude` | `zcode` | `dsh` | `hermes` |
| 适配 CLI 版本 | `0.176.0-alpha.10` | `1.5.29` | `2.1.311` | `0.18.3` | `0.2.2-rc.5` | `v0.23.6` |
| CLI 实机验收 | 已验收 | 已验收 | 待验收 | 部分验证 | 已验收 | 部分验证 |
| 原生账号认证 | ✅ | ✅ | ❔ | ❌ | ✅ | ❔ |
| 只读 / 规划模式 | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ |
| 允许修改 | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Pivor 内查询模型目录 | ✅ | ✅ | ✅ | ❌ | ❌ | ❌ |
| 任务级模型覆盖 | ✅ | ✅ | ✅ | ❌ | ❌ | ✅ |
| 任务级推理强度 | ✅ | ✅ | ✅ | ❌ | ❌ | ✅ |
| 原生会话续接 | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| 工作区文件引用 | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| 写任务 Git Worktree 隔离 | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| 输出 Schema 约束 | ✅ | ✅ | ✅ | ❔ | ❔ | ❔ |
| 可确认运行中任务已取消 | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ |
| 人工审批 | 🚧 | 🚧 | 🚧 | 🚧 | 🚧 | 🚧 |
| 自动审查 | 🚧 | 🚧 | 🚧 | ❔ | 🚧 | ❔ |
| 命令网络控制 | ✅ | 🚧 | 🚧 | ❔ | ❔ | ❔ |
| 额外可写目录 | ✅ | 🚧 | 🚧 | ❔ | ❔ | ❔ |

### MCP 客户端接入

在这些客户端中调用 Pivor，可将任务派发给上表中的任意可用 CLI。

| 功能 | Codex | Antigravity | Claude Code | ZCode | DeepSeek Harness | Hermes |
| --- | :---: | :---: | :---: | :---: | :---: | :---: |
| 一键安装 MCP | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| 安装委派技能 | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| macOS 桌面端版本 | ChatGPT `26.1204.51411` | Antigravity `2.39.0` | — | ZCode `4.1.2` | — | — |

---

## 工作原理

```text
你的主客户端（Antigravity / Codex 等 MCP 客户端）
    │
    ├─ stdio ──▶ pivor mcp ──┐
    │                        ▼
    └─ HTTP /mcp ──────▶ pivor serve（独立 Rust 后台 + SQLite）
                             ├─ 任务调度 / 同目录写保护 / Git Worktree
                             └─ CLI 适配器 ──▶ Codex / Antigravity / Claude Code / ZCode / DeepSeek / Hermes
                             ▲
                             │ 本地管理 API + SSE
                       Tauri 2 桌面端（仅配置与状态监控）
```

---

## 快速开始

### 1. 安装 Pivor

从 [GitHub Releases](https://github.com/catbuli/pivor/releases) 下载对应产物（当前官方预编译提供 **macOS 13.0+ Apple Silicon**）：

- **桌面端（含内置 CLI）**：下载 `Pivor_<version>_aarch64.dmg`，打开并将 `Pivor.app` 拖入「应用程序」。
- **仅 CLI**：下载 `pivor-aarch64-apple-darwin.tar.gz`，解压后放入 `PATH` 目录。

> 在下载目录运行 `shasum -a 256 <文件名>`，将结果与同一版本 `SHA256SUMS.txt` 中对应文件的校验值比对。当前默认构建使用 ad-hoc 签名，首次打开若被 macOS 拦截，请在「系统设置 → 隐私与安全性」点击「仍要打开」。

### 2. 接入你的 MCP 客户端

先安装要执行任务的 Agent CLI，按其要求登录或配置 API Key，确认能在终端中独立运行。

打开 Pivor，在侧栏的 **「本机 CLI」** 下选择你平时用来聊天的客户端，在 **「MCP 接入」** 中点击 **「安装 MCP」**。

也可以用命令行接入。如果只安装了桌面应用，以下命令中的 `pivor` 可替换为 `/Applications/Pivor.app/Contents/MacOS/pivor`。

```sh
pivor connect --scan              # 只读扫描本机支持的客户端
pivor connect                     # 交互选择并安装
pivor connect --client codex      # 为指定客户端安装（codex / antigravity / claude / zcode / deepseek / hermes）
pivor connect --client codex --check
```

安装完成后，在目标客户端中**重新加载 MCP 或新建聊天**即可生效。

### 3. 在原客户端中直接委派任务

首次使用可以先在聊天中发起只读审查。要修改文件，请在 Pivor 的 **「本机 CLI」** 下选择执行任务的 CLI，将 **「任务权限」** 设为 **「允许修改」**，然后点击 **「保存配置」**。

- `用 Codex 只读审查当前目录的改动，列出潜在边界问题`
- `派发一个独立任务给 Antigravity，排查 src/ 中的这个报错并在独立 worktree 中修复`
- `找回刚才那个 Codex 会话，继续补充单元测试`

---

## MCP 工具与常用 CLI

### MCP 工具一览

| 工具 | 用途 |
| --- | --- |
| `cli_list` | 列出已启用的 Agent、可用状态与能力声明 |
| `cli_models` | 查询指定 Agent 支持的模型与推理强度目录 |
| `session_list` | 按工作目录、Agent、关键词分页检索会话 |
| `session_get` | 查看会话详情、最新任务 ID 与回合摘要 |
| `task_start` | 派发新任务，支持只读降权、模型/强度覆盖、文件引用、Worktree、输出 Schema 与幂等键 |
| `task_resume` | 基于最新已结束的原生回合续接，可按 CLI 能力指定文件和输出 Schema |
| `task_status` | 查询任务状态、排队位置与增量执行步骤 |
| `task_wait` | 有界等待任务进展（支持 MCP 进度通知与后台 `wait_command`） |
| `task_result` | 分页读取任务输出，查看退出信息、原始错误和可识别的失败类别 |
| `task_cancel` | 取消排队或运行中的受管任务 |

同时提供 `code-review`、`second-opinion`、`bug-triage` 三个原生 MCP Prompt 模板。

### 常用 CLI 命令

```sh
pivor doctor                                          # 检查后台连接与各 CLI 状态
pivor sessions --cwd /abs/path --agent codex          # 检索历史会话
pivor session <会话ID> --limit 20                     # 查看会话回合摘要
pivor update                                          # 检查新版本（默认检查本仓库 Releases）
pivor stop                                            # 停止独立后台服务
```

如需手动配置 stdio MCP 客户端，将 `command` 设为 `pivor` 的绝对路径，`args` 设为 `["mcp"]`（后台未运行时会自动拉起）。

---

## 从源码构建与开发

### 环境要求

- Rust `1.92+`
- Node.js `24`、pnpm `10`
- 对应平台的 [Tauri 2 系统依赖](https://v2.tauri.app/start/prerequisites/)

### 本地开发

```sh
pnpm install --frozen-lockfile
pnpm run dev
```

`pnpm run dev` 会同时启动 Rust 后台、Vite 前端与 Tauri 桌面（`Ctrl+C` 一并退出）。

### 本地打包与安装（macOS）

```sh
pnpm bundle:macos        # 生成 .app 与 DMG（位于 target/release/bundle/）
pnpm install:macos       # 打包并安装到 /Applications/Pivor.app，同时链接 ~/.local/bin/pivor
```

---

## 相关文档与许可证

- [更新日志](CHANGELOG.md)
- [安全政策与漏洞上报](SECURITY.md)
- [第三方组件与品牌标识声明](THIRD_PARTY_NOTICES.md)

Pivor 由 [CatBuli](https://github.com/catbuli) 创建，原创代码采用 [Apache License 2.0](LICENSE)。署名信息见 [NOTICE](NOTICE)。

各执行端品牌名称及标识归各自权利人所有。
