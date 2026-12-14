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

- **统一 MCP 入口**支持 stdio 与 Streamable HTTP，提供 11 个工具和 3 个协作 Prompt 模板。
- **跨 Agent 交接**让另一个 CLI 在同一份代码上独立复核或继续工作。新会话默认只读，保留来源，按需分享上一轮的指令、输出和改动路径。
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
| 适配 CLI 版本 | `0.177.4` | `1.5.30` | `2.1.311` | `0.18.3` | `0.2.2-rc.5` | `v0.23.6` |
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
| 输出 Schema 约束 | ✅ | ✅ 仅普通模式 | ✅ | ❔ | ❔ | ❔ |
| 可确认运行中任务已取消 | ✅ | ✅ | ✅ | ✅ | ✅ | ❌ |
| 人工审批 | ✅ | ✅ | 🚧 | 🚧 | 🚧 | 🚧 |
| 自动审查 | 🚧 | 🚧 | 🚧 | ❔ | 🚧 | ❔ |
| 命令网络控制 | ✅ | 🚧 | 🚧 | ❔ | ❔ | ❔ |
| 额外可写目录 | ✅ | 🚧 | 🚧 | ❔ | ❔ | ❔ |

### 人工审批

在「本机 CLI」里选中**执行任务的 CLI**，开启「人工审批」并保存。默认关闭。开关对新回合生效，续接时重新读取设置。只有「允许修改」的回合会转交审批，只读回合会直接拒绝需要授权的操作。

- Codex 使用 App Server，Antigravity 使用 ACP。执行端的原生策略决定何时询问。Pivor 转交可识别的命令或文件修改请求，审批仅对本次操作有效，不授予额外目录、网络访问或长期权限。
- Codex 可同时使用审批和 `output_schema`。Antigravity 的普通模式支持 `--json-schema`。开启审批后使用 ACP，当前未验证到原生输出约束，带 Schema 的请求会在派发前被拒绝。其只读回合使用规划模式。
- 在发起任务的 MCP 连接上调用 `task_wait`，支持表单的客户端可以在原会话里选择 `approve_once` 或 `deny`。交互回合省略 `wait_command`。同一连接对每项请求只发一次表单。表单报错时，用原 `task_id` 再等待一次，无需重新派发。
- 如果看到 `waiting_input`，请在 Pivor 首页「需要处理」或任务详情中决定。无表单能力、已换连接或使用无状态 HTTP MCP 时也在这里处理。原会话和桌面共用一份请求，最先提交的有效决定生效。
- 拒绝只针对当前操作。任务可能继续，最终结果请看 `task_result`。等待期间保留并发名额与目录保护。每个请求限时 120 秒，任务无活动超时仍生效。超时会停止任务，已经完成的改动会保留。
- 调用方实测中，Codex CLI 能回传原生表单。Antigravity CLI 通过 ACP 调用时，首次等待可能报表单解析错误，原任务仍可在桌面审批。各桌面宿主的显示和回传能力需单独验证。

### 无响应提醒与自动终止

在「设置 → 任务与存储 → 任务调度」中可分别调整或关闭两项功能。默认连续 5 分钟无输出时，Pivor 在应用内提醒一次，点击「查看任务」可打开对应回合。等待审批期间暂停提醒。连续 30 分钟无输出时，后台自动停止任务。Unix 会先给进程组最多 3 秒保存会话，再强制清理仍未退出的进程。

新输出会重置计时。保存设置后，后续提交的回合使用新值。单次派发、续接或交接可用 `timeout_secs` 覆盖自动终止时间，范围为 1–86400 秒。若覆盖值不大于提醒时间，该回合跳过提醒。

### MCP 客户端接入

在这些客户端中调用 Pivor，可将任务派发给上表中的任意可用 CLI。

升级后请重新加载 MCP 连接。如果新版本无法核实原服务或不支持其停服协议，请等任务结束，在原终端停止服务或使用与原服务匹配的 `pivor stop`。

默认 stdio 接入无需手动填写令牌。自行接入 HTTP `/mcp` 时，请使用本机 `runtime.json` 的 `mcp_token` 作为 Bearer 令牌。管理接口 `/api/v1` 使用独立的 `token`，请勿将它提供给 MCP 客户端。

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

- **桌面端（含内置 CLI）**：下载 `Pivor_<version>_aarch64.dmg`，打开并将 `Pivor.app` 拖入「应用程序」。
- **仅 CLI**：下载 `pivor-aarch64-apple-darwin.tar.gz`，解压后放入 `PATH` 目录。

> 在下载目录运行 `shasum -a 256 <文件名>`，将结果与同一版本 `SHA256SUMS.txt` 中对应文件的校验值比对。当前默认构建使用 ad-hoc 签名，首次打开若被 macOS 拦截，请在「系统设置 → 隐私与安全性」点击「仍要打开」。

### 2. 接入你的 MCP 客户端

先安装要执行任务的 Agent CLI，按其要求登录或配置 API Key，确认能在终端中独立运行。

打开 Pivor，在侧栏的 **「本机 CLI」** 下选择你平时用来聊天的客户端，在 **「MCP 接入」** 中点击 **「安装 MCP」**。

桌面端和 CLI 默认共用设置、任务历史和审批。每个数据目录只运行一个后台。`pivor paths` 可以查看当前目录。要使用独立环境，可设置 `PIVOR_DATA_DIR`，或为 CLI 指定 `--data-dir <目录>`。已经安装的 MCP 配置会继续使用安装时的目录。

- 启动桌面或运行 `pivor serve` 时，已有同版本后台会提示来源并复用。第二次执行 `serve` 会返回，不占用另一个终端。版本不同时，两端都先显示版本、来源和受影响的任务。确认切换会取消列出的活动任务并从当前端启动新版本。取消或在非交互环境中执行时，原服务保持运行。桌面可在设置的「服务与连接」中重新发起切换。
- 打开桌面应用时，没有后台就启动内置版本。关窗会隐藏到托盘。退出最后一个桌面应用后，桌面管理的后台会等已接收的任务结束再停止。
- 只用 CLI 时，先在一个终端运行 `pivor serve`，保持该终端打开，另开终端执行下面的接入命令。用 `pivor stop` 在空闲时停止，或在原终端按 `Ctrl+C` 停服并取消活动任务。桌面端退出或更新都不会停止 CLI 启动的服务。

如果只安装了桌面应用，以下命令中的 `pivor` 可替换为 `/Applications/Pivor.app/Contents/MacOS/pivor`。

```sh
pivor connect --scan              # 只读扫描本机支持的客户端
pivor connect                     # 交互选择并安装
pivor connect --client codex      # 为指定客户端安装（codex / antigravity / claude / zcode / deepseek / hermes）
pivor connect --client codex --check
```

安装完成后，在目标客户端中**重新加载 MCP 或新建聊天**即可生效。

一键安装和桌面手动配置使用运行中后台的 `pivor` 绝对路径和数据目录。切换服务不会改写已有配置。只要原程序仍可运行且协议兼容，`pivor mcp` 会通过同一目录的 `runtime.json` 找到新后台。扫描发现仅程序路径不同时，会列出两条路径供核对。原程序已删除或不兼容时，可在桌面确认替换，或核对 `pivor connect --scan` 后运行 `pivor connect --client codex --replace`，再重新加载 MCP。

#### 核对执行入口和接入位置

只需给发起委派的客户端安装 MCP。执行任务的 CLI 可以单独使用。仅找到客户端配置时，仍可在侧栏管理接入。

在「执行配置」中点击「更改」，Pivor 会先按查找顺序列出路径、发现方式和已识别的内置应用，再逐条显示版本。每条路径只显示一次。已完成检查的路径可以先选用，无需等待其他版本返回。「默认」标记优先级最高的路径，勾选表示当前选择。

- 默认依次查找登录 Shell 的 PATH、后台 PATH、常用目录和已知桌面入口，使用首个匹配项。查找顺序变化时，默认路径可能改变。首项启动失败会提示手动选择。
- 选中任一路径，点击「固定此路径」再「保存配置」。重新扫描会更新列表，保留固定路径。路径失效时需手动更换。点击「恢复默认」并保存可重新按优先级选择。
- 「自定义路径」支持绝对路径和命令名。确认时只校验输入的路径或命令名的首个匹配项，并固定解析出的绝对路径。已有自定义命令名在重新选择前仍按名称查找。

Pivor 运行 `--version` 时显示「正在检查版本…」。每条路径最多等 30 秒，成功后显示识别到的版本号，报错时显示原因，超时则显示「版本检查超时（30 秒）」。超时不会切换路径，仍可选择、保存和尝试运行任务。切换入口不会迁移 MCP、技能、账号或历史会话。

展开「检查清单与连接诊断」可查看运行配置目录和接入文件。若只有登录 Shell 设置了 `CODEX_HOME` 或 `DSH_HOME`，任务使用该目录，MCP 仍写入原默认位置。目录不同或客户端的自定义目录无法核实时，请核对完整路径后再安装。命令行脚本需使用本次扫描返回的完整 `config_path`。

```sh
pivor connect --scan
pivor connect --client codex --confirm-config "/Users/demo/.codex/config.toml"
```

`--confirm-config` 只确认扫描结果，不能指定新位置。替换同名冲突还需 `--replace`。要更改接入位置，请先取消，等任务结束后用对应环境变量启动后台并重新扫描。这也可能改变任务的运行目录。重新扫描只刷新登录 Shell 环境。也可在目标客户端手动配置 `pivor mcp`。

### 3. 在原客户端中直接委派任务

首次使用可以先在聊天中发起只读审查。要修改文件，请在 Pivor 的 **「本机 CLI」** 下选择执行任务的 CLI，将 **「任务权限」** 设为 **「允许修改」**，然后点击 **「保存配置」**。

- `用 Codex 只读审查当前目录的改动，列出潜在边界问题`
- `派发一个独立任务给 Antigravity，排查 src/ 中的这个报错并在独立 worktree 中修复`
- `找回刚才那个 Codex 会话，继续补充单元测试`
- `让 Claude Code 在刚才 Codex 的 Worktree 里只读复核改动，别转发 Codex 的回答`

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
| `task_handoff` | 把最新已结束的任务交给指定 CLI，另开会话并记录来源 |
| `task_status` | 查询任务状态、排队位置与增量执行步骤 |
| `task_wait` | 有界等待任务进展（支持 MCP 进度通知与后台 `wait_command`） |
| `task_result` | 分页读取任务输出，查看退出信息、原始错误和可识别的失败类别 |
| `task_cancel` | 取消排队或运行中的受管任务 |

同时提供 `code-review`、`second-opinion`、`bug-triage` 三个原生 MCP Prompt 模板。

### 每轮权限与精简返回

任务详情显示本轮生效的 `permission`。元信息记录来源、当时配置、原生模式和执行位置。权限在入队时确定，代表 Pivor 选择的执行策略。旧记录缺少的内容显示为「未记录」。普通续接省略权限时使用该 CLI 当前配置，并沿用原执行目录。继续只读审查时，每轮都传 `"permission": "read_only"`。

所有 `task_*` 工具支持可选的 `"response_mode": "compact"`。省略或传 `"full"` 保留完整任务记录。每次调用可以单独选择，切换格式不会改变幂等键的含义。

- 精简派发回执提供任务 ID、权限和 Worktree 状态。精简 `wait_command` 只输出 `{"ready":true}`，再用原任务 ID 调用 `task_result` 确认结果。
- `task_wait` 返回状态与下一步。`task_status` 只带步骤摘要，将 `next_after_sequence` 作为下次的 `after_sequence`。`has_more` 表示还有摘要，`events_gap` 表示部分早期事件已被淘汰。
- `task_result` 精简模式默认每页 8 KiB，完整模式默认 64 KiB。按 `output_next_offset` 续读，直到该字段消失。精简结果的 `output_incomplete` 为 `true` 表示已知有缺失，`false` 表示未发现缺失，`null` 表示无法确认。需要原始事件时切回完整模式。

### 输出 Schema 校验

支持原生输出约束的 CLI 可在新建、续接或交接时按回合传入 `output_schema`。Schema 须为序列化后不超过 64 KiB 的非空 JSON 对象。Pivor 在入队前验证它，支持文档内引用，禁用外部资源加载。

任务结束后，Pivor 对捕获的完整最终答案做 JSON 和 Schema 校验。桌面任务详情和两种 `task_result` 返回格式均显示独立的 `validation.status`，执行状态和原文照常保留。状态为 `valid`（通过）、`invalid`（JSON 无效或违反约束）、`missing`（缺少最终答案）或 `truncated`（输出捕获不完整）。`invalid` 附带简短的 JSON Pointer `path` 和 `reason`，空路径表示根节点。

### 把实现交给另一个 Agent 复核

主 Agent 用 `session_get` 确认来源会话的最新一轮已结束，将 `latest_task_id` 填入 `source_task_id`。可直接调用 `task_handoff`，也可将下面的参数保存为 `handoff.json` 并执行 `pivor handoff handoff.json`。

```json
{
  "source_task_id": "<最新任务 ID>",
  "cli_id": "claude",
  "prompt": "独立复核当前改动，列出可能的回归和缺少的测试。",
  "include_changes": true
}
```

- 默认沿用来源的实际工作目录，包括尚未清理的 Worktree。交接不会新建 Worktree，即使允许修改且开启了自动创建。只有创建它的会话可以清理，且需等待所有共用任务结束。若明确要在原始目录工作，请传 `"workspace": "original"` 并省略 `include_changes`。
- 目标 CLI 可读取工作区文件，也可能将内容发送给其模型服务商。主 Agent 只应转发用户授权的内容。三个共享开关默认关闭，仅对首轮生效。Pivor 不会自动转发完整对话或原生会话 ID。
- `include_prompt` 最多附上该轮 4 KiB 指令，`include_output` 最多附上 8 KiB 输出。分享指令或输出时会一并附上来源回合的结束状态。
- `include_changes` 要求 Git 仓库至少有一次提交。它提供执行时的 Git 基线及当前任务目录内最多 32 条变更路径（合计 8 KiB），可能包含其他人的改动。普通目录与当前 HEAD 比较，受管 Worktree 与它和主工作区的共同祖先比较。清单不含文件内容。
- 交接会话每轮默认只读。若用户授权修改且目标 CLI 设置允许，每个写回合都要显式传 `"permission": "allow_edits"`。Hermes 不支持只读。
- 用返回的新任务 `id` 等待和取结果。交接无需来源的原生会话 ID。要让原 Agent 按复核意见修改，请用原会话的最新任务 ID 调用 `task_resume`，在新指令里写明已确认的意见。Pivor 不自动转派失败的任务。
- 在桌面端的「任务记录」里，点击「由 … 交接」可以查看当时的来源回合。点击「返回交接任务」可逐级返回。

### 常用 CLI 命令

```sh
pivor serve                                           # 在当前终端运行后台
pivor paths                                           # 查看数据目录、可执行文件和兼容版本
pivor doctor                                          # 检查后台连接与各 CLI 状态
pivor mcp-check                                       # 检查 stdio MCP 协议和 CLI 列表
pivor mcp-check --cwd /abs/path                       # 另派发一个只读 Codex 测试任务
pivor sessions --cwd /abs/path --agent codex          # 检索历史会话
pivor session <会话ID> --limit 20                     # 查看会话回合摘要
pivor update                                          # 检查新版本（默认检查本仓库 Releases）
pivor stop                                            # 后台空闲时停止
pivor stop --cancel-active                            # 取消当前后台的活动任务并停止
```

`mcp-check` 默认只检查协议和 `cli_list`，最多等待 25 秒。指定 `--cwd` 后总时限为 120 秒，并会在原目录派发一个只读 Codex 任务。只有任务成功且完整答案去掉首尾空白后恰好为 `PIVOR_READY`，自检才通过。等待超时会结束自检命令，已派发任务仍由后台管理。自检结果仅供本机诊断，真实接入记录来自客户端自身的连接。

如需手动配置 stdio MCP 客户端，将 `command` 设为 `pivor` 的绝对路径，`args` 设为 `["mcp"]`。`pivor mcp`、`connect`、`doctor` 和 `mcp-check` 只连接已有服务。如果后台未运行，先打开桌面应用或运行 `pivor serve`，再重新连接。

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

`pnpm run dev` 并行启动 Vite 和编译 CLI，编译完成后启动 Tauri。开发桌面与安装版使用相同的服务管理规则。前端支持热更新。仅用浏览器预览时，分别运行 `pnpm run service` 和 `pnpm run web`。

已运行的服务保留原来的代码。修改后端后，运行 `cargo build --locked -p pivor-cli`，再从桌面服务页重启桌面管理的后台。CLI 管理的后台请在原终端停止后重新运行 `pnpm run service`。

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
