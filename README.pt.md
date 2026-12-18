<p align="center">
  <img src="docs/assets/rsia-banner.jpg" alt="RSIAgent" width="100%">
</p>

<h1 align="center">RSIAgent</h1>

<p align="center">
  <b>Runtime de autoaperfeiçoamento recursivo controlado para agentes LLM multidomínio</b><br>
  Não apenas ficar mais forte — aprimorar <b>como</b> ficar mais forte.
</p>

<p align="center">
  <a href="#instalação-rápida-e-primeiros-passos"><img src="https://img.shields.io/badge/instala%C3%A7%C3%A3o-One--URL%20Agent%20Skill-f28c45?style=flat-square" alt="One-URL Agent Install Skill"></a>
  <a href="#roadmap-de-lançamentos-e-portões-por-fase"><img src="https://img.shields.io/badge/vers%C3%A3o-rsia--v1.0--kernel-149954?style=flat-square" alt="Versão"></a>
  <a href="#arquitetura-central-cognição-em-duplo-loop-e-evolução-controlada"><img src="https://img.shields.io/badge/arquitetura-RSI%20duplo%20loop-007ec6?style=flat-square" alt="Arquitetura"></a>
  <a href="#pipeline-em-duas-camadas-fatos--ativos-e-cadeia-de-evolução-de-versões"><img src="https://img.shields.io/badge/plano%20de%20dados-fatos%20%E2%86%94%20ativos-00897b?style=flat-square" alt="Pipeline em duas camadas"></a>
  <a href="#escala-de-autonomia-b0l5"><img src="https://img.shields.io/badge/autonomia-escala%20B0--L5-2e7d32?style=flat-square" alt="Escala de autonomia B0-L5"></a>
  <a href="docs/generated-ledger.md"><img src="https://img.shields.io/badge/registro-verificado%20por%20m%C3%A1quina-e65100?style=flat-square" alt="Registro verificado por máquina"></a>
  <a href="https://acosmi.com"><img src="https://img.shields.io/badge/site-Acosmi-0052d9?style=flat-square" alt="Site"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/licen%C3%A7a-Source--Available%20(Non--Commercial)-4c6ef5?style=flat-square" alt="Licença"></a>
</p>

<p align="center">
  <a href="README.md">English</a> ·
  <a href="README.zh-CN.md">简体中文</a> ·
  <a href="README.zh-TW.md">繁體中文</a> ·
  <a href="README.ja.md">日本語</a> ·
  <a href="README.ko.md">한국어</a> ·
  <a href="README.de.md">Deutsch</a> ·
  <a href="README.fr.md">Français</a> ·
  <a href="README.es.md">Español</a> ·
  <b>Português</b> ·
  <a href="README.ru.md">Русский</a>
</p>

**RSIAgent** é um runtime independente em **Rust** para autoaperfeiçoamento recursivo controlado (Controlled Recursive Self-Improvement Runtime). Ele desacopla **a execução online de tarefas** da **governança offline de autoevolução**: assistentes de código, agentes generalistas e hosts confiáveis (como Claude Code, Cursor, Codex, Antigravity, OpenCode e agentes de negócio personalizados) conectam-se via **stdio MCP, HTTP local e CLI** a um runtime unificado, local-first e de escritor único (`Prepare → Feedback → Proposal → Evaluation → Release → Application`). Sob fronteiras rígidas de papéis, orçamentos-raiz e portões independentes de aceitação, a experiência transforma-se em melhorias duradouras e herdáveis tanto para **habilidades de tarefa (`Skill`)** quanto para **a própria meta-estratégia de melhoria (`Improver`)**. **Concentre-se na sua lógica de negócio — sem reconstruir infraestrutura de autoaperfeiçoamento para cada cenário.**

> **Lançamento atual (2026-12-18):** a tag Stage A-0a [`rsia-v1.0-kernel`](https://github.com/acosmi/RSIAgent/releases/tag/rsia-v1.0-kernel) (`97d4c050`) foi lançada com **4/4 workflows remotos do GitHub Actions CI verdes** (`Rust CI`, `Dependency audit`, `Non-Rust delivery`, `Offline build kit`), construída segundo o plano normativo **v4.7** (`6e0ef9e3...`). Registros verificados por máquina: [docs/generated-ledger.md](docs/generated-ledger.md) · [reports/generated-ledger.json](reports/generated-ledger.json).  
> **Limites explícitos:** `guarantee_tier: default_local_single_tenant` · `host_claims: none (reference_host_structural_only)` · `review_independence: ci_isolated_single_author` · `effect: not_claimed`. O fechamento do kernel não implica certificação de hosts externos em produção (Stage A-0b), ganhos medidos com modelos pagos (Gate 0 / E14–E15) nem memória dinâmica da Fase 2 (`v2.0-memory`).

---

## Instalação rápida e primeiros passos

### 1. Instalação via agente com uma única URL (Recomendada — Configuração completa)

Forneça esta única URL ao seu agente de código (**Antigravity, Claude Code, Cursor, Codex, OpenCode**) para executar automaticamente toda a configuração (pré-verificação, toolchain fixada `1.98.1`, compilação `--locked` a partir de `rsia-v1.0-kernel`, diretório de dados `0700`, configuração stdio MCP ou daemon HTTP local e verificação ao vivo):

```text
https://raw.githubusercontent.com/acosmi/RSIAgent/main/skills/install-rsiagent/SKILL.md
```

- Cópia local no repositório: [skills/install-rsiagent/SKILL.md](skills/install-rsiagent/SKILL.md) (Linux / macOS; inclui opções de espelho `rsproxy.cn` para Rustup + Cargo sparse na China Continental e suporte a espelho customizado `RSIA_REPO_URL` com verificação exata de commit).

### 2. Instalação rápida manual (Linux / macOS)

```bash
git clone https://github.com/acosmi/RSIAgent.git && cd RSIAgent
git checkout --detach rsia-v1.0-kernel
cargo build --release --locked -p rsia
install -d -m 0755 ~/.local/bin && install -m 0755 target/release/rsia ~/.local/bin/rsia
install -d -m 0700 ~/.local/share/rsiagent
```

Conecte via **stdio MCP** (usa a própria cota de modelo do seu agente host, `$0` de custo externo de API):

```json
{
  "mcpServers": {
    "rsiagent": {
      "command": "/ABSOLUTE/HOME/.local/bin/rsia",
      "args": [
        "mcp",
        "--data", "/ABSOLUTE/HOME/.local/share/rsiagent/rsia.sqlite3",
        "--namespace", "default",
        "--actor", "stdio-agent"
      ]
    }
  }
}
```

### 3. Pontos de entrada de CLI e serviço

A CLI (`apps/rsia`) separa estritamente as superfícies de ferramentas do agente das operações autenticadas de gerenciamento e revisão (o bootstrap padrão usa `model_id = "disabled"` e capacidades `ToolOnly`; sem tokens HTTP configurados, o loopback `GET /healthz` retorna `200 {"status":"ok"}`, enquanto `/v1/health` e todas as rotas sensíveis `/v1/*` falham em modo fechado com `503 authentication_not_configured`). Como tanto `rsia mcp` quanto `rsia serve` adquirem um bloqueio exclusivo do sistema operacional (`.rsia.lock`) no diretório `--data`, nunca execute ambos simultaneamente sobre o mesmo diretório:

- `rsia mcp` — executa as quatro ferramentas MCP de agente (`evo_prepare`, `evo_feedback`, `evo_propose`, `evo_inspect`) via **stdio** (`transport-io`) com identidade Agent fixa na inicialização (`--namespace` padrão `default`, `--actor` padrão `stdio-agent`; não aceita tokens de autenticação).
- `rsia serve` — serve a API HTTP local autenticada (`/v1/tools/*`, `/v1/host/*`, `/v1/manage/*`) e sondas padrão de integridade (`--bind` padrão `127.0.0.1:7788`, `--namespace` padrão `default`; informe sempre um caminho dentro de um diretório dedicado `0700` em vez de apenas o nome do arquivo; lê até 4 variáveis de ambiente de tokens de papel distintos entre si: `RSIA_HTTP_TOKEN`, `RSIA_HOST_TOKEN`, `RSIA_ADMIN_TOKEN`, `RSIA_EVALUATOR_TOKEN`, cada um com `16..=4096` bytes):
  - `GET /healthz` — checagem de vivacidade sem autenticação nem efeitos colaterais, estritamente fail-closed para pares loopback (`403` caso contrário; ignora cabeçalhos de encaminhamento; retorna `503 shutting_down` durante o dreno gracioso de `SIGINT`/`SIGTERM`).
  - `GET /v1/health` — endpoint de status autenticado (`Agent | Host | Admin | Evaluator`) e somente leitura que retorna `version`, `git_sha`, os 7 `schema_digests` congelados, `guarantee_tier`, `capability_level`, `host_claims`, `bank_epoch_id` e `enabled_capabilities`.
- `rsia manage <operation>` — envia ou inspeciona trabalhos autenticados de gerenciamento e evolução (`--url` padrão `http://127.0.0.1:7788`; lê `RSIA_MANAGEMENT_TOKEN` do ambiente; suporta `--request-file` e `--job-id`).
- `rsia review --kind <typed_candidate|stage_fact|formal_report> --id <id> [--detail metadata|exact]` — inspeciona candidatos armazenados, fatos de estágio e relatórios formais pelo canal de revisão autenticado somente leitura `Role::Admin` (lê `RSIA_MANAGEMENT_TOKEN`, correspondente a `RSIA_ADMIN_TOKEN`).

### 4. Loop host alvo em 7 passos

1. **Iniciar o runtime** — executar o RSIAgent por stdio MCP (`rsia mcp`) ou HTTP local (`rsia serve`) e validar prontidão via handshake MCP ou `/healthz` & `/v1/health`.  
2. **Prepare** — enviar objetivo da tarefa + capacidades do host → receber um snapshot com versão travada das habilidades ativas.  
3. **Executar tarefa** — executar a tarefa dentro do seu agente host sem bloqueio do caminho de evolução.  
4. **Feedback** — reportar resultado e classe de falha (raciocínio, conhecimento de domínio, uso de ferramentas etc.).  
5. **Proposal** — falhas aprendíveis geram candidatos limitados com evidências, limites de aplicabilidade e contraexemplos.  
6. **Evaluate & Release** — aceitação independente por `Evaluator` → `Approved` → `Canary` → `Active`.  
7. **Recibos de aplicação** — execuções subsequentes registram `Returned → Attached → Observed → VerifiedBenefit`.

### 5. Estrutura do repositório

```text
apps/rsia           Entrada de CLI e daemon (serve / mcp / manage / review)
crates/evo-core     Contratos puros de domínio, permissões de papel, máquinas de estado e regras de aceitação
crates/evo-storage  Persistência de escritor único (migrações congeladas 0001..0008), inspeção somente leitura, linhagem e orçamento
crates/evo-engine   Trabalhos de melhoria controlada, avaliação por replay, probe-compose (HS01-04/08) e evolução de candidatos
crates/evo-mcp      Adaptador stdio MCP (ferramentas do agente isoladas das superfícies administrativas)
crates/evo-http     Serviço HTTP local autenticado (/v1/*, /healthz, /v1/health)
skills/             Skill de instalação e configuração por agente em uma URL (skills/install-rsiagent/SKILL.md)
governance/         Tabela de adjudicação humana (decisions.toml) que gera deterministicamente o registro
reports/            Índice derivado de escopo suportado (support-scope.json) e registro de máquina (generated-ledger.json)
scripts/            Verificadores de CI e deriva (gen_ledger.py, check_harness2_v123.py, check_rustsec_gate.py, check_support_scope.py, check_build_inputs.py)
docs/               Registro gerado por máquina (generated-ledger.md), registro de implementação e registros de dependências
```

---

## Arquitetura central: cognição em duplo loop e evolução controlada

Hoje, "melhoria de agentes" normalmente resume-se a prompts improvisados de reflexão ou a bibliotecas de habilidades que só crescem (`Add only`), inflando a latência enquanto injetam instruções ruidosas ou conflitantes (deriva de biblioteca). Inspirado em arquiteturas cognitivas de processo duplo (**Sistema 1 execução rápida + Sistema 2 evolução lenta**), o RSIAgent divide execução em tempo real e evolução recursiva em dois loops com fronteiras distintas de latência e autoridade:

```text
Agentes de tarefa externos / Clientes multi-host (Claude Code / Cursor / Codex / Antigravity / Custom Agents)
        │  stdio MCP · HTTP (/v1/*, /healthz, /v1/health) · CLI
        ▼
┌──────────────────────────────────────────────────────────────────────┐
│ RSIAgent Runtime (Rust) — Um runtime · Plano SQLite escritor único   │
│                                                                      │
│  [Sistema 1 · Loop rápido online]    Prepare ──► Execução da tarefa  │
│                                      ──► Feedback & 4 recibos        │
│                                          (zero bloqueio evolutivo)   │
│                                             │                        │
│                                             ▼ Evidências não confiáv.│
│  [Sistema 2 · Loop lento offline]    Atribuição de falhas aprendíveis│
│                                      ──► Replay / Probe-Compose      │
│                                      ──► Propostas & contraexemplos  │
│                                      ──► Aceitação de Evaluator      │
│                                      ──► Aprovação / Canary / Active │
└──────────────────────────────────────────────────────────────────────┘
```

| Dimensão | Sistema 1: loop online de execução (caminho rápido) | Sistema 2: loop de evolução recursiva controlada (caminho lento) |
| --- | --- | --- |
| **Responsabilidade** | Montar um snapshot limitado de habilidades ativas para o objetivo + capacidades do host e gravar rastros literais | Identificar falhas aprendíveis nos rastros acumulados; gerar, reproduzir, explorar via probe-compose (desativado por padrão), filtrar e avaliar novos candidatos offline |
| **Custo de modelo** | Zero chamadas extras de LLM por padrão (montagem `ToolOnly`); nunca bloqueia o caminho crítico do host | Agendamento assíncrono estritamente limitado por orçamentos-raiz (`Budget`), denominadores completos de falhas e leases recuperáveis |
| **Objetos-alvo** | Snapshot ativo congelado somente leitura + fatos de estágio e recibos append-only | **Skill** versionada (método de tarefa) e **Improver** (JSON de meta-estratégia de melhoria `evo.strategy.v1`) |
| **Fronteira de segurança** | Entradas externas e rastros são tratados estritamente como **dados não confiáveis**, nunca como instruções executáveis ou autoautorização | Aceitação independente de `Evaluator` + aprovação humana / canary / lançamento atômico; candidatos nunca se autoaprovam |

---

## Pipeline em duas camadas Fatos ↔ Ativos e cadeia de evolução de versões

Baseando-se no design de memória de longo horizonte para produtividade e engenharia de software, o RSIAgent evita armazenar resumos vagos ou acúmulos sem poda. Cada rastro alimenta um **pipeline em duas camadas com proveniência bidirecional** e uma **cadeia de evolução de versões**:

### 1. Fatos de estágio literais ↔ Ativos evolutivos com limiar rigoroso

| Camada | O que registra | Política de admissão | Contrato de estrutura e governança |
| --- | --- | --- | --- |
| **Camada de fatos (`StageFact` & recibos)** | O que a execução realmente fez: objetivo, rastro de ferramentas, classe de sucesso/falha, cobertura de truncamento de parâmetros (`HS07`) e recibos de aplicação em 4 estágios | **Retenção literal sem limiar** (registros imutáveis append-only) | Acompanha `Returned → Attached → Observed → VerifiedBenefit`; preserva resultados positivos e negativos |
| **Camada de ativos (`Skill` & `Improver`)** | Abordagens reutilizáveis para futuras tarefas (**Skill**) e meta-estratégias para futuros refinamentos (**Improver**) | **Admissão filtrada de alto limiar** (exige checagens de contraexemplos e avaliação independente) | **Skill**: habilidade textual focada (evidência + limite de aplicabilidade + contraexemplo)<br>**Improver**: JSON de estratégia evolutiva (`evo.strategy.v1`) que rege como a experiência é refinada, filtrada e aceita |

- **Proveniência bidirecional e revogação em cascata**: cada candidato derivado (`Skill` ou `Improver`) e observação do histórico de otimização (`HS04`) é vinculado criptográfica e relacionalmente aos seus fatos de estágio e IDs de evidência a montante. Caso uma evidência a montante seja contaminada ou revogada, o runtime propaga a revogação e limpeza nos ativos derivados para manter o estado auditável e recuperável.
- **Manutenção de ciclo de vida completo (não "Add Only")**: habilidades são candidatos versionados com ciclo de vida completo. O RSIAgent rastreia a contribuição real via recibos `Application`, impõe tetos de capacidade por claim e por instância, limita habilidades ativas por snapshot `Prepare` e aposenta ativos de baixa utilidade com base na utilidade medida, não na idade.

### 2. Por que uma cadeia de evolução e contraexemplos importam (Resumos ≠ Aprendizado)

Em programação de longo prazo e uso complexo de ferramentas, resumos em texto simples inevitavelmente perdem **tentativas revertidas**, **trajetórias negativas** e **revisões intermediárias que não existem mais no `HEAD`**. O RSIAgent impõe linhagem evolutiva exata:

- **Edições atômicas limitadas e cadeia de estados**: candidatos progridem por `Proposed → Validated → AcceptancePassed → Approved → Canary → Active` (além de `Retired / Rejected / Revoked`), preservando o diff exato, anotações de hipótese por edição (`HS03`) e a justificativa de cada revisão em vez de sobrescrever o histórico.
- **Contraexemplos de primeira classe**: toda proposta de habilidade deve declarar limites explícitos de aplicabilidade e contraexemplos para que execuções futuras saibam *quando aplicar* e *quando não aplicar* um método.
- **Recursão estrutural vs. recursão efetiva**: modificar o mecanismo de melhoria (**Recursão estrutural**) é acompanhado separadamente da prova de que o novo `Improver` gera habilidades sucessoras de maior utilidade sob o mesmo orçamento, em tarefas de generalização retidas (held-out) e sem regressão em tarefas já resolvidas (**Recursão efetiva**).

---

## Escala de autonomia (`B0–L5`)

Estes níveis classificam **quem controla as decisões de melhoria e a profundidade evolutiva**, e não o QI bruto do modelo base:

| Nível | Nome | Em termos do RSIAgent |
| --- | --- | --- |
| **B0** | Correção intratarefa | Corrige apenas a saída atual — sem candidato persistente entre sessões |
| **L1** | Autonomia de execução | Aplica atualizações duradouras prescritas por humanos (habilidades ou patches de política) dentro de limites governados |
| **L2** | Autonomia estratégica | Escolhe entre métodos de melhoria permitidos (`evo.strategy.v1` Improver) |
| **L3** | Aquisição de experiência | Decide o que aprender ou praticar em seguida a partir das classes de falha de `Feedback` e do estado do aprendiz |
| **L4** | Adaptação ao ambiente | Ajusta-se continuamente a partir dos recibos `Application` de quatro estágios (`Attached → Observed → VerifiedBenefit`) |
| **L5** | Meta-melhoria recursiva | Evolui o **próprio Improver** — como a experiência é refinada, filtrada e aceita — e herda esse procedimento nas gerações seguintes |

---

## Princípios de engenharia da evolução controlada

**Um loop estrutural fechado, evidência independente de benefício e um produto implantável com segurança são três portões independentes — nenhum substitui os demais.**

1. **Um runtime, plano de dados de escritor único, isolamento multi-host**  
   Um escritor único no diretório compartilhado (`.max_connections(1)` + `WAL` + `synchronous=FULL` + arquivo de lock) serializa mutações persistentes, emparelhado com um leitor SQLite somente leitura seguro para inspeção. O acesso é isolado por `namespace`, `actor` e cinco papéis explícitos (`Agent` / `Host` / `Evaluator` / `Admin` / `Worker`).
2. **Experiência precisa provar utilidade real a jusante**  
   O runtime separa os recibos `Returned → Attached → Observed → VerifiedBenefit`, combina evidências positivas e negativas com contraexemplos preservados e rejeita autorrelatos do modelo como prova de aprendizado.
3. **Previsões devem enfrentar a realidade held-out (rejeição precoce permitida, aprovação precoce proibida)**  
   Replay histórico e simulação offline servem apenas para triagem limitada de candidatos. Benefício formal exige avaliação independente sobre âncoras fixas de proteção e tarefas held-out rotativas sob restrições de amostra mínima, piso de ganho, teto de regressão e relação de custo total.
4. **A evolução nunca contorna a governança**  
   Orçamentos-raiz, recuperação de leases, aprovação humana e lançamento atômico regem cada transição de estado. Candidatos restringem-se a texto evolutivo e JSON `evo.strategy.v1` — nunca código executável arbitrário, autopublicação sem supervisão ou chamadas pagas de modelo sem orçamento.

---

## Roadmap de lançamentos e portões por fase

O RSIAgent segue marcos estritamente controlados por evidências sob a camada de garantia `default_local_single_tenant` (recursos corporativos multi-tenant estão fora do escopo atual v1.0–v2.1):

| Marco / Tag | Fase | Status | Escopo e portão rígido |
| --- | --- | --- | --- |
| **`rsia-v1.0-kernel`** | **A-0a** | **Lançado (`97d4c050`, 4/4 CI remota verde)** | Kernel de evolução controlada Fase-1, migrações congeladas `0001..0008`, `pending_recheck = 0`, 5 itens de capacidade fechados, `HS01–HS04 / HS07 / HS08`, `V121–V123.a/b/c`, `/healthz` & `/v1/health`, registro gerado por máquina + portões CI de deriva e exceções RustSec (`host_claims: none`, `R1: ci_isolated_single_author`). |
| **Certif. hosts externos** | **A-0b** | Próximo (trilha de 2 semanas, não bloqueante) | Verificação ao vivo de hosts externos (ex.: Codex / Claude Code) com fixação de versão/binário/capacidades e expiração por deriva (`60d stale / 90d blocked`). |
| **Falsificação de valor** | **Gate 0** | Próximo (Go/No-Go rígido antes da Fase 2) | Teste controlado com modelos reais e mesmo orçamento (`Mem-Min` vs `No-Mem-Matched`, teto rígido `$450`) com regras sequenciais de parada pré-registradas antes de iniciar a Fase 2. |
| **`rsia-v2.0-memory`** | **A-1 / A-2** | Condicionado ao Gate 0 | Substrato de memória dinâmica da camada padrão (`0009`), `PrepareV2`, slot de memória em runtime, promoção de escopo por chave natural, `rsia-checkpoint` e simulação determinística com 10k seeds (DST). |
| **`rsia-v2.1-evolved`** | **A-3** | Condicionado à A-2 | Reavaliação por ablação leave-one-out de experiência condicional → habilidade candidata e SLA formal de rollback (`POST /v1/formal/release.rollback`). |

---

## Base de pesquisa e referências de engenharia

Fundamentado no **Plano normativo de implementação de engenharia RSIAgent v4.7**, este repositório avança uma implementação independente clean-room em Rust informada pelos seguintes artigos científicos e sistemas públicos de referência:

- **[Dream-RSI: Recursive Self-Improvement through Evolving Worlds](https://arxiv.org/pdf/2609.14858v1)** *(Artigo)*  
  [arXiv:2609.14858 · v1](https://arxiv.org/pdf/2609.14858v1): inspira o desacoplamento geração–exploração, replay de exploração histórica, simulação offline ("dreaming") e filtragem de estratégias.  
  Instituições: Google, Google DeepMind, University of Maryland (UMD), University of Virginia (UVA); autores incluem Tong Zheng, Zheng Zhang et al.

- **[The Last AI Built by Humans: Toward Genuine Recursive Self-Improvement](https://arxiv.org/pdf/2609.11873v2)** *(Artigo)*  
  [arXiv:2609.11873 · v2](https://arxiv.org/pdf/2609.11873v2): inspira a taxonomia de autonomia RSI B0–L5, a aquisição de experiência condicionada ao estado do aprendiz (L3) e a herança intergeracional e metarrefinamento do procedimento de melhoria (L5).  
  Instituições: Shanghai Jiao Tong University, Theseus Labs, Tsinghua University, ByteDance, ModelBest, Xiaohongshu, Shanghai AI Lab, Humanlaya, Agent-Native Research Lab, Frontis.AI; autores incluem Zhiyuan Liu, Bowen Zhou, Guoliang Li, Fan Wu et al.

- **[Memory Beyond Recall](https://arxiv.org/abs/2606.09483) & [Tencent-Hunyuan/Hy-Memory](https://github.com/Tencent-Hunyuan/Hy-Memory)** *(Artigo e sistema público de referência)*  
  [arXiv:2606.09483](https://arxiv.org/abs/2606.09483) (EMNLP 2026) e [Hy-Memory / MemHub](https://github.com/Tencent-Hunyuan/Hy-Memory) da Tencent Hunyuan: inspiram a divisão cognitiva Sistema 1 / Sistema 2, o pipeline em duas camadas `Session Fact ↔ Reusable Experience` com proveniência bidirecional, a filosofia diff-chain de evolução de versões para trajetórias de código e o modelo de runtime local-first de escritor único multi-host.

- **[Harness²](https://arxiv.org/abs/2610.14224v1) & [google-research/harness2](https://github.com/google-research/harness2/tree/1cfe254e8d25b15f37048c3730134686abe60335)** *(Artigo e sistema público de referência, commit fixado `1cfe254e`, Apache-2.0)*  
  Inspira os mecanismos clean-room de Fase 1 `HS01` (opt-in `development.probe_compose`), `HS02` (diversidade limitada de propostas irmãs), `HS03` (anotações de hipótese por edição), `HS04` (vínculos de proveniência/incerteza em `OptimizationHistory`), `HS07` (contabilidade de truncamento de parâmetros) e `HS08` (contabilidade de orçamento-raiz em 4 estágios com denominadores completos de falha), verificados por `V121–V123` (`HS05` / `HS06` permanecem excluídos na Fase 1). Números de artigos/README externos e execuções de demonstração são estritamente excluídos das evidências e limiares do RSIAgent.

- **[RSI-Harness](https://github.com/CosmosMind-ai/RSI-Harness/tree/33c4f8dfac4359987f2e814e187de67c332498de)** (commit fixado `33c4f8df`) & **[Microsoft SkillOpt](https://github.com/microsoft/SkillOpt/tree/79124b37e9a6371e13b753f8bcd7adb1e493ade1)** (commit fixado `79124b37`)  
  Inspiram o gerenciamento versionado de ativos, destilação de experiência histórica, atribuição de trajetórias e refinamento limitado de habilidades; runtimes externos não são transplantados em bloco nem seus benchmarks são reivindicados como prova de efeito para este repositório.

---

## Rota de verificação e limites de escopo

Os **portões escalonados G0–G5** e as **famílias de cenários de verificação V001–V123** avançam escopo por escopo: começando por tarefas de localização de prioridade de configuração ponta a ponta, expandindo para replay histórico, probe-compose e conformidade de proveniência (`V121–V123`), aprendizado curricular, experimentos controlados de meta-melhoria L5, compatibilidade multi-host, recuperação de falhas e segurança de implantação.

Este repositório é um **runtime e superfície de contratos**, não uma base de treinamento de pesos de modelo nem uma reprodução oficial dos artigos ou repositórios citados. Agradecemos aos respectivos pesquisadores e colaboradores da comunidade.

**Presente nesta árvore (Stage A-0a / fechamento do kernel `rsia-v1.0-kernel`):**

- Crates do workspace `evo-core`, `evo-storage`, `evo-engine`, `evo-mcp`, `evo-http` e a CLI `rsia` (`serve` / `mcp` / `manage` / `review`)
- Esquema SQLite Fase-1 congelado (`0001, 0002, 0004, 0005, 0006, 0007, 0008`; sem `0003`, sem Fase-2 `0009`), persistência de escritor único, inspeção SQLite segura somente leitura, registro de gerenciamento de fonte única, portões fail-closed de relógio e proveniência de reparo (`§7.2.3`) e contabilidade de capacidade fechada em todos os escopos `CapacityItem` (zero produtores fictícios)
- Mecanismos `Harness²` de Fase 1 (`HS01` opt-in `development.probe_compose.{enable,disable}`, `HS02`, `HS03`, `HS04`, `HS07`, `HS08`) com suítes automatizadas `V121`, `V122.a–g` e dupla trilha Python + Rust `V123.a/b/c`
- `GET /healthz` sem efeitos colaterais e `GET /v1/health` autenticado sem escrita com dreno gracioso de desligamento
- Registro determinístico gerado por máquina (`governance/decisions.toml` + `scripts/gen_ledger.py` → `docs/generated-ledger.md` & `reports/generated-ledger.json`), `pending_recheck = 0`, `open_pr_records = 0`, e portões CI `ledger-drift-check` / `V123` / `check_rustsec_gate` / checksums de migração
- Toolchain fixada, entradas de build travadas, registro de entrega não-Rust, proveniência travada de licenças de dependências (zero copyleft) e guardas revisados de licença do projeto

**Explicitamente não reivindicado (em 2026-12-18):**

- Certificação ao vivo de hosts externos (Codex / Claude Code; fatias externas `E06` e `E16.4` permanecem `blocked_or_waived` até Stage A-0b; `host_claims = "none (reference_host_structural_only)"`)
- Segunda aceitação humana independente (`review_independence = "ci_isolated_single_author"`)
- Experimentos ao vivo com modelos pagos, ganhos medidos de recursão efetiva ou resultados empíricos Gate 0 / `E14` / `E15` (`effect = not_claimed`; orçamento monetário padrão é `0`)
- Garantias corporativas multi-tenant (`guarantee_tier = "default_local_single_tenant"`) ou recursos de memória dinâmica Fase-2 (`0009` / `PrepareV2` / `v2.0-memory`)
- Escritores de produção conectados para `repair_template.register` / `direction_hint.register` (`400 management_operation_not_wired`), `HS05` / `HS06` (excluídos na Fase 1), ou aprovação/canary/`Active` em produção apoiados por avaliação não produtiva

---

## Licença

O RSIAgent tem código-fonte disponível sob uma licença não comercial voltada à pesquisa e à comunidade (`source_available_personal_noncommercial_free`). O arquivo raiz [`LICENSE`](LICENSE) rege todas as concessões: aprendizado pessoal, pesquisa acadêmica e científica, uso educacional, benchmarking e avaliação técnica interna não comercial (por indivíduos, universidades, instituições de pesquisa, entidades sem fins lucrativos ou equipes de engenharia) são gratuitos; forks open-source, artefatos de reprodução acadêmica e compartilhamento comunitário não comercial de modificações são permitidos desde que mantidos o aviso original de direitos autorais e o arquivo [`LICENSE`](LICENSE); implantar o RSIAgent em operações comerciais de produção, oferecê-lo como serviço cloud/SaaS pago ou gerenciado, ou incorporá-lo/distribuí-lo em produtos comerciais ou serviços geradores de receita requer autorização prévia por escrito da Acosmi ([fushihua@acosmi.com](mailto:fushihua@acosmi.com), [https://acosmi.com](https://acosmi.com)). Licenças e avisos de terceiros permanecem aplicáveis ao respectivo material. Os crates do workspace permanecem não publicados.
