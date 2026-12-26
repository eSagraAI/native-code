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

# Native Code

**Native Code** é um ambiente de desenvolvimento para agentes (ADE, _Agent Development
Environment_) totalmente nativo: a interface é desenhada com **GPUI** e toda a
lógica vive em **Rust**. Não há webview, React, Tauri nem Node.js em tempo de
execução. Desde a 0.2.0 é um ADE **focado em bots**: agentes residentes com
identidade, histórico e memória são os protagonistas, com cliente de e-mail
e vault criptografado integrados; tudo o que você precisa em um único app
nativo.

O Native Code parte do motor nativo (Rust + GPUI) do Monocode como base
independente e evolui em seu próprio repositório. O app web, o shell
Tauri e os componentes herdados ainda não adaptados (app mobile e host remoto) **não**
fazem parte deste repositório público; serão tratados na fase F4. A
procedência e as obrigações de licença estão documentadas em
[`docs/ATTRIBUTION.md`](docs/ATTRIBUTION.md).

> **Estado e plataforma alvo**
>
> O **alvo ativo é Windows 10/11 x64**; macOS e Linux são mantidos como
> **ports futuros** para quando o app estiver pronto. O rebranding interno (F0)
> já está aplicado: crates `native-code-*`, binário `native-code`, app id
> `ai.esagra.nativecode`, caminhos `ai.esagra.nativecode/native-code.db` e textos
> “Native Code”. A identidade visual (F1) é própria: ícone `N_`, logotipo,
> tema padrão azul-grafite e recursos do Windows documentados em
> [`docs/BRANDING.md`](docs/BRANDING.md). Os bundles JS do editor e de configurações
> são regenerados de forma determinística com `npm run editor:build` a partir de
> [`scripts/editor-tools`](scripts/editor-tools/README.md) (F2). O fork do GPUI
> está fixado no upstream e seus patches são materializados a partir de
> [`scripts/gpui-fork`](docs/GPUI_FORK.md) (F3). Os componentes pendentes da
> F4 mantêm a allowlist de
> [`docs/adr/0007-nomenclatura-y-datos-native-code.md`](docs/adr/0007-nomenclatura-y-datos-native-code.md).
> Consulte [`docs/LIMITATIONS.md`](docs/LIMITATIONS.md) e
> [`docs/VERIFICATION.md`](docs/VERIFICATION.md) para o estado real de
> verificação.

## Índice

- [O que inclui](#o-que-inclui)
- [Requisitos](#requisitos)
- [Início rápido](#inicio-rapido)
- [Comandos](#comandos)
- [Uso básico](#uso-basico)
- [Provedores de agentes](#provedores-de-agentes)
- [Dados e configuração](#dados-e-configuracao)
- [Estrutura do repositório](#estrutura-do-repositorio)
- [Fluxo de trabalho e CI local](#fluxo-de-trabalho-e-ci-local)
- [Documentação](#documentacao)
- [Marca e identidade](#marca-e-identidade)
- [Atribuição e licença](#atribuicao-e-licenca)

## O que inclui

- **Sessões por abas e painéis**: cada aba é uma conversa com um
  agente; você pode dividir a área de trabalho para ver várias sessões ao mesmo tempo.
- **12 provedores de agentes**: Claude Code, Codex, Cursor, Grok Build,
  OpenCode, Antigravity, Pi, omp, fx, Hermes Agent, Devin e Mistral Vibe. O Native
  Code reutiliza os CLIs instalados e suas sessões iniciadas; não vende tokens nem
  exige chaves próprias.
- **Projetos, Git e worktrees**: conversas organizadas por projeto, árvore
  de arquivos, editor com highlight e diffs, alterações do Git, commits e worktrees
  para tarefas em paralelo.
- **Terminal integrado** e busca de arquivos.
- **Markdown, Mermaid e visuais interativos**: os diagramas `mermaid` são
  renderizados em Rust e os agentes podem publicar visuais interativos (GenUI nativa: charts,
  tabelas ordenáveis, controles, diagramas, cenas 3D) dentro da conversa.
- **Computer Use (Windows) e navegador integrado com capacidades por thread e
  Bot**: Computer Use nativo sobre o Cua Driver 0.81.1 (MIT) com modo background
  não intrusivo por padrão, settings com estado/doctor/instalação verificada,
  tools `computer_*` por MCP/CLI, PiP de stream ao vivo e controles
  `Inherit/On/Off` por thread e por Bot; o navegador integrado compartilha o mesmo
  modelo de capacidades e superfície (hub/aba e painel do Bot). Veja
  [`docs/COMPUTER_USE.md`](docs/COMPUTER_USE.md) e
  [`docs/BROWSER.md`](docs/BROWSER.md).
- **Bots protagonistas**: agentes residentes com identidade própria que
  trabalham entre projetos. O chat deles é uma conversa de primeira classe,
  com histórico completo após reiniciar, perfil editável (nome, papel,
  projetos, modelo e harness), memória persistente com índice FTS5, avatares
  animados com estados (Idle, Thinking, Working, Waiting, Blocked e Done),
  hábitos programados e delegação em segundo plano. Veja
  [`docs/BOTS.md`](docs/BOTS.md).
- **E-mail nativo**: cliente IMAP/SMTP real em Rust, sem depender de MCP nem
  conectores: contas múltiplas com TLS, cache local SQLite, leitura HTML
  sanitizada e tools para os bots lerem e redigirem e-mail, nunca enviando sem
  sua confirmação explícita. As credenciais vivem no vault. Veja
  [`docs/EMAIL.md`](docs/EMAIL.md).
- **Vault criptografado interno**: segredos criptografados em repouso com
  AES-256-GCM e chave mestra protegida com DPAPI do Windows ou passphrase. Os
  agentes podem usar um segredo com sua aprovação explícita sem nunca ver seu
  valor. Veja [`docs/VAULT.md`](docs/VAULT.md).
- **Marketplace e Composio**: catálogo de 34 apps no rail; a chave do
  Composio fica no Vault e cada app escolhe a rota (Auto, Direct MCP ou
  Composio). O Gmail pelo Composio funciona de ponta a ponta.
- **Uso e custo locais**: ledger por turno de tokens e custo estimado,
  dashboard com intervalos hoje/7d/30d e recortes por modelo, agente, dia
  e harness, e popover de cotas redesenhado. Tudo local, sem telemetria.
- **Nova cara no estilo Dot**: superfícies planas, sidebar de Bots com
  busca, filtros, cartão hero do Bot fixado e linhas densas, chat com
  topbar minimalista, linha meta por turno, separador NEW e composer em
  pílula. Os avatares Bloub estão vivos: respiram, piscam, seguem o
  cursor e respeitam `reduce-motion`.
- **Bots organizados e projetos à vista**: Bots fixados e categorias
  recolhíveis persistentes, destino de primeiro nível **Projects &
  threads** com busca, filtros e cartões por projeto, e cartão vivo de
  thread lançado com status, duração e acesso direto ao thread.
- **Polimento e desempenho**: onboarding de primeira execução em três
  passos, estados vazios acionáveis em todo o app, foco e teclado
  consistentes em modais e overlays, e refatoração de desempenho medida
  com probes antes/depois na sidebar, Markdown, transcript e consultas
  do armazenamento.
- **Camada de controle de MCP, skills e instruções**: o Native Code
  mantém seu próprio registro de servidores MCP (stdio/HTTP, segredos
  apenas como referências `vault:`) e injeta os servidores por turno no
  Claude Code, Codex, OpenCode, Pi, omp e ACP sem escrever na config de
  nenhum CLI; skills e instruções são unificadas e deduplicadas entre
  biblioteca, projeto e harness. Settings → MCP é redesenhado com
  linhas limpas, saúde e latência por servidor e descoberta agrupada de
  CLIs.
- **CLIs gerenciados e motores personalizados**: Claude Code, Codex,
  OpenCode, Pi e omp podem ser baixados fixados em versões conhecidas e
  verificados por SHA-256, sem tocar no seu PATH; e você pode adicionar
  qualquer motor ACP ou OpenAI-compatible sem mexer em código, com
  detecção local de Ollama e LM Studio e segredos apenas como
  referências ao vault.
- **Conectores completos, fallback de cota e CLI headless**: o catálogo
  inteiro do Composio fica em cache local e pesquisável no Marketplace,
  com várias contas por app; se um modelo esgota a cota, o turno tenta
  uma vez com o harness e modelo de reserva que você escolher (e as
  automações ganham a política `onLimit`); e a nova CLI headless
  (`run`, `wait`, `status`, `stop`, `export`, `automations run`) deixa
  scripts e outros agentes conduzirem o Native Code com JSON estável.
- **Instalador e auto-update**: instalador NSIS por usuário, sem
  administrador, e atualização automática com feed assinado
  (Ed25519/Minisign) e verificação de hash e assinatura antes de instalar.
  Veja [`docs/RELEASES.md`](docs/RELEASES.md).
- **Inbox, notas, automações e conexões remotas**: o cliente SSH está
  no motor, mas o host remoto herdado não é incluído neste repositório e
  as conexões não estão operacionais; veja
  [`docs/REMOTE_ACCESS.md`](docs/REMOTE_ACCESS.md) e a fase F4.
- **Link mobile**: o protocolo e o transporte TLS vivem em
  `crates/mobile-link`; o app Expo/React Native não é incluído neste
  repositório até ser adaptado e verificado na F4.

A arquitetura detalhada está em [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md).

- **Rooms e chat social**: salas de até 8 Bots com líder opcional,
  instruções compartilhadas e menções com `@` que roteiam para os Bots
  que você nomear, com proteção contra loops; e no chat, reações,
  mensagens fixadas, exportar para Markdown/JSON e ramificar a conversa
  a partir de qualquer mensagem.
- **Memória de Bots versionada e notas por thread**: cada escrita de
  memória deixa uma revisão imutável com snapshots, histórico com diff
  e revert com confirmação; e cada thread pode levar notas próprias que
  viajam como contexto ao executar ou retomar.
- **Triggers de apps conectados e imagens nativas**: as automações
  acordam com eventos de apps via Composio (e-mail novo, issue,
  pagamento), com dedupe e payload tratado como não confiável, sondando
  só com uma automação `app_event` ativa e o app aberto; e agentes e
  Bots geram e editam imagens com tools nativas (OpenAI, OpenRouter,
  Gemini), chaves só como referências `vault:`.
- **Inbox «Needs you» e threads por Bot**: tudo o que espera sua
  resposta —aprovações, perguntas, pedidos do Vault e cards de Bots—
  em um só lugar, respondível sem abrir cada chat; os agentes não
  concedem permissões nem resolvem o que é deles por padrão, e um
  segredo só você digita. E cada Bot pode ter várias threads de
  conversa em pastas, cada uma com sua sessão.
- **Bots conversacionais e proativos**: notas de progresso ao vivo,
  card do passo atual, política de proatividade por Bot com horas de
  silêncio e limite de notas, e toasts do Windows com o nome e o avatar
  atuais do Bot.
- **Orçamentos, backup cifrado e logs seguros**: tetos de gasto
  globais e por Bot com aviso e pausa automática em 100 %; backup
  `.ncbak` cifrado com AES-256-GCM de threads, Bots, memória, skills e
  ajustes, com restauração com rollback; API keys de sandbox no Vault
  cifrado; e logs de diagnóstico persistentes com segredos redactados
  antes de tocar o disco.
- **Linguagem de estado e desempenho medido**: um vocabulário visual
  único (Running/Waiting/Needs you/Failed…) e cards premium de
  processos em todo o app; o scroll de uma thread de 10.000 linhas cai
  de 6,41 ms para 1,92 ms por frame, com CPU da janela 66 % menor.

- **Desktops por Bot**: cada Bot escolhe onde trabalha —Automatic,
  desktop Linux privado ou compartilhado no Docker, este PC, sandbox
  na nuvem, só navegador ou nada— com imagem fixada por digest e
  SHA-256, limites de CPU/memória, parada por inatividade e nada
  baixando sem apertar Download. Os Bots não usam mais este PC só
  porque o Computer Use está ligado: cada um precisa da sua permissão,
  e outra separada para turnos sem ninguém na frente.

## Requisitos

| Ferramenta | Versão | Notas |
| --- | --- | --- |
| **Node.js** | 22+ (recomendado 24) | Apenas para os scripts de desenvolvimento, empacotamento e verificações. **Não** é necessário `npm install` na raiz: ela não tem dependências npm. |
| **Rust** | Stable recente (`rustup`) | Essencial para compilar e executar o app. É necessário `cargo`, `rustc`, `rustfmt` e `clippy`. Se o `cargo` estiver em `%USERPROFILE%\.cargo\bin`, mas não no `PATH`, os scripts o detectam; para usá-lo manualmente, adicione-o ao `PATH`. |
| **Pelo menos um agente** | — | Instale e faça login em um CLI suportado (veja [`docs/PROVIDERS.md`](docs/PROVIDERS.md)). |

Dependências por sistema operacional (detalhes em [`docs/INSTALL.md`](docs/INSTALL.md)):

- **Windows 10/11 x64 (alvo ativo)**: toolchain MSVC do Rust e Visual
  Studio Build Tools com a carga de trabalho “Desenvolvimento para desktop com
  C++” (linker `link.exe` e compilador de recursos `rc.exe` para o ícone).
- **macOS e Linux (ports futuros)**: o código e os scripts são mantidos,
  mas não são alvo de trabalho nem de verificação até que o app esteja
  pronto. As instruções herdadas (Xcode, bibliotecas X11/Wayland/D-Bus etc.)
  ficam como referência em [`docs/INSTALL.md`](docs/INSTALL.md).

## Início rápido

**Windows 10/11 x64**: baixe o instalador em
[GitHub Releases](https://github.com/eSagraAI/native-code/releases/latest)
(`NativeCode_0.2.0_x64-setup.exe`, NSIS por usuário, sem administrador). O app
se atualiza sozinho com um feed assinado. O instalador ainda não tem assinatura
Authenticode, então o Windows pode mostrar um aviso do SmartScreen.

Você também pode compilá-lo a partir da raiz do repositório:

```bash
# Compila no perfil native-dev, empacota (no macOS) e abre o app com um banco
# de dados de desenvolvimento isolado. Digite "r" + Enter para rebuildar e reiniciar.
npm run dev

# Compila em release. No macOS gera "Native Code.app"; não abre o app.
npm run build

# Testes dos scripts Node.js (não exigem Rust; os que precisam de cargo ou
# rustc são marcados como ignorados se não estiverem instalados).
npm test
```

Para abrir um projeto específico em desenvolvimento:

```bash
npm run dev -- --cwd /caminho/para/o/projeto
```

> **Dados separados**: desenvolvimento usa `Native Code Development/native-code.db`;
> release usa `ai.esagra.nativecode/native-code.db`. O Native Code não lê nem
> modifica automaticamente os dados do Monocode: se quiser abrir o banco
> herdado, faça isso explicitamente com `--legacy-data` ou `--legacy-db CAMINHO`. Mais
> detalhes em [Dados e configuração](#dados-e-configuracao).

## Comandos

| Comando | O que faz |
| --- | --- |
| `npm run dev` | Compila o binário com o perfil `native-dev`, empacota no macOS e o executa com dados de desenvolvimento. Aceita argumentos após `--` (`--cwd CAMINHO`, `--fixture`, `--chat-fixture`, `--visual-fixture`, `--native-code-data`…). |
| `npm run build` | Compila no perfil `release`; no macOS constrói o bundle `.app` com assinatura local ad-hoc. Não inicia o app. |
| `npm test` | Executa os testes dos scripts (`scripts/*.test.mjs`) com `node --test`. |
| `npm run branding` | Regenera `icon.png`, `icon.ico`, `icon.icns`, o template da barra de menu e o ícone embutido a partir dos SVG de `assets/branding/` (exige Edge/Chrome). |
| `npm run editor:build` | Regenera `native-editor.js`, `native-format.js`, `editor-palettes.json`, `settings-arcade.js` e `native-editor.LICENSE.txt` a partir de `scripts/editor-tools` (exige `npm ci --prefix scripts/editor-tools` uma vez). |
| `npm run editor:check` | Verifica sem dependências npm se as fontes do editor e os bundles versionados coincidem com `sources.lock.json` e se a licença está presente. `npm run check` já o executa. |
| `npm run gpui:check` | Verifica sem rede se `vendor/gpui-pre*` e os patches coincidem com `scripts/gpui-fork/local.lock.json`; integrado ao `npm run check`. |
| `npm run gpui:sync` | Materializador do fork do GPUI (`node scripts/gpui-fork/sync.mjs verify` reconstrói e compara com o vendor; veja [`docs/GPUI_FORK.md`](docs/GPUI_FORK.md)). |
| `npm run check` | Verificação completa local: higiene do repositório, drift dos bundles do editor e do fork do GPUI, testes de scripts e Rust (`cargo fmt`, `clippy` rigoroso e testes de `native-code-core` e `native-code-gpui`). Exige Rust. |
| `npm run check:fast` | Higiene do repositório + drift dos bundles do editor + fork do GPUI + testes de scripts, sem Rust. Útil em iterações rápidas ou máquinas sem toolchain. |
| `npm run check:scripts` | Apenas os testes dos scripts Node.js. |
| `npm run check:repo` | Apenas higiene: arquivos obrigatórios, sem workflows, includes do Rust e links Markdown. |
| `npm run hooks:install` | Configura o Git para usar os hooks versionados em `.githooks/` (`pre-push`). |

Scripts de empacotamento e performance:

- `node scripts/package-native.mjs <macos|linux|windows> <binário> <saída> [arch]`
  empacota um binário já compilado (exige `NATIVE_CODE_VERSION` com uma
  versão `x.y.z-preview.N`). Veja [`docs/INSTALL.md`](docs/INSTALL.md).
- `scripts/perf/` contém utilitários para medir frames e CPU durante streaming
  (veja [`scripts/perf/README.md`](scripts/perf/README.md)).

Opções úteis do binário (`native-code`):

```text
native-code [--cwd CAMINHO] [--dev-data | --native-code-data | --native-code-db CAMINHO]
            [--legacy-data | --legacy-db CAMINHO]
            [--fixture | --chat-fixture | --visual-fixture]
            [--check-data]
native-code --version
native-code visual docs
native-code visual check --input arquivo.js
native-code visual show --input arquivo.js --title "Título"
```

- `--dev-data` abre o banco de dados de desenvolvimento isolado.
- `--native-code-data` abre o banco de dados desktop instalado.
- `--native-code-db CAMINHO` abre um banco de dados específico.
- `--legacy-data` / `--legacy-db CAMINHO` abrem explicitamente o banco herdado
  do Monocode (`com.monocode.desktop/monocode.db`) ou um caminho indicado.
- `--check-data` valida e lista o banco de dados em modo somente leitura e sai.
- `--fixture`, `--chat-fixture` e `--visual-fixture` adicionam dados de exemplo
  **apenas** com `--dev-data`.

## Uso básico

1. Instale e faça login em pelo menos um agente CLI
   ([`docs/PROVIDERS.md`](docs/PROVIDERS.md)).
2. Abra uma pasta de projeto.
3. Escolha um agente e envie uma mensagem. Cada aba é uma sessão; use os
   controles de painel para dividir o espaço e trabalhar em paralelo.
4. Os provedores não instalados aparecem desabilitados com uma dica de
   instalação; um ausente não bloqueia os demais.

Comandos e recursos em destaque:

- `/operator`: habilita o acesso controlado do app para que o agente possa
  criar sessões, movê-las para pastas, ler e escrever notas ou gerenciar
  worktrees. A verificação e os detalhes estão no código
  (`crates/native-code-core/src/app_access/`).
- `/visualize`: pede um visual interativo em uma conversa local inativa
  (veja [`docs/VISUALS.md`](docs/VISUALS.md)).
- **Bots**: chats com memória persistente por projeto, aba de resumo com
  calendário de contribuição, subagentes, documentos e *heartbeat* opcional para
  revisar a atividade quando o app está aberto.
- **Mermaid**: os blocos cercados `mermaid` em Markdown são pré-visualizados de
  forma nativa, com visualização do código-fonte e cópia
  ([`docs/MERMAID.md`](docs/MERMAID.md)).
- **Configurações**: provedores (caminhos dos binários), aparência, notificações,
  conexões e preferências do app.

## Provedores de agentes

O Native Code orquestra os CLIs que você já usa e respeita a autenticação deles. A tabela de
transportes e as instruções de instalação/login dos 12
provedores estão em [`docs/PROVIDERS.md`](docs/PROVIDERS.md). Em resumo:

- Transportes próprios por provedor: `stream-json` (Claude Code), app-server
  (Codex), HTTP/SSE (OpenCode), ACP (Cursor, Grok Build, Antigravity, fx, Hermes
  Agent, Devin, Mistral Vibe) e RPC (Pi, omp).
- O catálogo de modelos, permissões, modo plano, perguntas, compactação, rewind e
  MCP são gerenciados a partir do motor (`crates/native-code-core/src/provider/`).
- As builds locais não exigem chaves nem serviços do Native Code.

## Dados e configuração

**Desenvolvimento** (`npm run dev`, `--dev-data`) no Windows (alvo ativo):

| Plataforma | Diretório |
| --- | --- |
| Windows | `%LOCALAPPDATA%\Native Code Development\` |
| macOS (port futuro) | `~/Library/Application Support/Native Code Development/` |
| Linux (port futuro) | `$XDG_DATA_HOME/Native Code Development/` ou `~/.local/share/Native Code Development/` |

O banco de dados é `native-code.db` dentro desse diretório. A variável de
ambiente `NATIVE_CODE_DATA_DIR` sobrescreve o diretório de desenvolvimento.

**Release** (binário compilado em release; no macOS o bundle `Native Code.app`):

- Abre `ai.esagra.nativecode/native-code.db` dentro do diretório de dados do
  app do usuário (no Windows `%APPDATA%`; no macOS
  `~/Library/Application Support/`; no Linux `$XDG_DATA_HOME` ou
  `~/.local/share`).
- No macOS, o bundle indica o modo de dados no `Info.plist` com a chave
  `NativeCodeDataMode` (`native-code-data` ou `dev-data`).

**Migração de dados**: a F0 adota um corte limpo. O Native Code não lê, move nem
sobrescreve `Monocode Development` nem `com.monocode.desktop/monocode.db`. Para
consultar ou reutilizar dados anteriores, abre-se o banco herdado de forma
explícita com `--legacy-data` ou `--legacy-db CAMINHO`; as preferências web do
app original só são lidas nesse modo de compatibilidade. A decisão e sua
allowlist estão em
[`docs/adr/0007-nomenclatura-y-datos-native-code.md`](docs/adr/0007-nomenclatura-y-datos-native-code.md).

**Preferências nativas**: são salvas junto ao banco de dados em um arquivo
`*.gpui.sqlite3` (por exemplo, `native-code.db.gpui.sqlite3`). As chaves
`monocode.*` do armazenamento web original só são lidas como compatibilidade ao
abrir o banco herdado.

**Outros caminhos**: sessões e estado dos Bots, notas, hábitos e automações
vivem no mesmo banco de dados SQLite; os arquivos auxiliares (por exemplo,
`heartbeat.json` ou `remote-machines.json`) são salvos no diretório de dados
do app.

## Estrutura do repositório

```text
.
├── crates/
│   ├── native-code-core/     Motor Rust sem dependência de UI (provedores, SQLite,
│   │                      Git, arquivos, contas, remoto, inbox, orquestração…)
│   ├── native-code-gpui/     Shell GPUI + workspace Cargo raiz (Cargo.toml/lock)
│   └── mobile-link/       Transporte TLS/QUIC do link mobile
├── vendor/
│   ├── gpui-pre/          GPUI 0.3.9 (snapshot do Zed) com patches locais
│   └── gpui-pre-*/        Backends de plataforma (apple, linux, macos, windows)
├── assets/branding/       Logotipo SVG, ícones ICO/ICNS/PNG e entitlements
├── crates/native-code-gpui/assets/
│                          Ícones, paletas, bundles JS embutidos e licenças
├── scripts/               dev/build-native, check*, hooks, empacotamento, perf
│   ├── editor-tools/      Projeto Node separado para regenerar bundles do editor (npm ci próprio)
│   └── gpui-fork/         Upstream fixado, patches e materializador do fork do GPUI
├── docs/                  Documentação, ADR, guias e licenças de terceiros
├── .github/               Templates de PR e issues (sem workflows)
├── .githooks/             Hook pre-push opcional (CI local)
├── package.json           Scripts Node.js da raiz (o projeto de ferramentas tem seu próprio package.json)
├── LICENSE / NOTICE       Licença MIT e avisos de terceiros
└── CHANGELOG.md           Histórico de alterações
```

Consulte [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) para a responsabilidade
de cada crate e [`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md) para o fluxo de
trabalho.

## Fluxo de trabalho e CI local

- `main` é a branch estável e integrada. `dev` é a branch de desenvolvimento diário.
- As alterações pequenas vão direto para `dev`; os recursos grandes usam
  branches curtas `feat/<scope>` que são integradas à `dev` por meio de PR.
- As integrações e estabilizações são levadas da `dev` para a `main` com um PR que
  usa o template de integração (`.github/PULL_REQUEST_TEMPLATE/integration.md`).
- **Não há GitHub Actions**: as _Actions_ estão desativadas e não existe
  `.github/workflows/`. Todo o CI é local com `npm run check` (ou
  `npm run check:fast` se não houver Rust) e, opcionalmente, o hook
  `npm run hooks:install`.

As regras completas, templates e convenções estão em
[`CONTRIBUTING.md`](CONTRIBUTING.md) e
[`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md).

## Documentação

| Documento | Conteúdo |
| --- | --- |
| [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) | Crates, workspace Cargo, provedores, persistência, empacotamento e dívida técnica. |
| [`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md) | Ambiente, comandos, fluxo de branches, CI local, testes e convenções. |
| [`docs/ROADMAP.md`](docs/ROADMAP.md) | Plano por fases F0–F6 com escopo, critérios de aceitação e estratégia de PRs. |
| [`docs/VERIFICATION.md`](docs/VERIFICATION.md) | Registro honesto do que foi verificado e do que está pendente, com os resultados reais da última execução. |
| [`docs/PROVIDERS.md`](docs/PROVIDERS.md) | Instalação e acesso dos 12 provedores de agentes. |
| [`docs/BOTS.md`](docs/BOTS.md) | Bots: identidade, memória, hábitos, heartbeat e delegação. |
| [`docs/EMAIL.md`](docs/EMAIL.md) | Cliente de e-mail IMAP/SMTP nativo e tools de agente. |
| [`docs/VAULT.md`](docs/VAULT.md) | Vault criptografado: segredos que os agentes usam sem ver. |
| [`docs/RELEASES.md`](docs/RELEASES.md) | Instalador NSIS, feed assinado e auto-update. |
| [`docs/INSTALL.md`](docs/INSTALL.md) | Compilação e instalação a partir do código-fonte por sistema operacional. |
| [`docs/TODOS.md`](docs/TODOS.md) | To-dos nativos: modelo, quadro, ações `todos.*`, threads vinculadas, migração de Notes e screenshots. |
| [`docs/ARTIFACTS.md`](docs/ARTIFACTS.md) | Artifacts nativos: tipos, publicação a partir de threads, cards, visualizador, versões e limites. |
| [`docs/BROWSER.md`](docs/BROWSER.md) | Navegador integrado, tools CDP, PiP, anotações e segurança. |
| [`docs/SANDBOXES.md`](docs/SANDBOXES.md) | Sandboxes na nuvem: provedores, conexão, tools, CLI/MCP e limites. |
| [`docs/LIMITATIONS.md`](docs/LIMITATIONS.md) | Limitações conhecidas da base importada. |
| [`docs/REMOTE_ACCESS.md`](docs/REMOTE_ACCESS.md) | Estado das conexões SSH/host e do link mobile; dívida e plano F4. |
| [`docs/VISUALS.md`](docs/VISUALS.md) | API de visuais interativos para agentes e limites do interpretador. |
| [`docs/MERMAID.md`](docs/MERMAID.md) | Renderização nativa de diagramas Mermaid e seus limites. |
| [`docs/ATTRIBUTION.md`](docs/ATTRIBUTION.md) | Origem do código, o que é mantido e compromissos de licença. |
| [`docs/adr/`](docs/adr/) | Registros de decisões de arquitetura (ADR 0001–0007). |
| [`CONTRIBUTING.md`](CONTRIBUTING.md) | Como contribuir, branches, PRs e revisões. |
| [`SECURITY.md`](SECURITY.md) | Como relatar vulnerabilidades. |
| [`CHANGELOG.md`](CHANGELOG.md) | Alterações por versão. |
| [`NOTICE`](NOTICE) | Avisos de componentes e marcas de terceiros. |
| [`docs/licenses/`](docs/licenses/) | Textos de licenças de terceiros (GPUI Apache-2.0, Mermaid MIT). |
| [`docs/BRANDING.md`](docs/BRANDING.md) | Identidade visual, paleta, recursos e regeneração de ícones. |
| [`docs/GPUI_FORK.md`](docs/GPUI_FORK.md) | Inventário de patches de `vendor/gpui-pre*` e procedimento de atualização. |

## Marca e identidade

A F0 concluiu o rebranding interno de acordo com o
[ADR 0007](docs/adr/0007-nomenclatura-y-datos-native-code.md):

- crates `native-code-core`, `native-code-gpui`, `native-code-mobile-link`;
  binário `native-code` (`native-code.exe` no Windows);
- variáveis de ambiente `NATIVE_CODE_*` (`NATIVE_CODE_DATA_DIR`,
  `NATIVE_CODE_VERSION`, `NATIVE_CODE_UPDATER_*`, `NATIVE_CODE_SIGNING_IDENTITY`,
  provedores e performance);
- app id `ai.esagra.nativecode`, diretório de desenvolvimento
  `Native Code Development` e banco `native-code.db`;
- bundle `Native Code.app`, instalador `NativeCode_*` e textos visíveis
  “Native Code”; `--version` mostra `Native Code <versão>`.

A identidade visual (F1) usa um símbolo próprio `N_`: um N geométrico com
diagonal ciano-azul e cursor de terminal. Os SVG, ícones multirresolução e
paleta estão em [`assets/branding/`](assets/branding/) e
[`docs/BRANDING.md`](docs/BRANDING.md); `npm run branding` regenera os
recursos rasterizados.

Restam coincidências herdadas apenas na allowlist do ADR 0007:
atribuição legal e histórico, compatibilidade explícita de dados/preferências,
componentes e protocolo mobile/host pendentes da F4, comentários de atribuição
do fork do GPUI (F3) e comentários de atribuição nas fontes de
`scripts/editor-tools`. Os bundles regenerados expõem `nativeCode*` e
`NativeArcade` sem nomes globais herdados.

## Atribuição e licença

- Licença **MIT**: veja [`LICENSE`](LICENSE). É mantido o aviso de copyright
  original do Monocode junto ao do Native Code e dos contribuidores.
- Avisos de componentes de terceiros (GPUI/Zed, Mermaid, ícones, bundles do
  editor, receitas de som etc.): [`NOTICE`](NOTICE) e [`docs/licenses/`](docs/licenses/).
- Procedência e compromissos: [`docs/ATTRIBUTION.md`](docs/ATTRIBUTION.md).

O Native Code é um projeto independente e não é afiliado, endossado nem
patrocinado pelos criadores do Monocode nem pelos detentores das marcas
dos agentes que ele pode controlar. Os nomes e logotipos dos provedores são
marcas de seus respectivos detentores.
