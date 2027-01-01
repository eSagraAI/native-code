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

**网站：** [nativecode.zeryn.pro](https://nativecode.zeryn.pro) · **相关项目：** [MemoriuM](https://memorium.zeryn.pro)（命令行代理记忆） · [AgentVault](https://agentvault.zeryn.pro)（代理密钥库）

# Native Code

**一个以 Bots 为核心的完全原生 ADE。** 具有身份、历史和记忆的常驻智能体
跨项目为你工作，内置邮件客户端和加密 vault。GPUI 界面、Rust 逻辑：
应用界面不使用 webview，没有 React，运行时也没有 Node.js（生成的 HTML
文档仅在 macOS 上使用沙箱化的 `WKWebView` 渲染）。

**Windows 10/11 x64** 是主要平台。另有 **Linux x86_64** 桌面版
（[安装](docs/INSTALL.md#linux)）和 **macOS**（Intel 与 Apple Silicon，
[构建与打包](docs/INSTALL.md#macos)）；限制见
[`docs/LIMITATIONS.md`](docs/LIMITATIONS.md)。

## 下载

**[⬇ 下载最新 release](https://github.com/eSagraAI/native-code/releases/latest)**
——每用户 NSIS 安装程序（`NativeCode_*_x64-setup.exe`），无需管理员权限。
应用通过签名 feed 自动更新。安装程序尚未带 Authenticode 签名，
Windows 可能会显示 SmartScreen 警告。

你需要至少安装并登录一个智能体 CLI（[提供商](docs/PROVIDERS.md)）。
Native Code 复用你的 CLI 及其会话：不卖 token，也不需要自有密钥。

## 功能概览

- **Bots 为核心** — 具有身份、持久记忆、定时习惯、委派和生动头像的
  常驻智能体。每个 Bot 可在文件夹中有多个对话线程。([docs](docs/BOTS.md))
- **垂直 Dock** — 右侧的 Bot 与线程座位，聊天与 Dock 相连：实时回复、
  权限、提问和停止，无需切换窗口。
- **Inbox「Needs you」** — 审批、提问和 Vault 请求集中一处。智能体不会
  授予权限或处理自己的请求；秘密只能由你输入。([docs](docs/INBOX.md))
- **每个 Bot 的桌面** — 每个 Bot 自行选择工作位置：Docker 中的私有或
  共享 Linux 桌面、本机、云 sandbox、仅浏览器或无。不点 Download
  不会下载任何东西，使用本机需要每个 Bot 单独授权。Bot 可启动、停止
  和重启自己的 Docker 桌面（`desktop_start`/`stop`/`restart`），
  绝不触碰本机。([docs](docs/BOT_DESKTOPS.md))
- **12 个智能体提供商** — Claude Code、Codex、Cursor、Grok Build、
  OpenCode、Antigravity、Pi、omp、fx、Hermes Agent、Devin 和 Mistral Vibe，
  以及任何 ACP 或 OpenAI 兼容引擎。([docs](docs/PROVIDERS.md))
- **项目、Git 与 worktrees** — 标签页与面板会话、带 diff 的编辑器、
  内置终端，以及在 worktree 中并行执行任务。
- **Rooms** — 最多 8 个 Bot 的房间，可选领导者、共享指令和 `@` 提及。
- **版本化记忆** — 每次记忆写入都留下一个修订，带历史、diff 和确认后
  回滚。
- **原生邮件** — 真正的 Rust IMAP/SMTP 客户端，实时同步，并提供工具让
  Bot 阅读和起草，但未经你确认绝不发送。([docs](docs/EMAIL.md))
- **加密 Vault** — 秘密以 AES-256-GCM 和 DPAPI 保护；智能体经你批准后
  使用，永远看不到其值。([docs](docs/VAULT.md))
- **Marketplace 与 Composio** — 已连接应用带真实 logo 和状态，每个应用
  可选路由（Auto、Direct MCP 或 Composio），触发器以应用事件唤醒自动化。
- **控制层** — 你自己的 MCP 服务器、skills 和指令，每回合注入每个
  harness，不触碰任何 CLI 的配置。
- **Computer Use 与浏览器** — 原生 Windows 控制和内置浏览器，按线程和
  按 Bot 的能力，以及悬浮 PiP。
  ([docs](docs/COMPUTER_USE.md) · [docs](docs/BROWSER.md))
- **清晰的活动** — 智能体的内部工作折叠为一行，回复成为主角；
  失败仍保持可见。Bot 打开的线程和后台任务会以实时卡片出现在聊天中，
  带状态、计时和结果。
- **预算、备份与日志** — 支出上限在 100% 时暂停、加密 `.ncbak` 备份
  带回滚恢复、日志在落盘前已脱敏秘密。
- **本地用量与成本** — 每回合 token 与预估成本账本、仪表盘和配额。
  全部本地，无自动遥测；反馈和报告为可选，仅由你发送。
- **无头 CLI** — `run`、`wait`、`status`、`stop`、`export` 和
  `automations run`，带稳定 JSON，供脚本和其他智能体使用。

## 从源码构建

需要 stable Rust 和 Node.js 22+（仅用于脚本）。各系统详情见
[`docs/INSTALL.md`](docs/INSTALL.md)。

```bash
npm run dev     # 构建并以隔离的开发数据打开应用
npm run build   # release 构建
npm run check   # 完整本地 CI：fmt、clippy、tests
```

## 文档

[架构](docs/ARCHITECTURE.md) ·
[开发](docs/DEVELOPMENT.md) ·
[提供商](docs/PROVIDERS.md) ·
[Bots](docs/BOTS.md) ·
[每个 Bot 的桌面](docs/BOT_DESKTOPS.md) ·
[Inbox](docs/INBOX.md) ·
[邮件](docs/EMAIL.md) ·
[Vault](docs/VAULT.md) ·
[Releases](docs/RELEASES.md) ·
[限制](docs/LIMITATIONS.md) ·
[隐私](docs/PRIVACY.md) ·
[验证](docs/VERIFICATION.md) ·
[贡献](CONTRIBUTING.md) ·
[安全](SECURITY.md) ·
[Changelog](CHANGELOG.md)

## 合作伙伴

- **[Malibu](https://malibu.tech/?ref=nativecode)** — Native Code 的第一个免费 provider：免费使用 DeepSeek V4.1 Flash，在浏览器中登录，无需粘贴 API key，也无需绑卡。

## 许可证

**MIT** — 见 [`LICENSE`](LICENSE)。Native Code 以 Monocode 的原生引擎
（Rust + GPUI）为独立基础；来源与声明见
[`docs/ATTRIBUTION.md`](docs/ATTRIBUTION.md) 和 [`NOTICE`](NOTICE)。
独立项目，与 Monocode 的创作者或其可控制的智能体商标所有者无隶属关系。
