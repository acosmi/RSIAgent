<p align="center">
  <img src="docs/assets/rsia-banner.jpg" alt="RSIAgent" width="100%">
</p>

<h1 align="center">RSIAgent</h1>

<p align="center">
  <b>크로스 도메인 LLM 에이전트를 위한 제어형 재귀적 자기개선 런타임</b><br>
  더 강해질 뿐만 아니라, <b>어떻게</b> 더 강해지는지 자체를 지속적으로 개선합니다.
</p>

<p align="center">
  <a href="#빠른-설치-및-시작하기"><img src="https://img.shields.io/badge/%EC%84%A4%EC%B9%98-One--URL%20Agent%20Skill-f28c45?style=flat-square" alt="One-URL Agent Install Skill"></a>
  <a href="#릴리스-로드맵-및-단계별-게이트"><img src="https://img.shields.io/badge/%EB%A6%B4%EB%A6%AC%EC%8A%A4-rsia--v1.0--kernel-149954?style=flat-square" alt="릴리스"></a>
  <a href="#핵심-아키텍처-듀얼-루프-인지와-제어된-진화"><img src="https://img.shields.io/badge/%EC%95%84%ED%82%A4%ED%85%8D%EC%B2%98-%EB%93%80%EC%96%BC%20%EB%A3%A8%ED%94%84%20RSI-007ec6?style=flat-square" alt="아키텍처"></a>
  <a href="#2계층-팩트--에셋-파이프라인과-버전-진화-체인"><img src="https://img.shields.io/badge/%EB%8D%B0%EC%9D%B4%ED%84%B0%20%ED%94%8C%EB%A0%88%EC%9D%B8-%ED%8C%A9%ED%8A%B8%20%E2%86%94%20%EC%97%90%EC%85%8B-00897b?style=flat-square" alt="2계층 파이프라인"></a>
  <a href="#자율성-단계-b0l5"><img src="https://img.shields.io/badge/%EC%9E%90%EC%9C%A8%EC%84%B1-B0--L5%20%EB%8B%A8%EA%B3%84-2e7d32?style=flat-square" alt="B0-L5 자율성 단계"></a>
  <a href="docs/generated-ledger.md"><img src="https://img.shields.io/badge/%EC%9B%90%EC%9E%A5-%EA%B8%B0%EA%B3%84%20%EA%B2%80%EC%A6%9D%EB%90%A8-e65100?style=flat-square" alt="기계 생성 검증 원장"></a>
  <a href="https://acosmi.com"><img src="https://img.shields.io/badge/%EC%9B%B9%EC%82%AC%EC%9D%B4%ED%8A%B8-Acosmi-0052d9?style=flat-square" alt="Acosmi"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/%EB%9D%BC%EC%9D%B4%EC%84%A0%EC%8A%A4-Source--Available%20(Non--Commercial)-4c6ef5?style=flat-square" alt="라이선스"></a>
</p>

<p align="center">
  <a href="README.md">English</a> ·
  <a href="README.zh-CN.md">简体中文</a> ·
  <a href="README.zh-TW.md">繁體中文</a> ·
  <a href="README.ja.md">日本語</a> ·
  <b>한국어</b> ·
  <a href="README.de.md">Deutsch</a> ·
  <a href="README.fr.md">Français</a> ·
  <a href="README.es.md">Español</a> ·
  <a href="README.pt.md">Português</a> ·
  <a href="README.ru.md">Русский</a>
</p>

**RSIAgent**는 **Rust**로 구축된 독립적인 제어형 재귀적 자기개선 런타임(Controlled Recursive Self-Improvement Runtime)입니다. **온라인 작업 실행**과 **오프라인 자기진화 거버넌스**를 명확히 분리하며, 코딩 어시스턴트, 범용 에이전트, 신뢰할 수 있는 호스트(Claude Code, Cursor, Codex, Antigravity, OpenCode 및 자체 업무용 에이전트)가 **stdio MCP, 로컬 HTTP, CLI**를 통해 하나의 로컬 우선 단일 라이터(single-writer) 런타임(`Prepare → Feedback → Proposal → Evaluation → Release → Application`)에 연결됩니다. 엄격한 역할 경계, 루트 예산, 독립 승인 게이트 아래에서 실행 경험이 세대를 거쳐 계승 가능한 **작업 스킬(`Skill`)**과 **메타 개선 전략 자체(`Improver`)**의 지속적 개선으로 전환됩니다. **시나리오마다 자기개선 인프라를 새로 구축하지 않고 핵심 비즈니스 로직에만 집중하세요.**

> **현재 릴리스 (2026-12-18):** Stage A-0a 태그 [`rsia-v1.0-kernel`](https://github.com/acosmi/RSIAgent/releases/tag/rsia-v1.0-kernel) (`97d4c050`)가 **원격 GitHub Actions CI 워크플로 4/4 전체 통과**(`Rust CI`, `Dependency audit`, `Non-Rust delivery`, `Offline build kit`)와 함께 릴리스되었으며, 규범 설계서 **v4.7** (`6e0ef9e3...`)을 기준으로 합니다. 기계 검증 원장: [docs/generated-ledger.md](docs/generated-ledger.md) · [reports/generated-ledger.json](reports/generated-ledger.json).  
> **명시적 경계 선언:** `guarantee_tier: default_local_single_tenant` · `host_claims: none (reference_host_structural_only)` · `review_independence: ci_isolated_single_author` · `effect: not_claimed`. 커널 완료는 실제 외부 호스트 인증(Stage A-0b), 유료 모델 실측 성능 향상(Gate 0 / E14–E15), 또는 Phase-2 동적 메모리(`v2.0-memory`)를 의미하지 않습니다.

---

## 빠른 설치 및 시작하기

### 1. One-URL 에이전트 자동 설치 (권장 — 전체 엔드투엔드 설정)

사용 중인 코딩 에이전트(**Antigravity, Claude Code, Cursor, Codex, OpenCode**)에 아래 URL 하나만 전달하면 사전 점검, 고정 `1.98.1` 툴체인, `rsia-v1.0-kernel` 기반 `--locked` 빌드, `0700` 데이터 디렉터리 생성, stdio MCP 또는 로컬 HTTP 데몬 구성 및 라이브 검증까지 자동으로 완료합니다:

```text
https://raw.githubusercontent.com/acosmi/RSIAgent/main/skills/install-rsiagent/SKILL.md
```

- 저장소 내 원본 파일: [skills/install-rsiagent/SKILL.md](skills/install-rsiagent/SKILL.md) (Linux / macOS 지원; 중국 본토용 `rsproxy.cn` Rustup + Cargo 스파스 미러 옵션 및 정확한 커밋 검증을 포함한 `RSIA_REPO_URL` 사용자 지정 미러 지원).

### 2. 수동 빠른 설치 (Linux / macOS)

```bash
git clone https://github.com/acosmi/RSIAgent.git && cd RSIAgent
git checkout --detach rsia-v1.0-kernel
cargo build --release --locked -p rsia
install -d -m 0755 ~/.local/bin && install -m 0755 target/release/rsia ~/.local/bin/rsia
install -d -m 0700 ~/.local/share/rsiagent
```

**stdio MCP**로 호스트에 연결합니다 (호스트 에이전트 자체 모델 할당량을 사용하며 외부 API 비용은 `$0`):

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

### 3. CLI 및 서비스 진입점

CLI(`apps/rsia`)는 에이전트 도구 표면과 인증된 관리·검토 작업을 엄격히 분리합니다 (기본 부트스트랩은 `model_id = "disabled"`와 `ToolOnly` 기능을 사용하며, HTTP 토큰이 설정되지 않은 경우 루프백 `GET /healthz`는 `200 {"status":"ok"}`를 반환하고 `/v1/health` 및 모든 `/v1/*` 민감 경로는 `503 authentication_not_configured`로 fail-closed 처리됩니다). `rsia mcp`와 `rsia serve` 모두 `--data` 디렉터리에서 배타적 OS 잠금(`.rsia.lock`)을 획득하므로 **동일한 데이터 디렉터리에 대해 두 프로세스를 동시에 실행하지 마세요**:

- `rsia mcp` — **stdio**(`transport-io`)를 통해 4가지 에이전트 MCP 도구(`evo_prepare`, `evo_feedback`, `evo_propose`, `evo_inspect`)를 실행합니다. 시작 시 고정된 Agent ID를 사용합니다(`--namespace` 기본값 `default`, `--actor` 기본값 `stdio-agent`; 인증 토큰을 받지 않음).
- `rsia serve` — 인증된 로컬 HTTP API(`/v1/tools/*`, `/v1/host/*`, `/v1/manage/*`)와 표준 헬스 프로브를 제공합니다(`--bind` 기본값 `127.0.0.1:7788`, `--namespace` 기본값 `default`; 단순 파일명이 아니라 전용 `0700` 디렉터리 내부 경로를 전달해야 합니다. 환경 변수에서 서로 다른 최대 4개의 역할 토큰 `RSIA_HTTP_TOKEN`, `RSIA_HOST_TOKEN`, `RSIA_ADMIN_TOKEN`, `RSIA_EVALUATOR_TOKEN`(각 `16..=4096` 바이트)을 읽습니다):
  - `GET /healthz` — 부작용이 없는 비인증 라이브니스 확인. 루프백 피어로 엄격히 fail-closed 제한(그 외 `403`, 포워딩 헤더 무시, `SIGINT`/`SIGTERM` 정상 종료 드레인 중 `503 shutting_down` 반환).
  - `GET /v1/health` — 인증된(`Agent | Host | Admin | Evaluator`) 쓰기 없는 상태 엔드포인트. `version`, `git_sha`, 7개의 동결된 `schema_digests`, `guarantee_tier`, `capability_level`, `host_claims`, `bank_epoch_id`, `enabled_capabilities`를 반환.
- `rsia manage <operation>` — 인증된 관리 및 진화 작업을 제출하거나 조회합니다(`--url` 기본값 `http://127.0.0.1:7788`; 환경 변수 `RSIA_MANAGEMENT_TOKEN`을 읽으며 `--request-file`과 `--job-id` 지원).
- `rsia review --kind <typed_candidate|stage_fact|formal_report> --id <id> [--detail metadata|exact]` — 인증된 읽기 전용 `Role::Admin` 검토 경로를 통해 저장된 후보, 스테이지 팩트, 공식 보고서를 조회합니다(`RSIA_ADMIN_TOKEN`과 일치하는 `RSIA_MANAGEMENT_TOKEN` 사용).

### 4. 표준 7단계 호스트 루프

1. **런타임 시작** — stdio MCP(`rsia mcp`) 또는 로컬 HTTP(`rsia serve`)로 RSIAgent를 실행하고 MCP 핸드셰이크 또는 `/healthz` & `/v1/health`로 준비 상태를 확인합니다.  
2. **Prepare (스냅샷 조립)** — 작업 목표와 호스트 기능을 전달하여 버전이 고정된 활성 스킬 스냅샷을 수신합니다.  
3. **작업 실행** — 진화 경로의 차단 없이 호스트 에이전트 내부에서 실제 작업을 수행합니다.  
4. **Feedback (피드백 보고)** — 실행 결과와 실패 유형(추론, 도메인 지식, 도구 사용 등)을 보고합니다.  
5. **Proposal (후보 제안)** — 학습 가능한 실패로부터 근거, 적용 범위, 반례를 포함한 경계 지어진 후보를 생성합니다.  
6. **Evaluate & Release (평가 및 배포)** — 독립 `Evaluator` 승인 → `Approved` → `Canary` → `Active`.  
7. **Application (적용 영수증)** — 후속 실행에서 `Returned → Attached → Observed → VerifiedBenefit` 영수증을 기록합니다.

### 5. 저장소 구조

```text
apps/rsia           CLI 및 데몬 진입점 (serve / mcp / manage / review)
crates/evo-core     순수 도메인 계약, 역할 권한, 상태 머신 및 승인 규칙
crates/evo-storage  단일 라이터 영속 계층(동결 마이그레이션 0001..0008), 읽기 전용 조회, 계보 및 예산 원장
crates/evo-engine   제어형 개선 작업, 리플레이 평가, 탐색 합성(HS01-04/08) 및 후보 진화 엔진
crates/evo-mcp      stdio MCP 어댑터(에이전트 도구를 관리 표면으로부터 격리)
crates/evo-http     인증된 로컬 HTTP 서비스(/v1/*, /healthz, /v1/health)
skills/             One-URL 에이전트 설치 및 설정 스킬(skills/install-rsiagent/SKILL.md)
governance/         결정론적 원장 생성을 구동하는 인간 재정 테이블(decisions.toml)
reports/            파생 지원 범위 인덱스(support-scope.json) 및 기계 원장(generated-ledger.json)
scripts/            검증 및 CI 드리프트 체커(gen_ledger.py, check_harness2_v123.py, check_rustsec_gate.py, check_support_scope.py, check_build_inputs.py)
docs/               기계 생성 검증 원장(generated-ledger.md), 구현 원장 및 의존성 레지스터
```

---

## 핵심 아키텍처: 듀얼 루프 인지와 제어된 진화

기존의 "에이전트 자기개선"은 대부분 즉흥적인 성찰 프롬프트나 계속 쌓이기만 하는(`Add only`) 스킬 라이브러리에 머물러 지연 시간을 키우고 노이즈·상충 지침이 섞이는 라이브러리 드리프트(Library Drift)를 유발합니다. RSIAgent는 이중 과정 인지 아키텍처(**System 1 고속 실행 + System 2 저속 진화**)에서 영감을 받아, 런타임 실행과 재귀적 진화를 서로 다른 지연 및 권한 경계를 가진 두 개의 루프로 분리합니다:

```text
외부 작업 에이전트 / 멀티 호스트 클라이언트 (Claude Code / Cursor / Codex / Antigravity / Custom Agents)
        │  stdio MCP · HTTP (/v1/*, /healthz, /v1/health) · CLI
        ▼
┌──────────────────────────────────────────────────────────────────────┐
│ RSIAgent Runtime (Rust) — 단일 런타임 · 단일 라이터 SQLite 플레인     │
│                                                                      │
│  [System 1 · 온라인 빠른 경로]  Prepare 스냅샷 ──► 작업 실행          │
│                                 ──► Feedback 및 4단계 적용 영수증     │
│                                     (진화 경로 차단 없음)             │
│                                           │                          │
│                                           ▼ 비신뢰 근거 저장소        │
│  [System 2 · 오프라인 느린 진화] 학습 가능 실패 귀인 분석             │
│                                 ──► 리플레이 / 선택적 Probe-Compose   │
│                                 ──► 후보 제안 및 반례 생성            │
│                                 ──► 독립 Evaluator 승인 검증          │
│                                 ──► 승인 / Canary / 원자적 Active     │
└──────────────────────────────────────────────────────────────────────┘
```

| 구분 | System 1: 온라인 작업 실행 루프 (빠른 경로) | System 2: 제어형 재귀적 진화 루프 (느린 경로) |
| --- | --- | --- |
| **핵심 책임** | 작업 목표와 호스트 기능에 맞는 경계 지어진 활성 스킬 스냅샷을 구성하고 원본 실행 트레이스를 기록 | 누적 트레이스에서 학습 가능한 실패를 식별하고, 오프라인에서 신규 후보를 생성·리플레이·선택적 탐색 합성(기본 OFF)·필터링·평가 |
| **모델 오버헤드** | 기본적으로 추가 LLM 호출 0회(`ToolOnly` 스냅샷 구성); 호스트의 핵심 실행 경로를 차단하지 않음 | 루트 예산(`Budget`), 완전한 실패 분모, 복구 가능한 리스(Lease)로 엄격히 제한되는 비동기 작업 스케줄링 |
| **대상 객체** | 동결된 읽기 전용 활성 스냅샷 + 추가 전용(append-only) 스테이지 팩트 및 영수증 | 버전 관리되는 **Skill**(작업 방법)과 **Improver**(`evo.strategy.v1` 메타 개선 전략 JSON) |
| **보안 경계** | 외부 입력과 트레이스는 엄격히 **비신뢰 데이터**로 취급하며 실행 지시나 자가 권한 부여로 사용하지 않음 | 독립 `Evaluator` 승인 + 인간 승인 / 카나리아 / 원자적 배포; 후보는 절대 자가 승인 불가 |

---

## 2계층 팩트 ↔ 에셋 파이프라인과 버전 진화 체인

장기 생산성과 소프트웨어 엔지니어링 메모리 설계에서 착안하여, RSIAgent는 모호한 요약이나 정리되지 않은 스킬 덤프를 저장하지 않습니다. 모든 작업 트레이스는 **양방향 출처 추적을 갖춘 2계층 파이프라인**과 **버전 진화 체인**으로 흘러갑니다:

### 1. 원본 스테이지 팩트 ↔ 고임계값 진화 가능 에셋

| 계층 | 기록 내용 | 등록 정책 | 구조 및 거버넌스 계약 |
| --- | --- | --- | --- |
| **팩트 계층 (`StageFact` & 영수증)** | 실행에서 실제로 일어난 일: 목표, 도구 트레이스, 성공/실패 분류, 파라미터 절삭 커버리지(`HS07`), 4단계 적용 영수증 | **무조건 원본 보존** (append-only 불변 레코드) | `Returned → Attached → Observed → VerifiedBenefit`를 추적하며 긍정·부정 결과를 모두 보존 |
| **에셋 계층 (`Skill` & `Improver`)** | 향후 작업을 위한 재사용 기법(**Skill**) 및 향후 개선 정제를 지배하는 메타 전략(**Improver**) | **고임계값 게이트 등록** (반례 검증 및 독립 평가 통과 필수) | **Skill**: 좁은 범위의 텍스트 스킬(근거 + 적용 경계 + 반례)<br>**Improver**: 경험의 정제·필터링·승인 방식을 규정하는 진화 가능 전략 JSON(`evo.strategy.v1`) |

- **양방향 출처 추적 및 연쇄 철회(Cascading Revocation)**: 모든 파생 후보(`Skill` 또는 `Improver`)와 최적화 이력 관측치(`HS04`)는 상위 스테이지 팩트와 근거 ID에 암호학적·관계적으로 결합됩니다. 상위 근거가 오염되거나 철회되면 런타임이 파생 에셋 전반에 연쇄 철회 및 정리를 수행하여 감사 가능성과 복구 가능성을 유지합니다.
- **전체 수명주기 스킬 유지보수 (`Add only` 지양)**: 스킬은 전체 수명주기를 가진 버전 관리 후보입니다. RSIAgent는 `Application` 영수증을 통해 하류 기여도를 추적하고, 클레임 및 인스턴스별 용량 상한과 `Prepare` 스냅샷당 활성 스킬 상한을 적용하며, 경과 시간이 아니라 실측 효용을 기준으로 저효용 에셋을 정리·은퇴시킵니다.

### 2. 버전 진화 체인과 반례가 중요한 이유 (요약 ≠ 학습)

장기 코딩과 복잡한 도구 사용에서 단순 텍스트 요약은 **되돌려진 시도**, **부정적 궤적**, 그리고 **현재 `HEAD`에 더 이상 남아 있지 않은 중간 수정 이력**을 필연적으로 누락합니다. RSIAgent는 정확한 진화 계보를 강제합니다:

- **경계 지어진 원자적 편집과 상태 진화 체인**: 후보는 `Proposed → Validated → AcceptancePassed → Approved → Canary → Active`(및 `Retired / Rejected / Revoked`) 단계를 거치며, 이력을 덮어쓰지 않고 각 개정의 정확한 diff, 편집별 가설 주석(`HS03`), 근거를 보존합니다.
- **일급 시민 반례(Counterexample)**: 모든 스킬 제안은 적용 경계와 반례를 명시해야 하며, 향후 실행이 *언제 적용할지*뿐 아니라 *언제 적용하지 말아야 할지*도 알 수 있게 합니다.
- **구조적 재귀 vs. 실효적 재귀**: 개선 메커니즘 자체를 변경한 것(Structural Recursion)과, 새로운 `Improver`가 동일 예산·홀드아웃 일반화 과제·기존 해결 과제 비회귀 검증하에서 실제로 더 높은 효용의 후속 스킬을 생성함을 입증하는 것(Effective Recursion)은 별도로 추적됩니다.

---

## 자율성 단계 (B0–L5)

이 단계는 기본 모델의 원시 지능이 아니라 **누가 개선 결정을 통제하며 어느 깊이까지 진화하는지**를 측정합니다:

| 단계 | 명칭 | RSIAgent 기준 의미 |
| --- | --- | --- |
| **B0** | 작업 내 교정 | 현재 출력만 수정 — 세션을 넘는 영구 후보 없음 |
| **L1** | 실행 자율성 | 거버넌스 범위 내에서 인간이 지정한 영구 업데이트(스킬 또는 정책 패치) 적용 |
| **L2** | 전략 자율성 | 허용된 개선 방법(`evo.strategy.v1` Improver) 중에서 자율 선택 |
| **L3** | 경험 획득 자율성 | `Feedback` 실패 분류와 학습자 상태를 바탕으로 다음에 학습·연습할 대상을 결정 |
| **L4** | 환경 적응 자율성 | 4단계 `Application` 영수증(`Attached → Observed → VerifiedBenefit`)에 따라 지속 적응 |
| **L5** | 재귀적 메타 개선 | **Improver 자체**(경험을 정제·필터링·승인하는 절차)를 진화시키고 후속 세대가 이를 계승 |

---

## 제어된 진화의 엔지니어링 원칙

**닫힌 구조적 루프, 독립적 효용 근거, 안전하게 배포 가능한 제품 — 이 세 가지 게이트는 서로 독립적이며 어느 하나도 다른 하나를 대체하지 못합니다.**

1. **단일 런타임, 단일 라이터 데이터 플레인, 멀티 호스트 격리**  
   공유 데이터 디렉터리의 단일 라이터(`.max_connections(1)` + `WAL` + `synchronous=FULL` + 락 파일)가 영속 쓰기를 직렬화하며, 안전한 읽기 전용 SQLite 리더가 조회를 담당합니다. 접근은 `namespace`, `actor` 및 5가지 명시적 역할(`Agent` / `Host` / `Evaluator` / `Admin` / `Worker`)로 격리됩니다.
2. **경험은 실제 하류 효용을 입증해야 함**  
   런타임은 `Returned → Attached → Observed → VerifiedBenefit` 영수증을 구분하고, 긍정·부정 근거와 보존된 반례를 종합하며, 모델의 자기보고를 학습 증거로 인정하지 않습니다.
3. **예측은 홀드아웃 현실의 검증을 받아야 함 (조기 기각 허용, 조기 승인 금지)**  
   과거 리플레이와 오프라인 시뮬레이션은 제한된 1차 후보 스크리닝에만 사용합니다. 공식 효용은 고정 보호 앵커와 순환 홀드아웃 과제에 대한 독립 평가(최소 표본 수, 최소 이득 하한, 회귀 상한, 전체 비용 비율 제약)를 통과해야 합니다.
4. **진화는 결코 거버넌스를 우회하지 않음**  
   루트 예산, 리스 복구, 인간 승인, 원자적 배포가 모든 상태 전이를 통제합니다. 후보는 진화 가능한 텍스트와 `evo.strategy.v1` JSON으로 제한되며, 임의 실행 코드, 무감독 자동 게시, 예산 미책정 유료 모델 호출은 절대 허용되지 않습니다.

---

## 릴리스 로드맵 및 단계별 게이트

RSIAgent는 `default_local_single_tenant` 보장 티어 아래에서 엄격한 근거 기반 마일스톤을 따릅니다 (엔터프라이즈 멀티테넌트 기능은 현 v1.0–v2.1 범위 밖입니다):

| 마일스톤 / 태그 | 단계 | 상태 | 범위 및 하드 게이트 |
| --- | --- | --- | --- |
| **`rsia-v1.0-kernel`** | **A-0a** | **릴리스됨 (`97d4c050`, 원격 CI 4/4 통과)** | Phase-1 제어형 진화 커널, 동결 마이그레이션 `0001..0008`, `pending_recheck = 0`, 5개 용량 항목 종료, `HS01–HS04 / HS07 / HS08`, `V121–V123.a/b/c`, `/healthz` & `/v1/health`, 기계 생성 원장 + CI 드리프트 및 RustSec 예외 게이트(`host_claims: none`, `R1: ci_isolated_single_author`). |
| **외부 호스트 인증** | **A-0b** | 다음 단계 (2주 트랙, 비차단) | 실제 외부 호스트(예: Codex / Claude Code) 라이브 검증, 버전/바이너리/기능 핀 고정 및 드리프트 만료(`60d stale / 90d blocked`). |
| **가치 반증 시험** | **Gate 0** | 다음 단계 (Phase-2 전 하드 Go/No-Go) | 실제 모델 동일 예산 대조 시험(`Mem-Min` vs `No-Mem-Matched`, 상한 `$450`), Phase-2 착수 전 사전 등록 그룹 순차 손절 규칙 적용. |
| **`rsia-v2.0-memory`** | **A-1 / A-2** | Gate 0 통과 필요 | 기본 티어 동적 메모리 기반(`0009`), `PrepareV2`, 런타임 메모리 슬롯, 자연 키 범위 승격, `rsia-checkpoint`, 1만 시드 결정론적 시뮬레이션(DST). |
| **`rsia-v2.1-evolved`** | **A-3** | A-2 통과 필요 | 조건부 경험 → 후보 스킬 하나씩 제거(leave-one-out) 절제 재평가 및 공식 롤백 SLA(`POST /v1/formal/release.rollback`). |

---

## 연구 기반 및 엔지니어링 참고 자료

규범 설계서 **RSIAgent v4.7 엔지니어링 구현 계획**을 토대로, 본 저장소는 아래 연구 논문과 공개 엔지니어링 참고 시스템에서 영감을 받아 독립적인 클린룸 Rust 구현을 발전시키고 있습니다:

- **[Dream-RSI: Recursive Self-Improvement through Evolving Worlds](https://arxiv.org/pdf/2609.14858v1)** *(논문)*  
  [arXiv:2609.14858 · v1](https://arxiv.org/pdf/2609.14858v1): 생성–탐색 분리, 이력 탐색 리플레이, 오프라인 "드리밍" 시뮬레이션 및 전략 필터링 설계 참고.  
  기관: Google, Google DeepMind, 메릴랜드 대학교(UMD), 버지니아 대학교(UVA); 저자: Tong Zheng, Zheng Zhang 외.

- **[The Last AI Built by Humans: Toward Genuine Recursive Self-Improvement](https://arxiv.org/pdf/2609.11873v2)** *(논문)*  
  [arXiv:2609.11873 · v2](https://arxiv.org/pdf/2609.11873v2): B0–L5 RSI 자율성 분류 체계, 학습자 상태 조건부 경험 획득(L3), 개선 절차의 세대 간 계승 및 메타 개선(L5) 설계 참고.  
  기관: 상하이교통대학교, Theseus Labs, 칭화대학교, ByteDance, ModelBest, Xiaohongshu, 상하이 AI 연구소, Humanlaya, Agent-Native Research Lab, Frontis.AI; 저자: Zhiyuan Liu, Bowen Zhou, Guoliang Li, Fan Wu 외.

- **[Memory Beyond Recall](https://arxiv.org/abs/2606.09483) & [Tencent-Hunyuan/Hy-Memory](https://github.com/Tencent-Hunyuan/Hy-Memory)** *(논문 및 공개 참고 시스템)*  
  [arXiv:2606.09483](https://arxiv.org/abs/2606.09483) (EMNLP 2026) 및 Tencent Hunyuan의 [Hy-Memory / MemHub](https://github.com/Tencent-Hunyuan/Hy-Memory): System 1 / System 2 인지 분업, 양방향 출처 추적을 갖춘 2계층 `Session Fact ↔ Reusable Experience` 파이프라인, 코딩 궤적의 버전 진화 diff-chain 철학, 로컬 우선 단일 라이터 크로스 호스트 런타임 모델 참고.

- **[Harness²](https://arxiv.org/abs/2610.14224v1) & [google-research/harness2](https://github.com/google-research/harness2/tree/1cfe254e8d25b15f37048c3730134686abe60335)** *(논문 및 공개 참고 시스템, 고정 커밋 `1cfe254e`, Apache-2.0)*  
  Phase-1 클린룸 메커니즘 `HS01`(선택 활성화 `development.probe_compose`), `HS02`(경계 지어진 형제 후보 다양성), `HS03`(편집별 가설 주석), `HS04`(`OptimizationHistory`의 출처/불확실성 바인딩), `HS07`(파라미터 절삭 계상), `HS08`(완전 실패 분모를 포함한 4단계 루트 예산 계상)의 참고 원천이며 `V121–V123`로 검증됩니다(`HS05` / `HS06`은 Phase-1에서 제외). 상위 논문/README 수치 및 데모 실행 결과는 RSIAgent 근거 및 임계값에서 엄격히 제외됩니다.

- **[RSI-Harness](https://github.com/CosmosMind-ai/RSI-Harness/tree/33c4f8dfac4359987f2e814e187de67c332498de)** (고정 커밋 `33c4f8df`) & **[Microsoft SkillOpt](https://github.com/microsoft/SkillOpt/tree/79124b37e9a6371e13b753f8bcd7adb1e493ade1)** (고정 커밋 `79124b37`)  
  버전 관리 에셋, 이력 경험 증류, 궤적 귀인 분석, 경계 지어진 스킬 정제 설계 참고. 상위 런타임을 통째로 이식하지 않으며, 상위 벤치마크 수치를 본 저장소의 효과 근거로 주장하지 않습니다.

---

## 검증 경로 및 범위 경계

**G0–G5 단계별 게이트**와 **V001–V123 검증 시나리오군**을 범위별로 순차 추진합니다. 엔드투엔드 구성 우선순위 국소화 작업에서 시작하여 이력 리플레이, 탐색 합성 및 출처 규정 준수(`V121–V123`), 커리큘럼 학습, L5 메타 개선 대조 실험, 크로스 호스트 호환성, 장애 복구, 배포 안전성으로 확장합니다.

본 저장소는 **런타임 및 계약 표면**이며, 모델 가중치 학습 코드베이스나 인용 논문·참고 저장소의 공식 재현물이 아닙니다. 관련 연구자들과 커뮤니티 기여자분들께 감사드립니다.

**현재 트리에 구현된 항목 (Stage A-0a / `rsia-v1.0-kernel` 커널 완료):**

- Workspace 크레이트 `evo-core`, `evo-storage`, `evo-engine`, `evo-mcp`, `evo-http` 및 `rsia` CLI(`serve` / `mcp` / `manage` / `review`)
- 동결된 Phase-1 SQLite 스키마(`0001, 0002, 0004, 0005, 0006, 0007, 0008`; `0003` 없음, Phase-2 `0009` 없음), 단일 라이터 영속성, 안전한 읽기 전용 SQLite 검사, 단일 출처 관리 레지스트리, fail-closed 클록 및 복구 출처 게이트(`§7.2.3`), 전체 `CapacityItem` 범위 용량 계상 마감(가짜 프로듀서 0건)
- Phase-1 `Harness²` 메커니즘(`HS01` 선택 활성화 `development.probe_compose.{enable,disable}`, `HS02`, `HS03`, `HS04`, `HS07`, `HS08`)과 자동화된 `V121`, `V122.a–g`, 듀얼 트랙 Python + Rust `V123.a/b/c` 스위트
- 부작용 없는 `GET /healthz` 및 인증된 쓰기 없는 `GET /v1/health`(정상 종료 드레인 포함)
- 결정론적 기계 생성 원장(`governance/decisions.toml` + `scripts/gen_ledger.py` → `docs/generated-ledger.md` & `reports/generated-ledger.json`), `pending_recheck = 0`, `open_pr_records = 0`, 그리고 CI `ledger-drift-check` / `V123` / `check_rustsec_gate` / 마이그레이션 체크섬 게이트
- 고정 툴체인, 잠금된 빌드 입력, 비-Rust 산출물 레지스터, 잠금된 의존성 라이선스 출처(카피레프트 0건), 검토 완료된 프로젝트 라이선스 가드

**명시적으로 주장하지 않는 항목 (2026-12-18 기준):**

- 라이브 외부 호스트 인증 (Codex / Claude Code; `E06` 및 `E16.4` 외부 슬라이스는 Stage A-0b까지 `blocked_or_waived` 유지, `host_claims = "none (reference_host_structural_only)"`)
- 독립적인 제2의 인간 검수 (`review_independence = "ci_isolated_single_author"`)
- 라이브 유료 모델 실험, 실측 실효 재귀 이득 또는 Gate 0 / `E14` / `E15` 실증 결과 (`effect = not_claimed`; 기본 금전 예산 `0`)
- 엔터프라이즈 멀티테넌트 보장 (`guarantee_tier = "default_local_single_tenant"`) 또는 Phase-2 동적 메모리 기능 (`0009` / `PrepareV2` / `v2.0-memory`)
- `repair_template.register` / `direction_hint.register`의 프로덕션 쓰기 연결(`400 management_operation_not_wired` 유지), `HS05` / `HS06`(Phase-1 제외), 또는 비프로덕션 평가에 기반한 프로덕션 승인·카나리아·`Active` 전환

---

## 라이선스

RSIAgent는 연구 및 커뮤니티 친화적인 소스 공개 비상업 라이선스(`source_available_personal_noncommercial_free`)로 제공됩니다. 모든 허여 조건은 루트 [`LICENSE`](LICENSE)가 규율합니다. 개인 학습, 학술 및 과학 연구, 교육용 활용, 벤치마킹, 내부 비상업적 기술 평가(개인, 대학, 연구기관, 비영리단체 또는 엔지니어링 팀)는 무료로 이용할 수 있습니다. 원래의 저작권 고지와 [`LICENSE`](LICENSE)를 유지하는 조건으로 오픈소스 포크, 학술 재현 산출물 제작 및 수정본의 비상업적 커뮤니티 공유가 허용됩니다. RSIAgent를 상업적 프로덕션 운영에 배포하거나, 유료/관리형 클라우드·SaaS 서비스로 제공하거나, 상업 제품 및 수익 창출 서비스에 내장·배포하려면 사전에 Acosmi([fushihua@acosmi.com](mailto:fushihua@acosmi.com), [https://acosmi.com](https://acosmi.com))의 서면 승인을 받아야 합니다. 서드파티 라이선스 및 고지는 각 해당 자료에 계속 적용됩니다. Workspace 크레이트는 비공개(unpublished) 상태를 유지합니다.
