<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/branding/native-code-wordmark-inverse.svg">
    <img src="assets/branding/native-code-wordmark.svg" alt="Native Code" width="380">
  </picture>
</p>

<div align="center">
  <a href="https://cdn.jsdelivr.net/gh/eSagraAI/native-code@main/assets/video/native-code-launch.mp4">
    <img src="assets/video/native-code-launch-poster.jpg" alt="Vídeo de lançamento do Native Code (43 s)" width="800">
  </a>
  <br>
  <a href="https://cdn.jsdelivr.net/gh/eSagraAI/native-code@main/assets/video/native-code-launch.mp4"><strong>▶ Assistir ao vídeo de lançamento (43 s)</strong></a>
</div>

[Español](README.md) · [English](README.en.md) · **Português (Brasil)** · [简体中文](README.zh-CN.md)

**Site:** [nativecode.zeryn.pro](https://nativecode.zeryn.pro) · **Projetos irmãos:** [MemoriuM](https://memorium.zeryn.pro) (memória para agentes CLI) · [AgentVault](https://agentvault.zeryn.pro) (cofre de segredos para agentes)

# Native Code

**Um ADE focado em bots, totalmente nativo.** Agentes residentes com
identidade, histórico e memória trabalham por você entre projetos, com
e-mail e vault criptografado integrados. Interface GPUI, lógica Rust: sem
webview do app, sem React, sem Node.js em tempo de execução (documentos HTML
gerados são renderizados em um `WKWebView` isolado apenas no macOS).

**Windows 10/11 x64** é a plataforma principal. Há versão de desktop para
**Linux x86_64** ([instalar](docs/INSTALL.md#linux)) e **macOS**, Intel e Apple
Silicon ([compilar e empacotar](docs/INSTALL.md#macos)); os limites estão em
[`docs/LIMITATIONS.md`](docs/LIMITATIONS.md).

## Download

**[⬇ Baixar a última release](https://github.com/eSagraAI/native-code/releases/latest)**
— instalador NSIS por usuário (`NativeCode_*_x64-setup.exe`), sem
administrador. O app se atualiza sozinho com um feed assinado. O instalador
ainda não tem assinatura Authenticode, então o Windows pode mostrar um aviso
do SmartScreen.

Você precisa de pelo menos um agente CLI instalado e com sessão iniciada
([provedores](docs/PROVIDERS.md)). O Native Code reutiliza seus CLIs e suas
sessões: não vende tokens nem precisa de chaves próprias.

## O que inclui

- **Bots protagonistas** — agentes residentes com identidade, memória
  persistente, hábitos programados, delegação e avatares vivos. Cada Bot
  pode ter vários fios de conversa em pastas. ([docs](docs/BOTS.md))
- **Dock vertical** — assentos de Bots e fios à direita, com o chat unido:
  resposta ao vivo, permissões, perguntas e parar sem trocar de janela.
- **Inbox "Needs you"** — aprovações, perguntas e pedidos do Vault em um só
  lugar. Os agentes não concedem permissões nem resolvem o que é deles; um
  segredo só você digita. ([docs](docs/INBOX.md))
- **Desktops por Bot** — cada Bot escolhe onde trabalha: desktop Linux
  privado ou compartilhado no Docker, este PC, sandbox na nuvem, só
  navegador ou nada. Nada baixa sem apertar Download, e usar este PC exige
  permissão por Bot. Os Bots ligam, param e reiniciam seu desktop Docker
  (`desktop_start`/`stop`/`restart`) sem tocar nunca neste PC.
  ([docs](docs/BOT_DESKTOPS.md))
- **12 provedores de agentes** — Claude Code, Codex, Cursor, Grok Build,
  OpenCode, Antigravity, Pi, omp, fx, Hermes Agent, Devin e Mistral Vibe,
  mais qualquer motor ACP ou OpenAI-compatible. ([docs](docs/PROVIDERS.md))
- **Projetos, Git e worktrees** — sessões em abas e painéis, editor com
  diffs, terminal integrado e tarefas em paralelo em worktrees.
- **Rooms** — salas de até 8 Bots com líder opcional, instruções
  compartilhadas e menções com `@`.
- **Memória versionada** — cada escrita de memória deixa uma revisão com
  histórico, diff e revert com confirmação.
- **E-mail nativo** — cliente IMAP/SMTP real em Rust, com sync ao vivo e
  tools para os Bots lerem e redigirem sem enviar nunca sem seu OK.
  ([docs](docs/EMAIL.md))
- **Vault criptografado** — segredos com AES-256-GCM e DPAPI; os agentes os
  usam com sua aprovação sem ver nunca o valor. ([docs](docs/VAULT.md))
- **Marketplace e Composio** — apps conectados com logo real e estado, rota
  por app (Auto, Direct MCP ou Composio) e triggers que acordam
  automatizações com eventos dos seus apps.
- **Camada de controle** — seus servidores MCP, skills e instruções,
  injetados por turno em cada harness sem tocar na config de nenhum CLI.
- **Computer Use e navegador** — controle nativo do Windows e navegador
  integrado, com capacidades por fio e por Bot e PiP flutuante.
  ([docs](docs/COMPUTER_USE.md) · [docs](docs/BROWSER.md))
- **Atividade clara** — o trabalho interno do agente se resume em uma linha
  dobrada e a resposta é a protagonista; o que falha segue à vista. Os fios
  que um Bot abre e seus trabalhos em segundo plano aparecem como cards
  vivos no chat, com estado, relógio e resultado.
- **Orçamentos, backup e logs** — tetos de gasto com pausa em 100%, cópia
  `.ncbak` criptografada com restauração com rollback e logs com segredos
  redigidos antes de tocar o disco.
- **Uso e custo local** — ledger por turno de tokens e custo estimado,
  dashboard e cotas. Tudo local, sem telemetria automática; feedback e relatos são opcionais e só você os envia.
- **CLI headless** — `run`, `wait`, `status`, `stop`, `export` e
  `automations run` com JSON estável para scripts e outros agentes.

## Compilar do código-fonte

Precisa de Rust stable e Node.js 22+ (só para scripts). Detalhe por sistema
em [`docs/INSTALL.md`](docs/INSTALL.md).

```bash
npm run dev     # compila e abre o app com dados de desenvolvimento isolados
npm run build   # compila em release
npm run check   # CI local completa: fmt, clippy, tests
```

## Documentação

[Arquitetura](docs/ARCHITECTURE.md) ·
[Desenvolvimento](docs/DEVELOPMENT.md) ·
[Provedores](docs/PROVIDERS.md) ·
[Bots](docs/BOTS.md) ·
[Desktops por Bot](docs/BOT_DESKTOPS.md) ·
[Inbox](docs/INBOX.md) ·
[E-mail](docs/EMAIL.md) ·
[Vault](docs/VAULT.md) ·
[Releases](docs/RELEASES.md) ·
[Limitações](docs/LIMITATIONS.md) ·
[Privacidade](docs/PRIVACY.md) ·
[Verificação](docs/VERIFICATION.md) ·
[Contribuir](CONTRIBUTING.md) ·
[Segurança](SECURITY.md) ·
[Changelog](CHANGELOG.md)

## Parceiros

- **[Malibu](https://malibu.tech/?ref=nativecode)** — o primeiro provider free do Native Code: comece grátis com o DeepSeek V4.1 Flash, login pelo navegador, sem API key para colar e sem cartão.

## Licença

**MIT** — veja [`LICENSE`](LICENSE). O Native Code parte do motor nativo
(Rust + GPUI) do Monocode como base independente; procedência e avisos em
[`docs/ATTRIBUTION.md`](docs/ATTRIBUTION.md) e [`NOTICE`](NOTICE). Projeto
independente, sem afiliação com os criadores do Monocode nem com os
detentores das marcas dos agentes que ele pode controlar.
