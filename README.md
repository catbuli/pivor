<div align="center">

<img src="apps/desktop/src-tauri/icons/128x128@2x.png" width="88" height="88" alt="Pivor" />

<h1>Pivor</h1>

<p><strong>统一调度本地 Coding Agent CLI 的 MCP 服务</strong></p>

<p>
  <a href="https://github.com/catbuli/pivor/releases"><img src="https://img.shields.io/github/v/release/catbuli/pivor?display_name=tag&style=flat-square&color=10b981&label=Release" alt="Release" /></a>
  <a href="https://github.com/catbuli/pivor/actions/workflows/check.yml"><img src="https://img.shields.io/github/actions/workflow/status/catbuli/pivor/check.yml?style=flat-square&label=CI" alt="CI" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-Apache%202.0-1d2025?style=flat-square" alt="License: Apache 2.0" /></a>
  <a href="https://github.com/catbuli/pivor/releases"><img src="https://img.shields.io/badge/Platform-macOS%2013%2B%20Apple%20Silicon-1d2025?style=flat-square&logo=apple&logoColor=white" alt="Platform" /></a>
</p>

<p>
  <strong>简体中文</strong> · <a href="README.en.md">English</a>
</p>

<p>
  <a href="#核心特性">核心特性</a> ·
  <a href="#工作原理">工作原理</a> ·
  <a href="#快速开始">快速开始</a> ·
  <a href="#支持的-agent-cli">支持的 CLI</a> ·
  <a href="#mcp-工具与-cli-参考">MCP 工具</a> ·
  <a href="#从源码构建">从源码构建</a>
</p>

</div>

---

在常用的 MCP 客户端里继续对话，把代码审查、独立开发、排错或长耗时任务直接派给本机已安装的 **Codex**、**Antigravity**、**Claude Code**、**ZCode**、**DeepSeek Harness** 和 **Hermes**。

Pivor 在后台负责并发调度、原生会话续接、跨 Agent 交接、Git Worktree 隔离与人工审批，并附带一个轻量桌面端用于配置、监控和实时拓扑查看。

| 常见场景 | 处理方式 |
| --- | --- |
| 多个 Agent 之间反复切窗口、手动复制 diff | 在单一主客户端通过 12 个 MCP 工具统一派发、续接与交接 |
| 并行改代码容易互相覆盖文件 | 内置同目录写冲突保护，支持自动创建独立 Git Worktree 与 `pivor/*` 分支 |
| 关掉窗口或断连导致长任务中断 | 独立 Rust 后台常驻运行，支持无响应提醒、自动终止与异常进程回收 |
| 担心密钥托管或代码上传 | 纯本地回环监听、零遥测，不保存任何模型平台密钥，凭据全由各 CLI 自行管理 |

---

## 核心特性

- **统一 MCP 入口**：同时支持 `stdio` 与 Streamable HTTP，提供精简返回模式、结构化 `output_schema` 校验，内置 12 个工具与 3 个协作 Prompt 模板。
- **具名 Agent 预设**：为已安装的 CLI 保存常用模型、推理强度、权限、Worktree 偏好与角色指令，在原客户端直接按名称或角色委派。
- **跨 Agent 交接与上下文整理**：将已完成回合交给其他 Agent 或 CLI 独立复核或继续执行；交接默认只读，按需共享单回合、来源会话或获授权的多跳历史，可选开启内置「上下文整理」自动压缩历史。
- **独立 Rust 后台**：关闭桌面窗口或断开客户端连接不中断任务；支持并发调度、同目录写冲突保护、无响应提醒与自动终止、大输出分页读取及进程树回收。
- **原生会话续接与跨聊天检索**：基于各 CLI 原生会话 ID 续接上下文；换了主聊天也能按目录、CLI、具名 Agent 或关键词找回历史会话。
- **Git Worktree 隔离与人工审批**：为写任务自动或按需创建独立 Worktree 与 `pivor/*` 分支，在桌面端查看差异与清理；支持按 CLI 开启写操作人工审批，在原会话或桌面端逐次确认。
- **实时拓扑视图与原生桌面端**：基于 Tauri 2 + React，提供贴近 macOS 系统设置风格的界面、实时 Agent 协作拓扑图、中英双语、深浅色主题、系统托盘状态、原生通知与更新检查。
- **一键客户端接入**：自动扫描、备份并写入支持客户端的 MCP 配置与委派技能（`SKILL.md`），内置协议自检与连接诊断。
- **本地优先，零遥测**：仅监听本机回环地址并使用独立随机令牌认证，不上传代码或配置，不保存任何 API Key 或账号凭据。

---

## 工作原理

```mermaid
flowchart LR
    subgraph Entry["接入入口"]
        Client["主 MCP 客户端<br/>Antigravity · Codex · Claude 等"]
        Bridge["pivor mcp<br/>stdio 桥接"]
        Desktop["Tauri 2 桌面端<br/>配置 · 拓扑 · 审批"]
    end

    subgraph Service["pivor serve（独立 Rust 后台）"]
        API["MCP / 本地管理 API"]
        Core["任务调度 · 目录写锁<br/>Git Worktree · 审批通道"]
        DB[("SQLite<br/>配置 · 任务 · 会话")]
        Adapters["CLI 适配器层"]
    end

    subgraph CLIs["本机 Agent CLI"]
        Codex["Codex (codex)"]
        Agy["Antigravity (agy)"]
        Claude["Claude Code (claude)"]
        ZCode["ZCode (zcode)"]
        DSH["DeepSeek Harness (dsh)"]
        Hermes["Hermes (hermes)"]
    end

    Client -- "stdio" --> Bridge --> API
    Client -- "HTTP /mcp" --> API
    Desktop <-- "HTTP + SSE" --> API
    API --> Core
    Core <--> DB
    Core --> Adapters
    Adapters --> Codex & Agy & Claude & ZCode & DSH & Hermes
```

---

## 快速开始

### 1. 安装 Pivor

从 [GitHub Releases](https://github.com/catbuli/pivor/releases) 下载对应产物（当前官方预编译提供 **macOS 13.0+ Apple Silicon**）：

- **桌面端（含内置 CLI）**：下载 `Pivor_<version>_aarch64.dmg`，将 `Pivor.app` 拖入「应用程序」。
- **仅 CLI**：下载 `pivor-aarch64-apple-darwin.tar.gz`，解压后放入 `PATH` 目录。

> [!NOTE]
> 可使用同版本的 `SHA256SUMS.txt` 校验下载文件。默认构建采用 ad-hoc 签名，首次打开若被 macOS 拦截，请在 **系统设置 → 隐私与安全性** 中点击 **仍要打开**。

### 2. 接入你的 MCP 客户端

先确保需要执行任务的本机 Agent CLI 已安装并完成登录或 API Key 配置，然后任选一种方式接入：

- **桌面端一键接入**：打开 Pivor，在侧栏 **本机 CLI** 中选择你的主客户端，点击 **安装 MCP**。
- **命令行接入**：打开桌面应用或运行 `pivor serve` 启动后台，再执行：

```sh
pivor connect --scan              # 扫描本机支持的客户端
pivor connect                     # 交互选择并安装
pivor connect --client codex      # 为指定客户端安装（codex / antigravity / claude / zcode / deepseek / hermes）
```

安装完成后，在目标客户端中**重新加载 MCP 或新建聊天**即可生效。如需手动配置 stdio MCP，将 `command` 设为 `pivor` 绝对路径、`args` 设为 `["mcp"]`。

### 3. 在原客户端中直接委派任务

支持只读的执行端默认以只读权限运行。需要写入时，在 Pivor 的 **本机 CLI** 中为对应 CLI 开启 **允许修改**；交接及其每轮续接仍默认只读，写入回合经用户授权后须显式传入 `permission: allow_edits`。

试着在你的主客户端里直接这样说：

- `用 Codex 只读审查当前目录的改动，列出潜在边界问题`
- `让设计 Agent 看一下这个设置页，按优先级列出可用性问题`
- `派发一个独立任务给 Antigravity，排查 src/ 中的这个报错并在独立 worktree 中修复`
- `找回刚才那个 Codex 会话，继续补充单元测试`
- `让 Claude Code 在刚才 Codex 的 Worktree 里只读复核改动，别转发 Codex 的回答`

---

## 支持的 Agent CLI

Pivor 通过 MCP 接收任务，再启动本机 CLI 执行。

> **图例**：✅ 已接入 · 🚧 官方已有能力或入口，Pivor 未接入 · ❌ 当前调用方式不支持 · ❔ 支持情况待核实

| 功能 | Codex | Antigravity | Claude Code | ZCode | DeepSeek Harness | Hermes |
| --- | :---: | :---: | :---: | :---: | :---: | :---: |
| 执行命令 | `codex` | `agy` | `claude` | `zcode` | `dsh` | `hermes` |
| 适配 CLI 版本 | `0.177.4` | `1.5.30` | `2.1.311` | `0.18.4` | `0.3.0-rc.4` | `v0.23.6` |
| CLI 实机验收 | 已验收 | 已验收 | 待验收 | 已验收 | 关键流程已验收 | 部分验证 |
| 原生账号认证 | ✅ | ✅ | ❔ | ✅ | ✅ | ❔ |
| 只读 / 规划模式 | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ |
| 允许修改 | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| Pivor 内模型目录 | ✅ | ✅ | ✅ | ✅¹ | ✅ | ❌ |
| 任务级模型覆盖 | ✅ | ✅ | ✅ | ✅² | ✅ | ✅ |
| 任务级推理强度 | ✅ | ✅ | ✅ | ✅² | ✅ | ✅ |
| 原生会话续接 | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| 工作区文件引用 | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| 写任务 Git Worktree 隔离 | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| 输出 Schema 约束 | ✅ | ✅³ | ✅ | ❌ | ❌ | ❔ |
| 可确认运行中任务已取消 | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ |
| 人工审批 | ✅ | ✅ | 🚧 | 🚧 | ✅ | 🚧 |
| 自动审查 | 🚧 | 🚧 | 🚧 | ❌ | 🚧 | ❔ |
| 命令网络控制 | ✅ | 🚧 | 🚧 | ❌ | ❌ | ❔ |
| 额外可写目录 | ✅ | 🚧 | 🚧 | ❌ | 🚧 | ❔ |

<sub>¹ 仅内置固定编程套餐目录（GLM-5.4 / GLM-5.3 / GLM-5.3-Flash）。 · ² 仅对新会话生效，续接沿用原会话设置。 · ³ 仅普通模式支持，开启人工审批后的 ACP 模式不支持。</sub>

### MCP 客户端接入

在这些客户端中接入 Pivor 后，即可将任务派发给上表中的任意可用 CLI。

| 功能 | Codex | Antigravity | Claude Code | ZCode | DeepSeek Harness | Hermes |
| --- | :---: | :---: | :---: | :---: | :---: | :---: |
| 一键安装 MCP | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| 安装委派技能 | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| macOS 桌面端版本 | ChatGPT `26.1204.51411` | Antigravity `2.39.0` | — | ZCode `4.2.1` | — | — |

<details>
<summary><strong>各平台适配说明（DeepSeek Harness / ZCode / Claude Code / Hermes）</strong></summary>

#### DeepSeek Harness (`dsh`)
- **验收范围**：在 macOS arm64 使用真实 `dsh 0.3.0-rc.4` 与隔离的本地假模型，验证了模型发现、headless 和 ACP 新建及续接、单次批准与拒绝。官方账号认证的实机记录来自 `0.2.2-rc.5`。新版运行中 Bash 的取消受宿主沙箱限制，尚未验证。
- **单一配置来源**：提供商、凭据与模型定义统一以 Harness 的 `web` profile 为准。Pivor 每次仅为本次执行生成临时补丁，不改写 Harness 的持久 patch 或账号设置。
- **动态模型目录与覆盖**：通过隔离 `DSH_HOME` 的 ACP 会话动态发现全部提供商模型，以 `provider/model` 形式列出（内存缓存 5 分钟，不持久化），选中时按需查询目标路由的推理强度。新会话与原生续接均可覆盖模型与推理强度；切换提供商或模型时不继承原路由的 Web 默认档位，留空沿用 Web 默认选择。
- **双通道与人工审批**：
  - **关闭审批（默认）**：使用 `headless` 通道，按任务权限以 `read-only` 或 `workspace-write` 加 `--approval-policy never` 运行。
  - **开启审批**：切换至标准 ACP 通道，基础沙箱固定为 `read-only + ask`。Pivor 仅在 ACP profile 中存在旧版 `tool-working-directory` 时禁用该工具，保留 `working-directory` 和 `working-directory-context`。提权操作必须提供绝对路径（`file_path` / `workdir`）。只读任务拒绝所有提权；允许修改的任务在 `write`、`edit`、`bash`（Windows 为 `pwsh`，尚未实机验收）请求工作区写入权限时，于原会话或桌面端逐次批准或拒绝。新版 `bash` 可省略 `description`，提供时必须为非空字符串，`pwsh` 仍要求提供。每次授权仅生效一次，不支持完全访问或自动批准。
  - **会话隔离与保护**：两条通道使用相互独立的原生会话存储，首期不支持跨通道直接续接（切换开关后请恢复原开关续接，或新建会话 / 使用 `task_handoff`）。若已批准工具在异常中断或取消超时后无法确认停止，任务标记为 `Interrupted`（`deepseek_stop_unconfirmed`）并保留目录写保护直至清理记录。
  - **其他约束**：上下文整理任务始终使用只读 `headless` 通道；`output_schema` 在两条通道下均不支持。官方沙箱仅约束文件操作，不限制命令网络访问；原生 `headless` 支持 `--add-dir`（额外可写目录），Pivor 尚未开放；原生 Auto review 为默认关闭的实验插件，获准操作以完全访问权限执行且无文件沙箱保护，Pivor 尚未接入。

#### ZCode (`zcode`)
- **认证**：官方独立 `zcode` CLI 在终端完成认证。使用 `ZCode.app` 内置入口时，可在 **本机 CLI → ZCode → ZCode 内置入口授权** 优先复用本机已有授权，或在浏览器选择 BigModel（国内版）/ Z.AI（国际版）。退出会清除 ZCode 桌面应用与独立 CLI 共享的本机编程套餐授权和密钥。
- **模型与推理强度**：新会话可在 **模型与推理强度** 中选择 `GLM-5.4`、`GLM-5.3`、`GLM-5.3-Flash` 与 `low`、`high`、`max`（使用已登录个人编程套餐，留空沿用 CLI 设置）；续接时沿用原生会话的模型和档位。

#### Claude Code (`claude`) & Hermes (`hermes`)
- **Claude Code**：命令行与桌面 Code 模式共用 `~/.claude.json` 中的 MCP 配置。
- **Hermes**：默认关闭，启用后使用允许修改模式；由于常驻网关特性，取消运行中任务后若网关状态未确认，请先在 Hermes 内确认任务已停止再续接。

</details>

---

## 协作与交接

### 具名 Agent 预设
点名 Agent 时，主客户端通过 `agent_list` 选取可用的 `agent_id`。未要求覆盖时省略 `model` 和 `reasoning_effort`，直接应用预设；列表以 `has_instructions` 表示是否配置角色指令，不可用时报告 `unavailable_reason`。续接仅用 `task_id` 选择目标；若原 Agent 停用、删除或改绑其他 CLI，Pivor 会按原 CLI 当前配置续接原生会话，并在返回中附带 `agent_fallback_reason`。

### 交接上下文与上下文整理
- `task_handoff` 默认使用 `history_scope: turn`；选用 `session` 或 `chain` 时，至少开启 `include_prompt`、`include_output`、`include_steps` 中的一项，多跳历史受每次上游交接授权约束。
- 配合来源工作区与 `include_changes: true`，开启 `include_diff_stats: true` 可在出队时采集相对路径与行数变更统计。
- **Agent → 系统内置 Agent → 上下文整理** 默认关闭。启用后，符合条件的已授权历史会交由所选执行端压缩；整理失败或取消时自动回退为原始上下文，等待期间也可点击 **跳过整理，立即执行**。

---

## MCP 工具与 CLI 参考

### MCP 工具一览

| 工具 | 用途 |
| --- | --- |
| `cli_list` | 列出本机 CLI 的启用状态、可用性与能力 |
| `cli_models` | 查询指定 CLI 支持的模型与推理强度（DeepSeek 支持传 `model` 按需补查） |
| `agent_list` | 只读列出已启用的具名 Agent、预设和可用状态 |
| `session_list` | 按工作目录、CLI、可选 `agent_id` 与关键词分页检索会话 |
| `session_get` | 查看会话详情、最新任务 ID、回合摘要与 Agent 身份 |
| `task_start` | 指定 `agent_id` 或 `cli_id` 派发新任务（支持权限、模型、文件引用、Worktree、输出 Schema 与幂等键） |
| `task_resume` | 用最新已结束的 `task_id` 续接原生会话，按能力支持覆盖模型、档位、文件与输出 Schema |
| `task_handoff` | 将最新已结束的任务交给指定 `agent_id` 或 `cli_id` 另开会话，默认只读 |
| `task_status` | 查询任务状态、排队位置与增量执行步骤 |
| `task_wait` | 有界等待任务进展（支持 MCP 进度通知、人工审批表单与后台 `wait_command`） |
| `task_result` | 分页读取任务输出，查看退出信息、原始错误与可识别的失败类别 |
| `task_cancel` | 取消排队或运行中的受管任务 |

同时提供三个原生 MCP Prompt 模板：`code-review`、`second-opinion`、`bug-triage`。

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

## 从源码构建

### 环境要求

- Rust `1.92+`
- Node.js `24`、pnpm `10`
- 对应平台的 [Tauri 2 系统依赖](https://v2.tauri.app/start/prerequisites/)

### 本地开发与测试

```sh
pnpm install --frozen-lockfile
pnpm run dev                  # 启动前端与 Tauri 桌面端

pnpm run service              # 仅启动 Rust 后台（配合 pnpm run web 浏览器预览）
pnpm run web

pnpm build                    # 前端类型检查与生产构建
pnpm test:desktop             # 离线桌面端状态逻辑测试
pnpm test:rust                # 全量 Rust 工作区测试
pnpm bindings                 # 重新生成 TypeScript 契约绑定
```

### 本地打包与安装（macOS）

```sh
pnpm bundle:macos             # 生成 .app 与 DMG（位于 target/release/bundle/）
pnpm install:macos            # 打包并安装到 /Applications/Pivor.app，同时链接 ~/.local/bin/pivor
```

<details>
<summary><strong>贡献者参考：目录结构与本地 HTTP API</strong></summary>

- **Rust 工作区**：`crates/core`（`pivor-core`）、`crates/service`（`pivor-service`，平台适配位于 `crates/service/src/adapters/`）、`crates/client`（`pivor-client`）、`crates/cli`（`pivor-cli`）。
- **桌面端结构**：[页面目录](apps/desktop/src/pages)（仪表盘、任务记录、拓扑、Agent、本机 CLI、全局设置）、[通用控件](apps/desktop/src/ui/components)、[样式预设](apps/desktop/src/ui/presenters)、[跨页面组件](apps/desktop/src/components) 与 [导航类型](apps/desktop/src/navigation.ts)。
- **本地 HTTP API**：具名 Agent 兼容版本为 `5`（版本 `4` 仅保留状态查询及经确认的切换与停服）。`GET /api/v1/clis` 列出入口及能力；`POST /api/v1/clis/{login,account,logout}` 仅供 `ZCode.app` 内置入口管理账号（见 [manager/login.rs](crates/service/src/manager/login.rs)），不支持的 CLI 返回 `unsupported_capability`。

</details>

---

## 相关文档与许可证

- [更新日志](CHANGELOG.md)
- [安全政策与漏洞上报](SECURITY.md)
- [第三方组件与品牌标识声明](THIRD_PARTY_NOTICES.md)

Pivor 由 [CatBuli](https://github.com/catbuli) 创建，原创代码采用 [Apache License 2.0](LICENSE) 开源协议，署名信息见 [NOTICE](NOTICE)。各执行端品牌名称及标识归各自权利人所有。
