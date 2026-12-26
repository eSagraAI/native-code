<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/branding/native-code-wordmark-inverse.svg">
    <img src="assets/branding/native-code-wordmark.svg" alt="Native Code" width="380">
  </picture>
</p>

<div align="center">
  <a href="https://cdn.jsdelivr.net/gh/eSagraAI/native-code@main/assets/video/native-code-launch.mp4">
    <img src="assets/video/native-code-launch-poster.jpg" alt="Native Code 发布影片（43 秒）" width="800">
  </a>
  <br>
  <a href="https://cdn.jsdelivr.net/gh/eSagraAI/native-code@main/assets/video/native-code-launch.mp4"><strong>▶ 观看发布影片（43 秒）</strong></a>
</div>

[Español](README.md) · [English](README.en.md) · [Português (Brasil)](README.pt-BR.md) · **简体中文**

# Native Code

**Native Code** 是一个完全原生的智能体开发环境（ADE，_Agent Development
Environment_）：界面由 **GPUI** 绘制，全部逻辑都位于
**Rust** 中。运行时没有 webview、React、Tauri，
也没有 Node.js。自 0.2.0 起，它是一个**以 Bots 为核心**的 ADE：
具有身份、历史和记忆的常驻智能体是主角，并内置邮件客户端和
加密 vault——你需要的一切都在一个原生应用中。

Native Code 以 Monocode 的原生引擎（Rust + GPUI）为独立基础，
并在其自己的仓库中演进。Web 应用、Tauri
shell 以及尚未适配的遗留组件（移动应用和远程主机）**不**
属于这个公开仓库；它们将在 F4 阶段处理。来源
与许可证义务记录在
[`docs/ATTRIBUTION.md`](docs/ATTRIBUTION.md)。

> **状态与目标平台**
>
> **当前目标是 Windows 10/11 x64**；macOS 和 Linux 保留为
> 应用就绪后的**未来移植目标**。内部品牌重塑（F0）
> 已经完成：crates `native-code-*`、二进制文件 `native-code`、app id
> `ai.esagra.nativecode`、路径 `ai.esagra.nativecode/native-code.db` 以及
> 「Native Code」文本。视觉标识（F1）为自有设计：图标 `N_`、标志、
> 默认石墨蓝主题，以及记录在
> [`docs/BRANDING.md`](docs/BRANDING.md) 中的 Windows 资源。编辑器和设置的 JS bundles
> 通过 `npm run editor:build` 从
> [`scripts/editor-tools`](scripts/editor-tools/README.md) 确定性地重新生成（F2）。GPUI fork
> 已固定到 upstream，其补丁从
> [`scripts/gpui-fork`](docs/GPUI_FORK.md) 物化（F3）。F4 的待处理组件
> 保留
> [`docs/adr/0007-nomenclatura-y-datos-native-code.md`](docs/adr/0007-nomenclatura-y-datos-native-code.md) 的 allowlist。
> 实际的验证状态请查阅 [`docs/LIMITATIONS.md`](docs/LIMITATIONS.md) 和
> [`docs/VERIFICATION.md`](docs/VERIFICATION.md)，其中记录了
> 真实情况。

## 目录

- [功能概览](#功能概览)
- [环境要求](#环境要求)
- [快速开始](#快速开始)
- [命令](#命令)
- [基本用法](#基本用法)
- [智能体提供商](#智能体提供商)
- [数据与配置](#数据与配置)
- [仓库结构](#仓库结构)
- [工作流程与本地 CI](#工作流程与本地-ci)
- [文档](#文档)
- [品牌与标识](#品牌与标识)
- [归属与许可证](#归属与许可证)

## 功能概览

- **标签页与面板会话**：每个标签页都是与一个智能体的对话；
  你可以拆分工作区，同时查看多个会话。
- **12 个智能体提供商**：Claude Code、Codex、Cursor、Grok Build、
  OpenCode、Antigravity、Pi、omp、fx、Hermes Agent、Devin 和 Mistral Vibe。Native
  Code 复用已安装的 CLI 及其已登录会话；它不销售 tokens，也不
  要求自有密钥。
- **项目、Git 与 worktrees**：按项目组织的对话、文件
  树、带高亮和 diffs 的编辑器、Git 更改、commits，以及用于
  并行任务的 worktrees。
- **集成终端**和文件搜索器。
- **Markdown、Mermaid 与交互式可视化**：`mermaid` 图表
  在 Rust 中渲染，智能体可以在对话中发布交互式可视化（原生 GenUI：charts、
  可排序表格、控件、图表、3D 场景）。
- **Computer Use (Windows) 与按线程和 Bot 配置能力的**
  **集成浏览器**：基于 Cua Driver 0.81.1 (MIT) 的原生 Computer Use，默认采用非侵入式
  background 模式，settings 提供状态/doctor/已验证安装，
  通过 MCP/CLI 使用 `computer_*` tools、实时 stream 的 PiP，以及
  按线程和按 Bot 的 `Inherit/On/Off` 控制；集成浏览器共享相同的
  能力模型和界面（hub/标签页与 Bot 面板）。见
  [`docs/COMPUTER_USE.md`](docs/COMPUTER_USE.md) 和
  [`docs/BROWSER.md`](docs/BROWSER.md)。
- **Bots 为主角**：具有自身身份、跨项目工作的常驻智能体。
  它们的聊天是一等对话，重启后保留完整历史，具有可编辑的
  个人资料（名称、角色、项目、模型和 harness）、带 FTS5 索引的
  持久记忆、带状态的动画头像（Idle、Thinking、Working、Waiting、
  Blocked 和 Done）、计划习惯和后台委派。见
  [`docs/BOTS.md`](docs/BOTS.md)。
- **原生邮件**：用 Rust 编写的真正 IMAP/SMTP 客户端，不依赖 MCP
  或连接器：多账户 TLS、本地 SQLite 缓存、净化的 HTML 阅读，
  以及供 Bots 读取和起草邮件的 tools，未经你明确确认绝不发送。
  凭据保存在 vault 中。见 [`docs/EMAIL.md`](docs/EMAIL.md)。
- **内置加密 vault**：秘密以 AES-256-GCM 静态加密，主密钥由
  Windows DPAPI 或 passphrase 保护。智能体经你明确批准可以使用
  秘密，而永远看不到其值。见 [`docs/VAULT.md`](docs/VAULT.md)。
- **Marketplace 与 Composio**：侧栏中有 34 个应用的目录；Composio 密钥
  存放在 Vault 中，每个应用可选择路线（Auto、Direct MCP 或 Composio）。
  通过 Composio 使用 Gmail 已端到端可用。
- **本地用量与成本**：逐轮记录 token 与预估成本的账本、支持今天/7 天/
  30 天范围并可按模型、智能体、日期和 harness 拆分的仪表盘，以及重新
  设计的配额弹窗。全部本地运行，无遥测。
- **Dot 风格新外观**：平面化界面、Bots 侧栏带搜索、筛选、置顶 Bot 的
  hero 卡片和密集行，聊天带极简顶栏、逐轮 meta 行、NEW 分隔线和胶囊
  输入框。Bloub 头像是活的：会呼吸、眨眼、跟随光标，并尊重
  `reduce-motion`。
- **Bots 更有序，项目一目了然**：持久化的置顶 Bots 和可折叠分类、
  一级入口 **Projects & threads**（带搜索、筛选和按项目的卡片），
  以及带状态、时长和直达入口的已启动线程实时卡片。
- **打磨与性能**：三步首次启动引导、全应用可操作的空状态、模态框和
  浮层中一致的焦点与键盘处理，以及在侧栏、Markdown、transcript 和
  存储查询上用前后对比探针测量的性能重构。
- **MCP、skills 与指令控制层**：Native Code 维护自己的 MCP 服务器
  注册表（stdio/HTTP，密钥仅以 `vault:` 引用形式存在），并按轮次注入
  Claude Code、Codex、OpenCode、Pi、omp 和 ACP，不写入任何 CLI 的
  配置；skills 与指令在库、项目和 harness 之间统一去重。Settings →
  MCP 重新设计：干净的行、每个服务器的健康状态与延迟、分组的 CLI
  发现。
- **托管 CLI 与自定义引擎**：Claude Code、Codex、OpenCode、Pi 和 omp
  可下载固定版本并经 SHA-256 校验，不触碰你的 PATH；还可无需改代码
  添加任意 ACP 或 OpenAI 兼容引擎，带 Ollama 与 LM Studio 本地检测，
  密钥仅以 vault 引用形式存在。
- **完整连接器、配额回退与无头 CLI**：整个 Composio 目录本地缓存，
  可在 Marketplace 中搜索，每个应用支持多个账户；模型配额耗尽时，
  本轮会用你选定的备用 harness 和模型重试一次（自动化新增
  `onLimit` 策略）；新的无头 CLI（`run`、`wait`、`status`、`stop`、
  `export`、`automations run`）让脚本和其他智能体以稳定的 JSON
  输出驱动 Native Code。
- **安装程序与自动更新**：按用户安装的 NSIS 安装程序，无需
  管理员权限；通过签名 feed（Ed25519/Minisign）自动更新，
  安装前验证哈希和签名。见 [`docs/RELEASES.md`](docs/RELEASES.md)。
- **Inbox、笔记、自动化与远程连接**：SSH 客户端位于
  引擎中，但遗留远程主机不包含在此仓库中，
  连接尚不可用；见
  [`docs/REMOTE_ACCESS.md`](docs/REMOTE_ACCESS.md) 和 F4 阶段。
- **移动链接**：协议和 TLS 传输位于
  `crates/mobile-link`；Expo/React Native 应用不包含在此
  仓库中，直到在 F4 中适配并验证。

详细架构见 [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md)。

- **Rooms 与社交聊天**：最多 8 个 Bot 的房间，可选领导者、共享指令，
  用 `@` 提及把消息路由给你点名的 Bot，并有防循环保护；聊天内新增
  反应、置顶消息、导出 Markdown/JSON，以及从任意消息分叉对话。
- **版本化 Bot 记忆与线程笔记**：每次记忆写入都会留下带快照的不可变
  修订、带 diff 的历史和需确认的 revert；每个线程还可携带自己的
  笔记，在运行或恢复时作为上下文随行。
- **连接应用触发器与原生图像**：自动化可通过 Composio 被应用事件
  唤醒（新邮件、issue、付款），带去重且 payload 按不可信数据处理，
  仅在 `app_event` 自动化激活且应用打开时轮询；智能体和 Bot 可用
  原生工具生成和编辑图像（OpenAI、OpenRouter、Gemini），密钥仅以
  `vault:` 引用形式存在。
- **「Needs you」收件箱与每个 Bot 的多线程**：所有等你回复的事项——
  批准、问题、Vault 请求和 Bot 卡片——都集中在一处，无需打开每个
  聊天即可回复；智能体默认不能授予权限或处理自己的请求，密钥只能
  由你本人输入。每个 Bot 还可以在文件夹中拥有多个对话线程，各自
  独立会话。
- **会聊天、主动的 Bot**：实时进度笔记、当前步骤活动卡、每个 Bot
  的主动性策略（带静默时段和笔记上限），以及带 Bot 当前名称和头像
  的 Windows toast 通知。
- **预算、加密备份与安全日志**：全局和按 Bot 的支出上限，达到阈值
  警告、100% 自动暂停；AES-256-GCM 加密的 `.ncbak` 备份包含线程、
  Bot、记忆、技能和设置，恢复带 rollback；sandbox API key 存入加密
  Vault；持久诊断日志在写入磁盘前先脱敏密钥。
- **状态语言与实测性能**：全应用统一的视觉词汇
  （Running/Waiting/Needs you/Failed…）和高级进程卡片；10,000 行
  线程滚动从每帧 6.41 ms 降到 1.92 ms，窗口 CPU 下降 66%。

- **每个 Bot 的桌面**：每个 Bot 自行选择工作位置——Automatic、Docker
  中的私有或共享 Linux 桌面、本机、云 sandbox、仅浏览器或无——镜像按
  digest 和 SHA-256 固定，带 CPU/内存限制和空闲停止，不点 Download
  就不会下载任何东西。Bot 不再因为 Computer Use 开启就使用本机：
  每个 Bot 需要自己的权限，无人值守的回合还需要单独授权。

## 环境要求

| 工具 | 版本 | 说明 |
| --- | --- | --- |
| **Node.js** | 22+（推荐 24） | 仅用于开发、打包和检查脚本。根目录**不需要** `npm install`：它没有 npm 依赖。 |
| **Rust** | 较新的 Stable（`rustup`） | 编译和运行应用必不可少。需要 `cargo`、`rustc`、`rustfmt` 和 `clippy`。如果 `cargo` 位于 `%USERPROFILE%\.cargo\bin` 但不在 `PATH` 中，脚本会检测到它；手动使用时请将其加入 `PATH`。 |
| **至少一个智能体** | — | 安装并登录一个受支持的 CLI（见 [`docs/PROVIDERS.md`](docs/PROVIDERS.md)）。 |

各操作系统的依赖（详情见 [`docs/INSTALL.md`](docs/INSTALL.md)）：

- **Windows 10/11 x64（当前目标）**：Rust 的 MSVC toolchain 和 Visual
  Studio Build Tools，包含「使用 C++ 的桌面开发」工作负载
  （用于图标的链接器 `link.exe` 和资源编译器 `rc.exe`）。
- **macOS 和 Linux（未来移植目标）**：代码和脚本予以保留，
  但在应用就绪之前，它们不是工作或验证目标。
  遗留说明（Xcode、X11/Wayland/D-Bus 库等）
  作为参考保留在 [`docs/INSTALL.md`](docs/INSTALL.md) 中。

## 快速开始

**Windows 10/11 x64**：从
[GitHub Releases](https://github.com/eSagraAI/native-code/releases/latest)
下载安装程序（`NativeCode_0.2.0_x64-setup.exe`，按用户安装的 NSIS，
无需管理员权限）。应用通过签名 feed 自动更新。安装程序尚未做
Authenticode 签名，因此 Windows 可能会显示 SmartScreen 警告。

你也可以从仓库根目录自行编译：

```bash
# 以 native-dev 配置编译、打包（在 macOS 上）并使用隔离的开发
# 数据库打开应用。输入 "r" + Enter 可重新构建并重启。
npm run dev

# 以 release 编译。在 macOS 上生成 "Native Code.app"；不打开应用。
npm run build

# Node.js 脚本测试（不需要 Rust；需要 cargo 或
# rustc 的测试在未安装时标记为跳过）。
npm test
```

在开发中打开指定项目：

```bash
npm run dev -- --cwd /项目路径
```

> **数据分离**：开发使用 `Native Code Development/native-code.db`；
> release 使用 `ai.esagra.nativecode/native-code.db`。Native Code 不会自动读取或
> 修改 Monocode 的数据：如果你想打开遗留数据库，
> 请显式使用 `--legacy-data` 或 `--legacy-db 路径`。更多
> 详情见 [数据与配置](#数据与配置)。

## 命令

| 命令 | 作用 |
| --- | --- |
| `npm run dev` | 以 `native-dev` 配置编译二进制文件，在 macOS 上打包，并以开发数据运行。接受 `--` 之后的参数（`--cwd 路径`、`--fixture`、`--chat-fixture`、`--visual-fixture`、`--native-code-data`…）。 |
| `npm run build` | 以 `release` 配置编译；在 macOS 上构建带本地 ad-hoc 签名的 `.app` bundle。不启动应用。 |
| `npm test` | 使用 `node --test` 运行脚本测试（`scripts/*.test.mjs`）。 |
| `npm run branding` | 从 `assets/branding/` 的 SVG 重新生成 `icon.png`、`icon.ico`、`icon.icns`、菜单栏模板和嵌入图标（需要 Edge/Chrome）。 |
| `npm run editor:build` | 从 `scripts/editor-tools` 重新生成 `native-editor.js`、`native-format.js`、`editor-palettes.json`、`settings-arcade.js` 和 `native-editor.LICENSE.txt`（需要先执行一次 `npm ci --prefix scripts/editor-tools`）。 |
| `npm run editor:check` | 无需 npm 依赖即可检查编辑器源文件和版本化的 bundles 是否与 `sources.lock.json` 一致，以及许可证是否存在。`npm run check` 已会运行它。 |
| `npm run gpui:check` | 无需网络即可验证 `vendor/gpui-pre*` 和补丁是否与 `scripts/gpui-fork/local.lock.json` 一致；已集成到 `npm run check`。 |
| `npm run gpui:sync` | GPUI fork 物化器（`node scripts/gpui-fork/sync.mjs verify` 会重新构建并与 vendor 比较；见 [`docs/GPUI_FORK.md`](docs/GPUI_FORK.md)）。 |
| `npm run check` | 完整的本地检查：仓库卫生、编辑器 bundles 和 GPUI fork 的漂移、脚本和 Rust 测试（`cargo fmt`、严格 `clippy`，以及 `native-code-core` 和 `native-code-gpui` 的 tests）。需要 Rust。 |
| `npm run check:fast` | 仓库卫生 + 编辑器 bundles 漂移 + GPUI fork + 脚本测试，无需 Rust。适用于快速迭代或没有 toolchain 的机器。 |
| `npm run check:scripts` | 仅 Node.js 脚本测试。 |
| `npm run check:repo` | 仅卫生检查：必需文件、无 workflows、Rust includes 和 Markdown 链接。 |
| `npm run hooks:install` | 配置 Git 使用 `.githooks/` 中版本化的 hooks（`pre-push`）。 |

打包和性能脚本：

- `node scripts/package-native.mjs <macos|linux|windows> <二进制文件> <输出> [arch]`
  打包已编译的二进制文件（需要 `NATIVE_CODE_VERSION` 为
  `x.y.z-preview.N` 版本）。见 [`docs/INSTALL.md`](docs/INSTALL.md)。
- `scripts/perf/` 包含在 streaming 期间测量 frames 和 CPU 的工具
  （见 [`scripts/perf/README.md`](scripts/perf/README.md)）。

二进制文件（`native-code`）的常用选项：

```text
native-code [--cwd 路径] [--dev-data | --native-code-data | --native-code-db 路径]
            [--legacy-data | --legacy-db 路径]
            [--fixture | --chat-fixture | --visual-fixture]
            [--check-data]
native-code --version
native-code visual docs
native-code visual check --input 文件.js
native-code visual show --input 文件.js --title "标题"
```

- `--dev-data` 打开隔离的开发数据库。
- `--native-code-data` 打开已安装的桌面数据库。
- `--native-code-db 路径` 打开指定数据库。
- `--legacy-data` / `--legacy-db 路径` 显式打开 Monocode 的遗留
  数据库（`com.monocode.desktop/monocode.db`）或指定路径。
- `--check-data` 以只读模式验证并列出数据库，然后退出。
- `--fixture`、`--chat-fixture` 和 `--visual-fixture` 仅在
  使用 `--dev-data` 时**才**添加示例数据。

## 基本用法

1. 安装并登录至少一个智能体 CLI
   （[`docs/PROVIDERS.md`](docs/PROVIDERS.md)）。
2. 打开一个项目文件夹。
3. 选择一个智能体并发送消息。每个标签页都是一个会话；使用
   面板控件拆分空间并并行工作。
4. 未安装的提供商会以禁用状态显示，并附安装提示；
   缺失一个不会阻止其他提供商。

重点命令与功能：

- `/operator`：启用应用的受控访问，使智能体能够
  创建会话、将其移至文件夹、读写笔记或管理
  worktrees。验证和详情位于代码中
  （`crates/native-code-core/src/app_access/`）。
- `/visualize`：在空闲的本地对话中请求交互式可视化
  （见 [`docs/VISUALS.md`](docs/VISUALS.md)）。
- **Bots**：具有按项目持久记忆的聊天、带贡献
  日历的摘要标签页、子智能体、文档，以及可选的 *heartbeat*，用于在
  应用打开时检查活动。
- **Mermaid**：Markdown 中的 `mermaid` 围栏块以原生方式
  预览，带源代码视图和复制功能
  （[`docs/MERMAID.md`](docs/MERMAID.md)）。
- **设置**：提供商（二进制文件路径）、外观、通知、
  连接和应用偏好。

## 智能体提供商

Native Code 编排你已在使用的 CLI，并尊重其身份验证。12 个
提供商的传输表以及安装/登录说明
位于 [`docs/PROVIDERS.md`](docs/PROVIDERS.md)。概要如下：

- 各提供商自有的传输：`stream-json`（Claude Code）、app-server
  （Codex）、HTTP/SSE（OpenCode）、ACP（Cursor、Grok Build、Antigravity、fx、Hermes
  Agent、Devin、Mistral Vibe）和 RPC（Pi、omp）。
- 模型目录、权限、计划模式、提问、压缩、rewind 和
  MCP 由引擎管理（`crates/native-code-core/src/provider/`）。
- 本地 builds 不需要 Native Code 的密钥或服务。

## 数据与配置

**开发**（`npm run dev`、`--dev-data`）在 Windows 上（当前目标）：

| 平台 | 目录 |
| --- | --- |
| Windows | `%LOCALAPPDATA%\Native Code Development\` |
| macOS（未来移植目标） | `~/Library/Application Support/Native Code Development/` |
| Linux（未来移植目标） | `$XDG_DATA_HOME/Native Code Development/` 或 `~/.local/share/Native Code Development/` |

数据库是该目录内的 `native-code.db`。环境变量
`NATIVE_CODE_DATA_DIR` 会覆盖开发目录。

**Release**（以 release 编译的二进制文件；在 macOS 上为 `Native Code.app` bundle）：

- 在用户的应用数据目录内打开 `ai.esagra.nativecode/native-code.db`
  （Windows 上为 `%APPDATA%`；macOS 上为
  `~/Library/Application Support/`；Linux 上为 `$XDG_DATA_HOME` 或
  `~/.local/share`）。
- 在 macOS 上，bundle 在 `Info.plist` 中以 `NativeCodeDataMode` 键
  标明数据模式（`native-code-data` 或 `dev-data`）。

**数据迁移**：F0 采用干净的切换。Native Code 不会读取、移动或
覆盖 `Monocode Development` 或 `com.monocode.desktop/monocode.db`。如需
查阅或复用先前数据，应使用 `--legacy-data` 或 `--legacy-db 路径` 显式打开
遗留数据库；原应用的 Web 偏好
仅在该兼容模式下读取。相关决策及其
allowlist 位于
[`docs/adr/0007-nomenclatura-y-datos-native-code.md`](docs/adr/0007-nomenclatura-y-datos-native-code.md)。

**原生偏好**：与数据库保存在同一位置，位于一个
`*.gpui.sqlite3` 文件中（例如 `native-code.db.gpui.sqlite3`）。原 Web 存储中的
`monocode.*` 键仅在打开遗留数据库时作为兼容项
读取。

**其他路径**：Bots 的会话和状态、笔记、习惯和自动化
位于同一个 SQLite 数据库中；辅助文件（例如
`heartbeat.json` 或 `remote-machines.json`）保存在应用的
数据目录中。

## 仓库结构

```text
.
├── crates/
│   ├── native-code-core/     不依赖 UI 的 Rust 引擎（提供商、SQLite、
│   │                      Git、文件、账户、远程、inbox、编排…）
│   ├── native-code-gpui/     GPUI shell + 根 Cargo workspace（Cargo.toml/lock）
│   └── mobile-link/       移动链接的 TLS/QUIC 传输
├── vendor/
│   ├── gpui-pre/          GPUI 0.3.9（Zed 快照），带本地补丁
│   └── gpui-pre-*/        平台后端（apple、linux、macos、windows）
├── assets/branding/       SVG 标志、ICO/ICNS/PNG 图标和 entitlements
├── crates/native-code-gpui/assets/
│                          图标、调色板、嵌入的 JS bundles 和许可证
├── scripts/               dev/build-native、check*、hooks、打包、perf
│   ├── editor-tools/      用于重新生成编辑器 bundles 的独立 Node 项目（自有 npm ci）
│   └── gpui-fork/         固定的 upstream、补丁和 GPUI fork 物化器
├── docs/                  文档、ADR、指南和第三方许可证
├── .github/               PR 和 issue 模板（无 workflows）
├── .githooks/             可选的 pre-push hook（本地 CI）
├── package.json           根 Node.js 脚本（工具项目有其自己的 package.json）
├── LICENSE / NOTICE       MIT 许可证和第三方声明
└── CHANGELOG.md           变更历史
```

请查阅 [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) 了解每个 crate 的
职责，并查阅 [`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md) 了解工作
流程。

## 工作流程与本地 CI

- `main` 是稳定、已集成的分支。`dev` 是日常开发分支。
- 小改动直接进入 `dev`；大功能使用
  短分支 `feat/<scope>`，通过 PR 集成到 `dev`。
- 集成和稳定化通过使用集成模板
  （`.github/PULL_REQUEST_TEMPLATE/integration.md`）的 PR 从 `dev` 进入 `main`。
- **没有 GitHub Actions**：_Actions_ 已禁用，且不存在
  `.github/workflows/`。全部 CI 都在本地通过 `npm run check` 运行（或
  在没有 Rust 时使用 `npm run check:fast`），并可选择使用 hook
  `npm run hooks:install`。

完整规则、模板和约定位于
[`CONTRIBUTING.md`](CONTRIBUTING.md) 和
[`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md)。

## 文档

| 文档 | 内容 |
| --- | --- |
| [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) | Crates、Cargo workspace、提供商、持久化、打包和技术债。 |
| [`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md) | 环境、命令、分支流程、本地 CI、测试和约定。 |
| [`docs/ROADMAP.md`](docs/ROADMAP.md) | F0–F6 分阶段计划，含范围、验收标准和 PR 策略。 |
| [`docs/VERIFICATION.md`](docs/VERIFICATION.md) | 已验证和待处理事项的如实记录，含最近一次运行的真实结果。 |
| [`docs/PROVIDERS.md`](docs/PROVIDERS.md) | 12 个智能体提供商的安装与访问。 |
| [`docs/BOTS.md`](docs/BOTS.md) | Bots：身份、记忆、习惯、heartbeat 与委派。 |
| [`docs/EMAIL.md`](docs/EMAIL.md) | 原生 IMAP/SMTP 邮件客户端与智能体 tools。 |
| [`docs/VAULT.md`](docs/VAULT.md) | 加密 vault：智能体使用却看不到的秘密。 |
| [`docs/RELEASES.md`](docs/RELEASES.md) | NSIS 安装程序、签名 feed 与自动更新。 |
| [`docs/INSTALL.md`](docs/INSTALL.md) | 按操作系统从源代码编译和安装。 |
| [`docs/TODOS.md`](docs/TODOS.md) | 原生 To-dos：模型、看板、`todos.*` 动作、关联线程、Notes 迁移和截图。 |
| [`docs/ARTIFACTS.md`](docs/ARTIFACTS.md) | 原生 Artifacts：类型、从线程发布、卡片、查看器、版本和限制。 |
| [`docs/BROWSER.md`](docs/BROWSER.md) | 集成浏览器、CDP tools、PiP、批注和安全性。 |
| [`docs/SANDBOXES.md`](docs/SANDBOXES.md) | 云沙盒：提供商、连接、tools、CLI/MCP 和限制。 |
| [`docs/LIMITATIONS.md`](docs/LIMITATIONS.md) | 导入基础的已知限制。 |
| [`docs/REMOTE_ACCESS.md`](docs/REMOTE_ACCESS.md) | SSH/host 连接和移动链接的状态；技术债和 F4 计划。 |
| [`docs/VISUALS.md`](docs/VISUALS.md) | 面向智能体的交互式可视化 API 和解释器限制。 |
| [`docs/MERMAID.md`](docs/MERMAID.md) | Mermaid 图表的原生渲染及其限制。 |
| [`docs/ATTRIBUTION.md`](docs/ATTRIBUTION.md) | 代码来源、保留内容和许可证承诺。 |
| [`docs/adr/`](docs/adr/) | 架构决策记录（ADR 0001–0007）。 |
| [`CONTRIBUTING.md`](CONTRIBUTING.md) | 如何贡献、分支、PRs 和审查。 |
| [`SECURITY.md`](SECURITY.md) | 如何报告漏洞。 |
| [`CHANGELOG.md`](CHANGELOG.md) | 各版本变更。 |
| [`NOTICE`](NOTICE) | 第三方组件和商标声明。 |
| [`docs/licenses/`](docs/licenses/) | 第三方许可证文本（GPUI Apache-2.0、Mermaid MIT）。 |
| [`docs/BRANDING.md`](docs/BRANDING.md) | 视觉标识、调色板、资源和图标重新生成。 |
| [`docs/GPUI_FORK.md`](docs/GPUI_FORK.md) | `vendor/gpui-pre*` 补丁清单和更新流程。 |

## 品牌与标识

F0 已根据
[ADR 0007](docs/adr/0007-nomenclatura-y-datos-native-code.md) 完成内部品牌重塑：

- crates `native-code-core`、`native-code-gpui`、`native-code-mobile-link`；
  二进制文件 `native-code`（Windows 上为 `native-code.exe`）；
- 环境变量 `NATIVE_CODE_*`（`NATIVE_CODE_DATA_DIR`、
  `NATIVE_CODE_VERSION`、`NATIVE_CODE_UPDATER_*`、`NATIVE_CODE_SIGNING_IDENTITY`、
  提供商和性能）；
- app id `ai.esagra.nativecode`、开发目录
  `Native Code Development` 和数据库 `native-code.db`；
- bundle `Native Code.app`、安装程序 `NativeCode_*` 和可见文本
  「Native Code」；`--version` 显示 `Native Code <版本>`。

视觉标识（F1）使用自有符号 `N_`：一个带青蓝
对角线和终端光标的几何 N。SVG、多分辨率图标和
调色板位于 [`assets/branding/`](assets/branding/) 和
[`docs/BRANDING.md`](docs/BRANDING.md)；`npm run branding` 会重新生成
栅格化资源。

遗留名称仅保留在 ADR 0007 的 allowlist 中：
法律归属和历史、显式数据/偏好兼容、
F4 待处理的移动/host 组件和协议、GPUI fork（F3）的归属
注释，以及 `scripts/editor-tools` 源文件中的归属注释。重新生成的
bundles 暴露 `nativeCode*` 和
`NativeArcade`，不含遗留全局名称。

## 归属与许可证

- **MIT** 许可证：见 [`LICENSE`](LICENSE)。Monocode 的原始 copyright
  声明与 Native Code 及贡献者的声明一同保留。
- 第三方组件声明（GPUI/Zed、Mermaid、图标、编辑器 bundles、
  声音配方等）：[`NOTICE`](NOTICE) 和 [`docs/licenses/`](docs/licenses/)。
- 来源与承诺：[`docs/ATTRIBUTION.md`](docs/ATTRIBUTION.md)。

Native Code 是一个独立项目，与 Monocode 的创作者或其可控制的
智能体商标所有者不存在隶属、背书或
赞助关系。提供商名称和标志是
其各自所有者的商标。
