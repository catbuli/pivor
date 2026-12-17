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

- **统一 MCP 入口**支持 stdio 与 Streamable HTTP、精简返回模式和结构化 `output_schema` 校验，提供 12 个工具和 3 个协作 Prompt 模板。
- **具名 Agent 预设**可为已安装的 CLI 保存常用模型、推理强度、权限、Worktree 偏好和角色指令。在原客户端按名称或角色委派即可应用预设。
- **跨 Agent 交接**可将已完成回合交给指定 Agent 或 CLI，在同一工作区或 Worktree 中独立复核或继续执行。交接默认只读，按需共享当前回合、来源会话或获授权的多跳历史，可附带关键步骤和 Git 变更统计。
- **独立 Rust 后台**：关闭桌面窗口或断开客户端连接不中断运行中的任务；支持多任务并发、同目录写冲突保护、无响应提醒与自动终止、大输出分页读取及异常进程回收。
- **原生会话续接与跨聊天检索**基于各 CLI 原生会话 ID 续接上下文，换了主聊天也能按目录、CLI、具名 Agent 或关键词找回历史会话。
- **Git Worktree 隔离与人工审批**：可为写任务自动或按需创建独立 Worktree 与 `pivor/*` 分支，在桌面端查看差异、复制合并命令与清理；支持按 CLI 开启写操作人工审批，在原会话或桌面端逐次确认。
- **一键客户端接入**：自动扫描、备份并写入支持客户端的 MCP 配置与委派技能（`SKILL.md`），内置协议自检与连接诊断。
- **轻量原生桌面端**：基于 Tauri 2 + React，贴近 macOS 系统设置风格，支持中英双语、深浅色主题、系统托盘状态、任务通知与版本更新检查。
- **本地运行，零遥测**：后台仅监听本机回环地址，使用独立随机令牌认证；不上传代码或配置，也不保存模型平台密钥，各 CLI 自行管理登录凭据。

---

## 支持的 Agent CLI

Pivor 通过 MCP 接收任务，再启动本机 CLI 执行。

✅ 已接入 · 🚧 官方已有能力或入口，Pivor 未接入 · ❌ 当前调用方式不支持 · ❔ 支持情况待核实

| 功能 | Codex | Antigravity | Claude Code | ZCode | DeepSeek Harness | Hermes |
| --- | :---: | :---: | :---: | :---: | :---: | :---: |
| 执行命令 | `codex` | `agy` | `claude` | `zcode` | `dsh` | `hermes` |
| 适配 CLI 版本 | `0.177.4` | `1.5.30` | `2.1.311` | `0.18.3` | `0.2.2-rc.5` | `v0.23.6` |
| CLI 实机验收 | 已验收 | 已验收 | 待验收 | 部分验证 | 已验收 | 部分验证 |
| 原生账号认证 | ✅ | ✅ | ❔ | ✅ | ✅ | ❔ |
| 只读 / 规划模式 | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ |
| 允许修改 | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Pivor 内模型目录 | ✅ | ✅ | ✅ | ✅ 固定套餐目录 | ✅ | ❌ |
| 任务级模型覆盖 | ✅ | ✅ | ✅ | ✅ 新会话 | ✅ | ✅ |
| 任务级推理强度 | ✅ | ✅ | ✅ | ✅ 新会话 | ✅ | ✅ |
| 原生会话续接 | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| 工作区文件引用 | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| 写任务 Git Worktree 隔离 | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| 输出 Schema 约束 | ✅ | ✅ 仅普通模式 | ✅ | ❔ | ❔ | ❔ |
| 可确认运行中任务已取消 | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ |
| 人工审批 | ✅ | ✅ | 🚧 | 🚧 | ✅ | 🚧 |
| 自动审查 | 🚧 | 🚧 | 🚧 | ❔ | 🚧 | ❔ |
| 命令网络控制 | ✅ | 🚧 | 🚧 | ❔ | ❔ | ❔ |
| 额外可写目录 | ✅ | 🚧 | 🚧 | ❔ | ❔ | ❔ |

DeepSeek Harness 的提供商、凭据与模型定义以 Harness 的 Web profile 为单一配置来源，Pivor 只为本次执行生成临时补丁，不改写 Harness 的持久 patch 或账号设置。在「模型与推理强度」中，全部提供商的模型以 `provider/model` 形式列出，留空沿用 Web 默认选择。新会话与原生续接均可覆盖模型和推理强度；切换提供商或模型时不继承原路由的 Web 默认档位，目标路由的推理档位在选中时按需查询。

DeepSeek Harness 按人工审批开关选择执行通道。关闭时（默认）使用无人值守的 `headless` 通道，按任务权限以只读或 `workspace-write` 加 `--approval-policy never` 运行；开启后切换到标准 ACP 通道，基础沙箱固定为 `read-only + ask`：只读任务拒绝一切提权请求，允许修改的任务在 `write`、`edit`、`bash` 等工具请求提权时，在原会话或桌面端逐次批准或拒绝，每次授权只生效一次，不提供完全访问或自动批准。两条通道使用相互独立的原生会话存储，首期不支持跨通道直接续接：切换审批开关后，请恢复原开关续接原会话，或新建会话、改用 `task_handoff`。上下文整理任务始终使用只读 `headless` 通道，`output_schema` 在两条通道下均不支持。

### MCP 客户端接入

在这些客户端中接入 Pivor 后，即可将任务派发给上表中的任意可用 CLI。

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
                       Tauri 2 桌面端（配置、状态与审批）
```

---

## 快速开始

### 1. 安装 Pivor

从 [GitHub Releases](https://github.com/catbuli/pivor/releases) 下载对应产物（当前官方预编译提供 **macOS 13.0+ Apple Silicon**）：

- **桌面端（含内置 CLI）**：下载 `Pivor_<version>_aarch64.dmg`，将 `Pivor.app` 拖入「应用程序」。
- **仅 CLI**：下载 `pivor-aarch64-apple-darwin.tar.gz`，解压后放入 `PATH` 目录。

> 可使用同版本的 `SHA256SUMS.txt` 校验下载文件。默认构建采用 ad-hoc 签名，首次打开若被 macOS 拦截，请在「系统设置 → 隐私与安全性」中点击「仍要打开」。

### 2. 接入你的 MCP 客户端

先确保需要执行任务的本机 Agent CLI 已安装并完成登录或 API Key 配置，然后任选一种方式接入：

- **桌面端一键接入**：打开 Pivor，在侧栏 **「本机 CLI」** 中选择你的主客户端，点击 **「安装 MCP」**。
- **命令行接入**：打开桌面应用或运行 `pivor serve` 启动后台，再执行：

```sh
pivor connect --scan              # 扫描本机支持的客户端
pivor connect                     # 交互选择并安装
pivor connect --client codex      # 为指定客户端安装（codex / antigravity / claude / zcode / deepseek / hermes）
```

安装完成后，在目标客户端中**重新加载 MCP 或新建聊天**即可生效。如需手动配置 stdio MCP，将 `command` 设为 `pivor` 绝对路径、`args` 设为 `["mcp"]`。

官方 `zcode` CLI 在终端完成认证。使用 `ZCode.app` 内置入口时，Pivor 桌面端的 **本机 CLI → ZCode → ZCode 内置入口授权** 会优先检查并复用本机已有授权。需要授权时可在浏览器选择 BigModel（国内版）或 Z.AI（国际版）。退出前，Pivor 会提示本次操作将清除 ZCode 桌面应用与独立 CLI 共享的本机编程套餐授权和密钥。内置入口认证失败时，可从任务详情打开账号设置。

在「模型与推理强度」中，可为新会话选择 GLM-5.4、GLM-5.3、GLM-5.3-Flash 和 low、high、max。覆盖选项使用已登录的个人编程套餐，留空沿用 CLI 设置。续接时沿用原生会话的模型和档位。

### 3. 在原客户端中直接委派任务

支持只读的执行端默认以只读权限运行。需要写入时，在 Pivor 的 **「本机 CLI」** 中为对应 CLI 开启 **「允许修改」**。交接及其每轮续接仍默认只读，写入回合经用户授权后须显式传入 `permission: allow_edits`。

- `用 Codex 只读审查当前目录的改动，列出潜在边界问题`
- `让设计 Agent 看一下这个设置页，按优先级列出可用性问题`
- `派发一个独立任务给 Antigravity，排查 src/ 中的这个报错并在独立 worktree 中修复`
- `找回刚才那个 Codex 会话，继续补充单元测试`
- `让 Claude Code 在刚才 Codex 的 Worktree 里只读复核改动，别转发 Codex 的回答`

---

## 交接上下文

`task_handoff` 默认使用 `history_scope: turn`。选用 `session` 或 `chain` 时，至少开启 `include_prompt`、`include_output`、`include_steps` 中的一项，并且多跳历史受每次上游交接授权的约束。`include_diff_stats: true` 需配合来源工作区和 `include_changes: true`，出队时采集相对路径和行数。

桌面「Agent → 系统内置 Agent → 上下文整理」默认关闭。启用后，符合条件的已授权历史会发送给所选执行端压缩。整理失败或取消时，目标任务自动使用原始交接上下文。任务记录可查看整理状态和关联的系统任务，也可在等待期间选择「跳过整理，立即执行」。

## MCP 工具与常用 CLI

### MCP 工具一览

| 工具 | 用途 |
| --- | --- |
| `cli_list` | 列出本机 CLI 的启用状态、可用性与能力 |
| `cli_models` | 查询指定 CLI 支持的模型与推理强度 |
| `agent_list` | 只读列出已启用的具名 Agent、预设和可用状态，空配置返回 `[]` |
| `session_list` | 按工作目录、CLI、可选的 `agent_id` 和关键词分页检索会话 |
| `session_get` | 查看会话详情、最新任务 ID、回合摘要与 Agent 身份 |
| `task_start` | 选择 `agent_id` 或 `cli_id` 派发新任务，支持权限、模型、文件引用、Worktree、输出 Schema 与幂等键 |
| `task_resume` | 用最新已结束的 `task_id` 续接原生会话，可显式覆盖本轮模型和推理强度，并按 CLI 能力指定文件和输出 Schema |
| `task_handoff` | 选择 `agent_id` 或 `cli_id` 接收最新已结束的任务，另开会话并记录来源，默认只读 |
| `task_status` | 查询任务状态、排队位置与增量执行步骤 |
| `task_wait` | 有界等待任务进展（支持 MCP 进度通知、人工审批表单与后台 `wait_command`） |
| `task_result` | 分页读取任务输出，查看退出信息、原始错误和可识别的失败类别 |
| `task_cancel` | 取消排队或运行中的受管任务 |

点名 Agent 时，从 `agent_list` 选取可用的 `agent_id`。未要求覆盖时省略 `model` 和 `reasoning_effort`，直接使用预设。列表以 `has_instructions` 表示是否配置角色指令。指定 Agent 不可用时报告 `unavailable_reason`。明确指定 CLI 时，通过 `cli_list` 选取 `cli_id`。派发和交接均只传一个目标 ID。

续接仅用 `task_id` 选择目标。原 Agent 停用、删除或改绑其他 CLI 时，按原 CLI 当前配置续接原生会话。若上一轮只读且本轮省略权限，则保持只读。`session_get` 和所有 `task_*` 返回（含精简模式）包含实际 `agent_id`、`agent_name` 及适用的 `agent_fallback_reason`。

同时提供 `code-review`、`second-opinion`、`bug-triage` 三个原生 MCP Prompt 模板。

### 常用 CLI 命令

```sh
pivor serve                                           # 在当前终端运行后台
pivor paths                                           # 查看数据目录、可执行文件和兼容版本
pivor doctor                                          # 检查后台连接与各 CLI 状态
pivor mcp-check                                       # 检查 stdio MCP 协议和 CLI 列表
pivor sessions --cwd /abs/path --cli codex            # 检索历史会话
pivor session <会话ID> --limit 20                     # 查看会话回合摘要
pivor update                                          # 检查新版本
pivor stop                                            # 后台空闲时停止（加 --cancel-active 可取消活动任务）
```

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

仅用浏览器预览前端时，可分别运行 `pnpm run service` 和 `pnpm run web`。

`pnpm test:desktop` 使用模拟计时和事件验证桌面端状态逻辑，`pnpm build` 执行前端类型检查并生成构建产物。两条命令均可离线运行。

桌面端的仪表盘、任务记录、本机 CLI 和全局设置各有一个 [页面目录](apps/desktop/src/pages)，页面专用组件与入口放在一起。通用控件放在 [ui/components](apps/desktop/src/ui/components)，按槽位组织的样式和外观预设放在 [ui/presenters](apps/desktop/src/ui/presenters)，跨页面的应用内组件放在 [components](apps/desktop/src/components)。[导航类型](apps/desktop/src/navigation.ts) 描述当前页面、CLI 标识或设置页签，侧栏和原生通知共用窗口的导航状态。

具名 Agent 功能的本机 HTTP API 兼容版本为 `5`。版本 `4` 仅保留状态查询及经确认的切换和停服能力。`GET /api/v1/clis` 列出执行入口及能力。`/api/v1/clis/login`、`/api/v1/clis/account` 和 `/api/v1/clis/logout` 接受 POST 请求，仅供 `ZCode.app` 内置入口管理账号。请求不支持该能力的 CLI 会返回 `unsupported_capability`。任务预检使用 `cli_unavailable` 和 `cli_startup_failed` 报告入口不可用或启动失败。账号处理实现见 [manager/login.rs](crates/service/src/manager/login.rs)。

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
