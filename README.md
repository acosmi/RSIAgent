<p align="center">
  <img src="docs/assets/rsia-banner.jpg" alt="RSIAgent" width="100%">
</p>

<h1 align="center">RSIAgent</h1>

<p align="center">
  <b>Controlled Recursive Self-Improvement Runtime for Cross-Domain LLM Agents</b><br>
  Not only get stronger — improve <b>how</b> you get stronger.
</p>

<p align="center">
  <a href="#quick-install--get-started"><img src="https://img.shields.io/badge/install-One--URL%20Agent%20Skill-f28c45?style=flat-square" alt="One-URL Agent Install Skill"></a>
  <a href="#release-roadmap--gated-progression"><img src="https://img.shields.io/badge/release-rsia--v1.0--kernel-149954?style=flat-square" alt="Release"></a>
  <a href="#core-architecture-dual-loop-cognition--controlled-evolution"><img src="https://img.shields.io/badge/architecture-dual--loop%20RSI-007ec6?style=flat-square" alt="Architecture"></a>
  <a href="#two-layer-fact--asset-pipeline--version-evolution-chain"><img src="https://img.shields.io/badge/data_plane-fact%20%E2%86%94%20asset%20pipeline-00897b?style=flat-square" alt="Two-Layer Pipeline"></a>
  <a href="#autonomy-ladder-b0l5"><img src="https://img.shields.io/badge/autonomy-B0--L5%20ladder-2e7d32?style=flat-square" alt="Autonomy Ladder"></a>
  <a href="docs/generated-ledger.md"><img src="https://img.shields.io/badge/ledger-machine--generated-e65100?style=flat-square" alt="Machine-Generated Ledger"></a>
  <a href="https://acosmi.com"><img src="https://img.shields.io/badge/website-Acosmi-0052d9?style=flat-square" alt="Website"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Source--Available%20(Non--Commercial)-4c6ef5?style=flat-square" alt="License"></a>
</p>

<p align="center">
  <b>English</b> ·
  <a href="README.zh-CN.md">简体中文</a> ·
  <a href="README.zh-TW.md">繁體中文</a> ·
  <a href="README.ja.md">日本語</a> ·
  <a href="README.ko.md">한국어</a> ·
  <a href="README.de.md">Deutsch</a> ·
  <a href="README.fr.md">Français</a> ·
  <a href="README.es.md">Español</a> ·
  <a href="README.pt.md">Português</a> ·
  <a href="README.ru.md">Русский</a>
</p>

**RSIAgent** is an independent **Rust** controlled recursive self-improvement runtime. It decouples **online task execution** from **offline self-evolution governance**: coding assistants, general-purpose agents, and trusted hosts (such as Claude Code, Cursor, Codex, Antigravity, OpenCode, and custom business agents) connect over **stdio MCP, local HTTP, and CLI** into a unified, local-first single-writer runtime (`Prepare → Feedback → Proposal → Evaluation → Release → Application`). Under strict role boundaries, root budgets, and independent acceptance gates, experience turns into lasting, inheritable improvements to both **task skills (`Skill`)** and **the meta-improvement strategy itself (`Improver`)**. **Focus on your business logic — without rebuilding self-improvement infrastructure for every scenario.**

> **Current Release (2026-12-18):** Stage A-0a tag [`rsia-v1.0-kernel`](https://github.com/acosmi/RSIAgent/releases/tag/rsia-v1.0-kernel) (`97d4c050`) is released with **4/4 remote GitHub Actions CI workflows green** (`Rust CI`, `Dependency audit`, `Non-Rust delivery`, `Offline build kit`), built against normative plan **v4.7** (`6e0ef9e3...`). Machine verification ledgers: [docs/generated-ledger.md](docs/generated-ledger.md) · [reports/generated-ledger.json](reports/generated-ledger.json).  
> **Explicit Boundaries:** `guarantee_tier: default_local_single_tenant` · `host_claims: none (reference_host_structural_only)` · `review_independence: ci_isolated_single_author` · `effect: not_claimed`. Kernel closure does not imply live external host certification (Stage A-0b), measured paid-model gains (Gate 0 / E14–E15), or Phase-2 dynamic memory (`v2.0-memory`).

---

## Quick Install & Get Started

### 1. One-URL Agent Install (Recommended — Full End-to-End Setup)

Give your coding agent (**Antigravity, Claude Code, Cursor, Codex, OpenCode**) this single URL to run the full setup automatically (preflight, pinned `1.98.1` toolchain, `--locked` build from `rsia-v1.0-kernel`, `0700` data directory, stdio MCP or HTTP daemon config, and live verification):

```text
https://raw.githubusercontent.com/acosmi/RSIAgent/main/skills/install-rsiagent/SKILL.md
```

- Local repository copy: [skills/install-rsiagent/SKILL.md](skills/install-rsiagent/SKILL.md) (Linux / macOS; includes Mainland China `rsproxy.cn` Rustup + Cargo sparse mirror options and custom `RSIA_REPO_URL` mirror support with exact commit verification).

### 2. Manual Quick Install (Linux / macOS)

```bash
git clone https://github.com/acosmi/RSIAgent.git && cd RSIAgent
git checkout --detach rsia-v1.0-kernel
cargo build --release --locked -p rsia
install -d -m 0755 ~/.local/bin && install -m 0755 target/release/rsia ~/.local/bin/rsia
install -d -m 0700 ~/.local/share/rsiagent
```

Connect via **stdio MCP** (uses your host agent's own model quota, \$0 external API cost):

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

### 3. CLI & Service Entry Points

The CLI (`apps/rsia`) strictly separates agent tool surfaces from authenticated management and review operations (default bootstrap uses `model_id = "disabled"` and `ToolOnly` capabilities; without configured HTTP tokens, loopback `GET /healthz` returns `200 {"status":"ok"}` while `/v1/health` and all `/v1/*` sensitive routes fail closed with `503 authentication_not_configured`). Because `rsia mcp` and `rsia serve` acquire an exclusive OS lock (`.rsia.lock`) on the `--data` directory, never run both against the same directory simultaneously:

- `rsia mcp` — runs the four agent MCP tools (`evo_prepare`, `evo_feedback`, `evo_propose`, `evo_inspect`) over **stdio** (`transport-io`) with a startup-fixed Agent identity (`--namespace` defaults to `default`, `--actor` to `stdio-agent`; takes no auth tokens).
- `rsia serve` — serves the authenticated local HTTP API (`/v1/tools/*`, `/v1/host/*`, `/v1/manage/*`) and standard health probes (`--bind` defaults to `127.0.0.1:7788`, `--namespace` to `default`; always pass a path inside a dedicated `0700` directory rather than a bare filename; reads up to 4 mutually distinct role-token env vars `RSIA_HTTP_TOKEN`, `RSIA_HOST_TOKEN`, `RSIA_ADMIN_TOKEN`, `RSIA_EVALUATOR_TOKEN`, each `16..=4096` bytes):
  - `GET /healthz` — zero-side-effect unauthenticated liveness check, strictly fail-closed to loopback peers (`403` otherwise; ignores forwarding headers; returns `503 shutting_down` during `SIGINT`/`SIGTERM` drain).
  - `GET /v1/health` — authenticated (`Agent | Host | Admin | Evaluator`) zero-write status endpoint returning `version`, `git_sha`, the 7 frozen `schema_digests`, `guarantee_tier`, `capability_level`, `host_claims`, `bank_epoch_id`, and `enabled_capabilities`.
- `rsia manage <operation>` — submits or inspects authenticated management and evolution jobs (`--url` defaults to `http://127.0.0.1:7788`; reads `RSIA_MANAGEMENT_TOKEN` from the environment; supports `--request-file` and `--job-id`).
- `rsia review --kind <typed_candidate|stage_fact|formal_report> --id <id> [--detail metadata|exact]` — inspects stored candidates, stage facts, and formal reports over the authenticated `Role::Admin` read-only review path (reads `RSIA_MANAGEMENT_TOKEN`, matching `RSIA_ADMIN_TOKEN`).

### 4. Target 7-Step Host Loop

1. **Start Runtime** — run RSIAgent over stdio MCP (`rsia mcp`) or local HTTP (`rsia serve`), and verify readiness via the MCP handshake or `/healthz` & `/v1/health`.  
2. **Prepare** — submit task goal + host capabilities → receive a version-locked active skill snapshot.  
3. **Execute Task** — run the task inside your host agent without evolution-path blocking.  
4. **Feedback** — report outcome and failure class (reasoning, domain knowledge, tool-use, etc.).  
5. **Proposal** — learnable failures produce bounded candidates with evidence, applicability bounds, and counterexamples.  
6. **Evaluate & Release** — independent `Evaluator` acceptance → `Approved` → `Canary` → `Active`.  
7. **Application Receipts** — subsequent runs record `Returned → Attached → Observed → VerifiedBenefit`.

### 5. Repository Layout

```text
apps/rsia           CLI & daemon entry (serve / mcp / manage / review)
crates/evo-core     Pure domain contracts, role permissions, state machines & acceptance rules
crates/evo-storage  Single-writer persistence (frozen 0001..0008), read-only inspection, lineage & budget ledger
crates/evo-engine   Controlled improvement jobs, replay evaluation, probe-compose (HS01-04/08) & candidate evolution
crates/evo-mcp      stdio MCP adapter (agent tools isolated from management surfaces)
crates/evo-http     Authenticated local HTTP service (/v1/*, /healthz, /v1/health)
skills/             One-URL Agent installation & setup skill (skills/install-rsiagent/SKILL.md)
governance/         Human adjudication table (decisions.toml) driving deterministic ledger generation
reports/            Derived support-scope index (support-scope.json) & machine ledger (generated-ledger.json)
scripts/            Verification & CI drift checkers (gen_ledger.py, check_harness2_v123.py, check_rustsec_gate.py, check_support_scope.py, check_build_inputs.py)
docs/               Machine-generated ledger (generated-ledger.md), implementation ledger & dependency registers
```

---

## Core Architecture: Dual-Loop Cognition & Controlled Evolution

Today, “agent improvement” usually means ad-hoc reflection prompts or a skill library that only grows (`Add only`) — inflating latency while injecting noisy or conflicting instructions (library drift). Inspired by dual-process cognitive architectures (**System 1 fast execution + System 2 slow evolution**), RSIAgent splits runtime execution and recursive evolution into two loops with distinct latency and authority boundaries:

```text
External Task Agents / Multi-Host Clients (Claude Code / Cursor / Codex / Antigravity / Custom Agents)
        │  stdio MCP · HTTP (/v1/*, /healthz, /v1/health) · CLI
        ▼
┌──────────────────────────────────────────────────────────────────────┐
│ RSIAgent Runtime (Rust) — One Runtime · Single-Writer SQLite Plane   │
│                                                                      │
│  [System 1 · Online Fast Loop]  Prepare Snapshot ──► Task Execution  │
│                                 ──► Feedback & 4-Stage Application   │
│                                     Receipts (zero evolution block)  │
│                                           │                          │
│                                           ▼ Untrusted evidence store │
│  [System 2 · Offline Slow Loop] Learnable Failure Attribution        │
│                                 ──► Replay / Probe-Compose (opt-in)  │
│                                 ──► Proposal & Counterexamples       │
│                                 ──► Independent Evaluator Acceptance │
│                                 ──► Approval / Canary / Active       │
└──────────────────────────────────────────────────────────────────────┘
```

| Dimension | System 1: Online Task Execution Loop (Fast Path) | System 2: Controlled Recursive Evolution Loop (Slow Path) |
| --- | --- | --- |
| **Responsibility** | Assemble a bounded active skill snapshot for the task goal + host capabilities, and record verbatim execution traces | Identify learnable failures from accumulated traces; generate, replay, probe-compose (default OFF), filter, and evaluate new candidates offline |
| **Model Overhead** | Zero extra LLM calls by default (`ToolOnly` snapshot assembly); never blocks the host's critical path | Asynchronous job scheduling strictly bounded by root budgets (`Budget`), complete failure denominators, and recoverable leases |
| **Target Objects** | Frozen read-only active snapshot + append-only stage facts and receipts | Versioned **Skill** (task method) and **Improver** (`evo.strategy.v1` meta-improvement strategy JSON) |
| **Safety Boundary** | External inputs and traces are treated strictly as **untrusted data**, never executable instructions or self-authorization | Independent `Evaluator` acceptance + human approval / canary / atomic release; candidates never self-approve |

---

## Two-Layer Fact ↔ Asset Pipeline & Version-Evolution Chain

Drawing on long-horizon productivity and software-engineering memory design, RSIAgent avoids storing vague summaries or unpruned skill dumps. Every task trace feeds a **two-layer pipeline with bidirectional provenance** and a **version-evolution chain**:

### 1. Verbatim Stage Facts ↔ Thresholded Evolvable Assets

| Layer | What It Records | Admission Policy | Structure & Governance Contract |
| --- | --- | --- | --- |
| **Fact Layer (`StageFact` & Receipts)** | What the run actually did: goal, tool trace, success/failure class, parameter-truncation coverage (`HS07`), and four-stage application receipts | **Zero-threshold verbatim retention** (append-only immutable records) | Tracks `Returned → Attached → Observed → VerifiedBenefit`; preserves both positive and negative outcomes |
| **Asset Layer (`Skill` & `Improver`)** | Reusable approaches for future tasks (**Skill**) and meta-strategies for future refinement (**Improver**) | **High-threshold gated admission** (must pass counterexample checks & independent evaluation) | **Skill**: narrow text skill (evidence + applicability boundary + counterexample)<br>**Improver**: evolvable strategy JSON (`evo.strategy.v1`) governing how experience is refined, filtered, and accepted |

- **Bidirectional Provenance & Cascading Revocation**: Every derived candidate (`Skill` or `Improver`) and optimization history observation (`HS04`) is cryptographically and relationally bound to its upstream stage facts and evidence IDs. If upstream evidence is tainted or revoked, the runtime cascades revocation and cleanup across derived assets so active state remains auditable and recoverable.
- **Full-Lifecycle Skill Maintenance (Not “Add Only”)**: Skills are versioned candidates with a full lifecycle. RSIAgent tracks downstream contribution via `Application` receipts, enforces per-claim and instance capacity ceilings, caps active skills per `Prepare` snapshot, and prunes or retires low-utility assets based on measured usefulness rather than age.

### 2. Why a Version-Evolution Chain & Counterexamples Matter (Summaries ≠ Learning)

In long-horizon coding and complex tool use, plain text summaries inevitably drop **reverted attempts**, **negative trajectories**, and **intermediate revisions no longer present at `HEAD`**. RSIAgent enforces exact evolutionary lineage:

- **Bounded Atomic Edits & State Evolution Chain**: Candidates progress through `Proposed → Validated → AcceptancePassed → Approved → Canary → Active` (plus `Retired / Rejected / Revoked`), preserving the exact diff, per-edit hypothesis annotations (`HS03`), and rationale of each revision rather than overwriting history in place.
- **First-Class Counterexamples**: Every skill proposal must state explicit applicability boundaries and counterexamples so future runs know both *when to apply* and *when not to apply* a method.
- **Structural vs. Effective Recursion**: Modifying the improvement mechanism (**Structural Recursion**) is tracked separately from proving that the new `Improver` produces higher-utility successor skills under equal budget, held-out generalization tasks, and non-regression checks on previously solved work (**Effective Recursion**).

---

## Autonomy Ladder (`B0–L5`)

These levels score **who controls improvement decisions and evolutionary depth**, not raw base-model IQ:

| Level | Name | In RSIAgent Terms |
| --- | --- | --- |
| **B0** | Intra-task correction | Fix the current output only — no lasting cross-session candidate |
| **L1** | Execution autonomy | Apply human-prescribed lasting updates (skills or policy patches) within governed bounds |
| **L2** | Strategy autonomy | Choose among allowed improvement methods (`evo.strategy.v1` Improver) |
| **L3** | Experience acquisition | Decide what to learn or practice next from `Feedback` failure classes and learner state |
| **L4** | Environment adaptation | Continuously adjust from four-stage `Application` receipts (`Attached → Observed → VerifiedBenefit`) |
| **L5** | Recursive meta-improvement | Evolve the **Improver itself** — how experience is refined, filtered, and accepted — and inherit that procedure in subsequent generations |

---

## Engineering Principles of Controlled Evolution

**A closed structural loop, independent benefit evidence, and a safely deployable product are three independent gates — none substitutes for the others.**

1. **One Runtime, Single-Writer Data Plane, Multi-Host Isolation**  
   A shared data-directory single writer (`.max_connections(1)` + `WAL` + `synchronous=FULL` + lock file) serializes persistent mutations, paired with a safe read-only SQLite reader for inspection. Access is isolated by `namespace`, `actor`, and five explicit roles (`Agent` / `Host` / `Evaluator` / `Admin` / `Worker`).
2. **Experience Must Prove Real Downstream Utility**  
   The runtime separates `Returned → Attached → Observed → VerifiedBenefit` receipts, combines positive and negative evidence with preserved counterexamples, and rejects model self-reports as proof of learning.
3. **Predictions Must Face Held-Out Reality (Early Reject Allowed, Early Approve Forbidden)**  
   Historical replay and offline simulation serve bounded candidate screening only. Formal benefit requires independent evaluation across fixed protection anchors and rotated held-out tasks under min-sample, gain-floor, regression-cap, and full cost-ratio constraints.
4. **Evolution Never Bypasses Governance**  
   Root budgets, lease recovery, human approval, and atomic release govern every state transition. Candidates are restricted to evolvable text and `evo.strategy.v1` JSON — never arbitrary executable code, unsupervised auto-publishing, or unbudgeted paid model calls.

---

## Release Roadmap & Gated Progression

RSIAgent follows strict, evidence-gated milestones under the `default_local_single_tenant` guarantee tier (enterprise multi-tenant features are outside the current v1.0–v2.1 scope):

| Milestone / Tag | Stage | Status | Scope & Hard Gate |
| --- | --- | --- | --- |
| **`rsia-v1.0-kernel`** | **A-0a** | **Released (`97d4c050`, 4/4 Remote CI Green)** | Phase-1 controlled evolution kernel, frozen migrations `0001..0008`, `pending_recheck = 0`, 5 capacity items closed, `HS01–HS04 / HS07 / HS08`, `V121–V123.a/b/c`, `/healthz` & `/v1/health`, machine-generated ledger + CI drift & RustSec waiver gates (`host_claims: none`, `R1: ci_isolated_single_author`). |
| **External Host Cert** | **A-0b** | Next (2-week track, non-blocking) | Live external host verification (e.g., Codex / Claude Code) with version/binary/capability pinning and drift expiry (`60d stale / 90d blocked`). |
| **Value Falsification** | **Gate 0** | Next (Hard Go/No-Go before Phase-2) | Real-model matched-budget controlled test (`Mem-Min` vs `No-Mem-Matched`, `$450` hard cap) with pre-registered group-sequential stop-loss rules before starting Phase-2. |
| **`rsia-v2.0-memory`** | **A-1 / A-2** | Gated by Gate 0 | Default-tier dynamic memory substrate (`0009`), `PrepareV2`, runtime memory slot, natural-key scope promotion, `rsia-checkpoint`, and 10k-seed deterministic simulation (DST). |
| **`rsia-v2.1-evolved`** | **A-3** | Gated by A-2 | Conditional experience → candidate skill leave-one-out ablation re-evaluation and formal rollback SLA (`POST /v1/formal/release.rollback`). |

---

## Research Basis & Engineering References

Grounded in the normative **RSIAgent v4.7 Engineering Implementation Plan**, this repository advances an independent clean-room Rust implementation informed by the following research papers and public engineering references:

- **[Dream-RSI: Recursive Self-Improvement through Evolving Worlds](https://arxiv.org/pdf/2609.14858v1)** *(Paper)*  
  [arXiv:2609.14858 · v1](https://arxiv.org/pdf/2609.14858v1): Informs generation–exploration decoupling, historical exploration replay, offline “dreaming” simulation, and strategy filtering.  
  Institutions: Google, Google DeepMind, University of Maryland (UMD), University of Virginia (UVA); authors include Tong Zheng, Zheng Zhang et al.

- **[The Last AI Built by Humans: Toward Genuine Recursive Self-Improvement](https://arxiv.org/pdf/2609.11873v2)** *(Paper)*  
  [arXiv:2609.11873 · v2](https://arxiv.org/pdf/2609.11873v2): Informs the B0–L5 RSI autonomy taxonomy, learner-state-conditioned experience acquisition (L3), and cross-generation inheritance & meta-refinement of the improvement procedure (L5).  
  Institutions: Shanghai Jiao Tong University, Theseus Labs, Tsinghua University, ByteDance, ModelBest, Xiaohongshu, Shanghai AI Lab, Humanlaya, Agent-Native Research Lab, Frontis.AI; authors include Zhiyuan Liu, Bowen Zhou, Guoliang Li, Fan Wu et al.

- **[Memory Beyond Recall](https://arxiv.org/abs/2606.09483) & [Tencent-Hunyuan/Hy-Memory](https://github.com/Tencent-Hunyuan/Hy-Memory)** *(Paper & Public Reference System)*  
  [arXiv:2606.09483](https://arxiv.org/abs/2606.09483) (EMNLP 2026) and Tencent Hunyuan's [Hy-Memory / MemHub](https://github.com/Tencent-Hunyuan/Hy-Memory): Informs the System 1 / System 2 cognitive division, the two-layer `Session Fact ↔ Reusable Experience` pipeline with bidirectional provenance, the version-evolution diff-chain philosophy for coding trajectories, and the local-first single-writer cross-host runtime model.

- **[Harness²](https://arxiv.org/abs/2610.14224v1) & [google-research/harness2](https://github.com/google-research/harness2/tree/1cfe254e8d25b15f37048c3730134686abe60335)** *(Paper & Public Reference System, pinned commit `1cfe254e`, Apache-2.0)*  
  Informs Phase-1 clean-room mechanisms `HS01` (opt-in `development.probe_compose`), `HS02` (bounded sibling proposal diversity), `HS03` (per-edit hypothesis annotations), `HS04` (provenance/uncertainty bindings on `OptimizationHistory`), `HS07` (parameter-truncation accounting), and `HS08` (4-stage root-budget accounting with complete failure denominators), verified by `V121–V123` (`HS05` / `HS06` remain excluded in Phase-1). Upstream paper/README numbers and demo runs are strictly excluded from RSIAgent evidence and thresholds.

- **[RSI-Harness](https://github.com/CosmosMind-ai/RSI-Harness/tree/33c4f8dfac4359987f2e814e187de67c332498de)** (pinned commit `33c4f8df`) & **[Microsoft SkillOpt](https://github.com/microsoft/SkillOpt/tree/79124b37e9a6371e13b753f8bcd7adb1e493ade1)** (pinned commit `79124b37`)  
  Inform versioned asset management, historical experience distillation, trajectory attribution, and bounded skill refinement; upstream runtimes are not transplanted wholesale, nor are upstream benchmark numbers claimed as proof of effect for this repository.

---

## Verification Route & Scope Boundaries

**G0–G5 staged gates** and **V001–V123 verification scenario families** advance scope by scope: starting from end-to-end configuration-priority localization tasks, then expanding to historical replay, probe-compose & provenance compliance (`V121–V123`), curriculum learning, L5 meta-improvement controlled experiments, cross-host compatibility, fault recovery, and deployment safety.

This repository is a **runtime and contract surface**, not a model-weight training codebase or an official reproduction of the cited papers or reference repositories. We thank the respective researchers and community contributors.

**Present in this tree (Stage A-0a / `rsia-v1.0-kernel` kernel closure):**
- Workspace crates `evo-core`, `evo-storage`, `evo-engine`, `evo-mcp`, `evo-http`, and the `rsia` CLI (`serve` / `mcp` / `manage` / `review`)
- Frozen Phase-1 SQLite schema (`0001, 0002, 0004, 0005, 0006, 0007, 0008`; no `0003`, no Phase-2 `0009`), single-writer persistence, safe read-only SQLite inspection, single-source management registry, fail-closed clock & repair-provenance gates (`§7.2.3`), and closed capacity accounting across all `CapacityItem` scopes (zero fabricated producers)
- Phase-1 `Harness²` mechanisms (`HS01` opt-in `development.probe_compose.{enable,disable}`, `HS02`, `HS03`, `HS04`, `HS07`, `HS08`) with automated `V121`, `V122.a–g`, and dual-track Python + Rust `V123.a/b/c` suites
- Zero-side-effect `GET /healthz` and authenticated zero-write `GET /v1/health` with graceful shutdown drain
- Deterministic machine-generated ledger (`governance/decisions.toml` + `scripts/gen_ledger.py` → `docs/generated-ledger.md` & `reports/generated-ledger.json`), `pending_recheck = 0`, `open_pr_records = 0`, and CI `ledger-drift-check` / `V123` / `check_rustsec_gate` / migration-checksum gates
- Pinned toolchain, locked build inputs, non-Rust delivery register, locked dependency license provenance (zero copyleft), and reviewed project license guards

**Explicitly Not Claimed (as of 2026-12-18):**
- Live external host certification (Codex / Claude Code; `E06` and `E16.4` external slices remain `blocked_or_waived` until Stage A-0b; `host_claims = "none (reference_host_structural_only)"`)
- Independent second human acceptance (`review_independence = "ci_isolated_single_author"`)
- Live paid-model experiments, measured effective recursion gains, or Gate 0 / `E14` / `E15` empirical outcomes (`effect = not_claimed`; default monetary budget is `0`)
- Enterprise multi-tenant guarantees (`guarantee_tier = "default_local_single_tenant"`) or Phase-2 dynamic memory features (`0009` / `PrepareV2` / `v2.0-memory`)
- Wired production writers for `repair_template.register` / `direction_hint.register` (`400 management_operation_not_wired`), `HS05` / `HS06` (excluded in Phase-1), or production approval/canary/`Active` backed by non-production evaluation

---

## License

RSIAgent is source-available under a research- and community-friendly non-commercial license (`source_available_personal_noncommercial_free`). The root `LICENSE` governs all grants: personal learning, academic and scientific research, educational use, benchmarking, and internal non-commercial technical evaluation (by individuals, universities, research institutions, non-profits, or engineering teams) are free of charge; open-source forking, academic reproduction artifacts, and non-commercial community sharing of modifications are permitted provided the original copyright notice and `LICENSE` are retained; deploying RSIAgent in commercial production operations, offering it as a paid or managed cloud/SaaS service, or embedding/distributing it in commercial products or revenue-generating services requires prior written authorization from Acosmi (fushihua@acosmi.com, https://acosmi.com). Third-party licenses and notices remain applicable to their corresponding material. Workspace crates remain unpublished.
