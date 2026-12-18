<p align="center">
  <img src="docs/assets/rsia-banner.jpg" alt="RSIAgent" width="100%">
</p>

<h1 align="center">RSIAgent</h1>

<p align="center">
  <b>万物皆可 RSI —— 面向跨域应用的通用受控递归自我改进运行时</b><br>
  不仅把当前任务做得更好，更持续改进「如何变得更强」。
</p>

<p align="center">
  <a href="#快速安装与上手"><img src="https://img.shields.io/badge/%E4%B8%80%E5%9D%80%E5%AE%89%E8%A3%85-Agent%20Skill-f28c45?style=flat-square" alt="单地址全流程安装技能"></a>
  <a href="#发行路线图与分阶段门禁"><img src="https://img.shields.io/badge/%E5%8F%91%E8%A1%8C-rsia--v1.0--kernel-149954?style=flat-square" alt="发行标签"></a>
  <a href="#核心架构双环认知与受控进化"><img src="https://img.shields.io/badge/%E6%9E%B6%E6%9E%84-%E5%8F%8C%E7%8E%AF%E8%AE%A4%E7%9F%A5%E4%B8%8E%E8%BF%9B%E5%8C%96-007ec6?style=flat-square" alt="核心架构"></a>
  <a href="#双层事实资产管线与版本演进链"><img src="https://img.shields.io/badge/%E6%95%B0%E6%8D%AE%E9%9D%A2-%E4%BA%8B%E5%AE%9E%E4%B8%8E%E8%B5%84%E4%BA%A7%E5%8F%8C%E5%B1%82%E7%AE%A1%E7%BA%BF-00897b?style=flat-square" alt="双层管线"></a>
  <a href="#自主程度阶梯b0l5"><img src="https://img.shields.io/badge/%E8%87%AA%E4%B8%BB%E9%98%B6%E6%A2%AF-B0--L5-2e7d32?style=flat-square" alt="B0-L5 自主阶梯"></a>
  <a href="docs/generated-ledger.md"><img src="https://img.shields.io/badge/%E6%9C%BA%E5%99%A8%E5%8F%B0%E8%B4%A6-Generated%20Ledger-e65100?style=flat-square" alt="机器生成验证台账"></a>
  <a href="https://acosmi.com"><img src="https://img.shields.io/badge/%E5%AE%98%E7%BD%91-Acosmi-0052d9?style=flat-square" alt="Acosmi"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/%E8%AE%B8%E5%8F%AF-Source--Available%20(Non--Commercial)-4c6ef5?style=flat-square" alt="许可"></a>
</p>

<p align="center">
  <a href="README.md">English</a> ·
  <b>简体中文</b> ·
  <a href="README.zh-TW.md">繁體中文</a> ·
  <a href="README.ja.md">日本語</a> ·
  <a href="README.ko.md">한국어</a> ·
  <a href="README.de.md">Deutsch</a> ·
  <a href="README.fr.md">Français</a> ·
  <a href="README.es.md">Español</a> ·
  <a href="README.pt.md">Português</a> ·
  <a href="README.ru.md">Русский</a>
</p>

**RSIAgent** 是基于 **Rust** 构建的独立受控递归自我改进运行时（Controlled Recursive Self-Improvement Runtime）。它将外部智能体的「在线业务执行」与「离线自我进化治理」彻底解耦：各类编码助手、通用智能体与可信宿主（如 Claude Code、Cursor、Codex、Antigravity、OpenCode 及自研业务 Agent）通过 **stdio MCP、本地 HTTP 与 CLI** 接入同一本地优先运行时与受控数据目录，在角色授权、预算边界与独立验收门禁下，实现**自主提出候选 → 预测后果 → 选择执行 → 从真实反馈中学习 → 跨代保留改进**的进化闭环。**你只需专注业务本身，无需为每个场景反复设计和打磨自我增强逻辑。**

> **当前发行（2026-12-18）：** Stage A-0a 稳定标签 [`rsia-v1.0-kernel`](https://github.com/acosmi/RSIAgent/releases/tag/rsia-v1.0-kernel)（`97d4c050`）已正式签发，**4 条远端 GitHub Actions CI 全绿通过**（`Rust CI`、`Dependency audit`、`Non-Rust delivery`、`Offline build kit`），基线规范 **v4.7**（`6e0ef9e3...`）。机器验证台账：[docs/generated-ledger.md](docs/generated-ledger.md) · [reports/generated-ledger.json](reports/generated-ledger.json)。  
> **显式边界声明：** `guarantee_tier: default_local_single_tenant` · `host_claims: none (reference_host_structural_only)` · `review_independence: ci_isolated_single_author` · `effect: not_claimed`。一期内核封板不等于外部真实宿主认证通过（Stage A-0b）、实测大模型收益成立（Gate 0 / E14–E15）或二期动态记忆上线（`v2.0-memory`）。

---

## 快速安装与上手

### 1. 一址全流程安装技能（推荐：发给 AI 智能体自动走完）

把下面这**一个地址**发给你的智能体（**Antigravity、Claude Code、Cursor、Codex、OpenCode** 等），即可自动带你完成：环境预检 → 精确 `1.98.1` 工具链 → 检出 `rsia-v1.0-kernel` 标签 `--locked` 编译安装 → 创建 `0700` 私有数据目录 → 接入 stdio MCP 或本地 HTTP 守护进程 → 握手/探活自检与安全卸载：

```text
https://raw.githubusercontent.com/acosmi/RSIAgent/main/skills/install-rsiagent/SKILL.md
```

- 仓库内唯一正本：[skills/install-rsiagent/SKILL.md](skills/install-rsiagent/SKILL.md)（支持 Linux / macOS；内置大陆 `rsproxy.cn` Rustup + Cargo 稀疏镜像选项与 `RSIA_REPO_URL` 自定义镜像拉取 + 精确提交校验）。

### 2. 手动快速安装（Linux / macOS）

```bash
git clone https://github.com/acosmi/RSIAgent.git && cd RSIAgent
git checkout --detach rsia-v1.0-kernel
cargo build --release --locked -p rsia
install -d -m 0755 ~/.local/bin && install -m 0755 target/release/rsia ~/.local/bin/rsia
install -d -m 0700 ~/.local/share/rsiagent
```

以 **stdio MCP** 接入宿主（直接使用宿主自身模型配额，零外部 API 费用）：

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

### 3. CLI 与服务入口

CLI 入口（`apps/rsia`）将模型工具面与管理审阅面严格分离（默认引导使用 `model_id = "disabled"` 与 `ToolOnly` 能力；未配置 HTTP 鉴权令牌时，本机回环 `GET /healthz` 仍返回 `200 {"status":"ok"}`，而 `/v1/health` 及全部 `/v1/*` 敏感路由以 `503 authentication_not_configured` 失败关闭）。由于 `rsia mcp` 与 `rsia serve` 均会对 `--data` 所在目录持有独占锁（`.rsia.lock`），**切勿对同一数据目录同时启动二者**：

- `rsia mcp` — 通过 **stdio**（`transport-io`）暴露 4 个智能体运行时 MCP 工具（`evo_prepare`、`evo_feedback`、`evo_propose`、`evo_inspect`），启动时固定 Agent 身份（`--actor` 默认 `stdio-agent`；不使用也不接受任何认证令牌）。
- `rsia serve` — 启动鉴权本地 HTTP API（`/v1/tools/*`、`/v1/host/*`、`/v1/manage/*`）与标准健康探活服务（`--bind` 默认 `127.0.0.1:7788`，`--namespace` 默认 `default`；请始终传入独立 `0700` 目录内的绝对路径而非裸文件名；通过环境变量读取最多 4 个互不相同的角色令牌 `RSIA_HTTP_TOKEN`、`RSIA_HOST_TOKEN`、`RSIA_ADMIN_TOKEN`、`RSIA_EVALUATOR_TOKEN`，每个 `16..=4096` 字节）：
  - `GET /healthz` — 零副作用无鉴权回环探活（严格校验回环 `ConnectInfo`，非回环/缺 peer 一律 `403`，忽略转发头；`SIGINT`/`SIGTERM` 优雅关停期间返回 `503 shutting_down`）。
  - `GET /v1/health` — 经鉴权（`Agent | Host | Admin | Evaluator`）的纯只读状态端点，输出 `version`、`git_sha`、7 份冻结 `schema_digests`、`guarantee_tier`、`capability_level`、`host_claims`、`bank_epoch_id` 与 `enabled_capabilities`。
- `rsia manage <operation>` — 提交或查询经鉴权的管理与演进作业（`--url` 默认 `http://127.0.0.1:7788`；仅从环境变量读取 `RSIA_MANAGEMENT_TOKEN`，支持 `--request-file` 与 `--job-id`）。
- `rsia review --kind <typed_candidate|stage_fact|formal_report> --id <id> [--detail metadata|exact]` — 通过只读 `Role::Admin` 安全通道审阅已存候选、阶段事实与正式报告（从环境变量读取 `RSIA_MANAGEMENT_TOKEN`，须对应 `RSIA_ADMIN_TOKEN`）。

### 4. 标准宿主闭环（7 步受控演进）

1. **启动运行时**：以 stdio MCP（`rsia mcp`）或本地 HTTP（`rsia serve`）方式挂载 RSIAgent，并通过握手或 `/healthz` & `/v1/health` 核验就绪状态。  
2. **Prepare（快照装配）**：传入任务目标与宿主能力，获取当前版本锁定的活跃技能快照。  
3. **执行业务任务**：宿主智能体在自身环境中完成编码、分析或工具调用。  
4. **Feedback（反馈归类）**：上报执行结果与失败类别（推理、领域知识、工具调用等）。  
5. **Proposal（候选提炼）**：从可学习失败中生成携带证据、适用面与反例的有界候选资产。  
6. **Evaluation & Release（验收与发布）**：独立 Evaluator 验收通过 → 审批（Approved）→ 灰度（Canary）→ 激活（Active）。  
7. **Application（生效回执）**：后续任务回传 `Returned → Attached → Observed → VerifiedBenefit` 闭环证据。

### 5. 仓库结构

```text
apps/rsia           CLI 与守护进程入口 (serve / mcp / manage / review)
crates/evo-core     核心领域契约、角色权限、状态机与验收规则
crates/evo-storage  单写者持久化（冻结迁移 0001..0008）、只读审阅、血缘追溯与预算账本
crates/evo-engine   受控改进作业、回放评估、探索合成（HS01-04/08）与候选演进引擎
crates/evo-mcp      stdio MCP 协议适配层（模型工具与管理能力隔离）
crates/evo-http     鉴权本地 HTTP 服务（/v1/*、/healthz、/v1/health）
skills/             单地址全流程 Agent 安装技能（skills/install-rsiagent/SKILL.md）
governance/         精简人工裁决表（decisions.toml），作为机器台账确定性输入
reports/            派生支持范围索引（support-scope.json）与机器台账（generated-ledger.json）
scripts/            CI 校验与台账生成脚本（gen_ledger.py、check_harness2_v123.py、check_rustsec_gate.py、check_support_scope.py 等）
docs/               机器生成验证台账（generated-ledger.md）、实施台账与依赖登记清单
```

---

## 核心架构：双环认知与受控进化

传统 Agent 的「自我改进」往往停留在单次反射提示词拼接或只增不减的技能堆砌——不仅拉高在线时延，还会因错误经验混入导致检索漂移（Library Drift）。RSIAgent 借鉴认知科学的**双系统（System 1 快执行 + System 2 慢演进）**分工，将运行时划分为两条速率与权限截然不同的闭环：

```text
外部智能体 / 多宿主客户端 (Claude Code / Cursor / Codex / Antigravity / Custom Agents)
        │  stdio MCP · HTTP (/v1/*, /healthz, /v1/health) · CLI
        ▼
┌──────────────────────────────────────────────────────────────────────┐
│ RSIAgent Runtime (Rust) — 一次部署 · 单一运行时 · 单写者 SQLite 数据面│
│                                                                      │
│  [System 1 · 在线快路径]  Prepare 快照装配 ──► 任务执行 ──► Feedback │
│                           与 Application 四阶段回执（零进化阻塞）     │
│                                    │                                 │
│                                    ▼ 不可信证据入库（单写者事实层）   │
│  [System 2 · 离线慢演进]  可学习失败归因 ──► 回放 / 可选 Probe-Compose│
│                           ──► 候选生成与反例消解 ──► 独立 Evaluator  │
│                           ──► 人工审批 / 灰度 Canary / 原子 Active    │
└──────────────────────────────────────────────────────────────────────┘
```

| 维度 | System 1：在线任务执行环（快路径） | System 2：受控递归进化环（慢演进） |
| --- | --- | --- |
| **核心职责** | 依据当前任务目标与宿主能力，装配有界活跃技能快照并收集真实执行轨迹 | 从累积轨迹中识别可学习失败，离线生成、回放、可选探索合成（默认关闭）、筛选并验收新候选资产 |
| **调用开销** | 默认零额外模型调用（`ToolOnly` 快照装配），不阻塞宿主业务关键路径 | 异步作业调度，严格受根预算（Budget）、完整失败分母与租约（Lease）上限约束 |
| **操作对象** | 冻结的只读活跃快照（Active Snapshot）与追加写入的阶段事实 / 回执 | 版本化 **Skill**（任务方法）与 **Improver**（元改进策略 `evo.strategy.v1`） |
| **安全边界** | 外部输入与轨迹一律视为**不可信数据**，绝不作为指令直接执行或自授权 | 独立 `Evaluator` 对照验收 + 审批 / 灰度 / 原子发布；候选永不自批自发 |

---

## 双层「事实—资产」管线与版本演进链

受长程生产力与工程记忆架构启发，RSIAgent 拒绝「只存笼统总结」或「只增不减堆砌技能」，而是将每一次任务交互沉淀为**双向溯源的双层结构**，并配套**版本演进与状态链**：

### 1. 阶段事实层 ↔ 可复用进化资产层

| 层级 | 记录内容 | 准入策略 | 核心结构与治理要求 |
| --- | --- | --- | --- |
| **事实层（Stage Facts & Receipts）** | 本次任务实际发生了什么：目标、工具轨迹、成功/失败分类、参数截断覆盖计数（`HS07`）、四阶段生效回执 | **零门槛完整留存**（Append-only 不可篡改事实） | 区分 `Returned → Attached → Observed → VerifiedBenefit` 四阶段回执，如实记录成功与失败证据 |
| **资产层（Evolvable Assets）** | 下次遇到同类任务或同类改进瓶颈时可复用的**技能（Skill）**与**元改进策略（Improver）** | **高门槛受控准入**（须经反例校验与独立对照验收） | **Skill**：窄范围文本技能（证据 + 适用边界 + 反例）<br>**Improver**：可演进策略 JSON（`evo.strategy.v1`，改进「如何提炼、过滤和生成经验」） |

- **双向血缘追溯与级联撤销**：每一份派生候选（`Skill` / `Improver`）及优化历史观察记录（`HS04`）均强绑定上游事实与证据 ID；一旦上游证据被发现污染或撤销，系统沿血缘链自动执行级联撤销与清理修复，确保活跃资产库随时可审计、可回滚。
- **全生命周期技能治理**：技能不再「只增不减」。运行时持续追踪技能在真实任务中的贡献度（Application 回执），强制按 Claim / 实例 / 节点作用域实施容量准入，按实测效用淘汰或归档低效资产，并严格限制单次 `Prepare` 快照的挂载上限。

### 2. 为什么需要版本演进链与反例保留（拒绝「总结即学习」）

在长程编码与复杂工具调用中，单纯的模型总结必然丢失**曾尝试但被回退的失败方案**以及**不再处于当前 HEAD 的中间演进细节**。RSIAgent 在进化链路中强制保留完整演进脉络：

- **有界原子编辑与版本演进链**：候选资产沿 `Proposed → Validated → AcceptancePassed → Approved → Canary → Active`（及 `Retired / Rejected / Revoked`）形成不可篡改的版本演进链，精确记录每次策略或技能修订的差分、逐编辑观察假设标注（`HS03`）与原因，而非用新文本直接覆盖历史。
- **反例（Counterexample）一等公民**：任何新 Skill 除声明适用条件外，必须显式保留反例与失效边界，防止旧坑重踩。
- **结构性递归 ≠ 有效性递归**：修改了改进机制（Structural Recursion）不代表变得更强；只有当新 `Improver` 在同等资源预算、固定保护锚点与独立留出任务（Held-out Tasks）上产生实测更优的后继资产且不退化历史已解任务时，才承认有效性递归（Effective Recursion）。

---

## 自主程度阶梯（B0–L5）

阶梯评价的是**谁控制改进决策与演进深度**，而非底层模型的基础智商：

| 层级 | 名称 | 在 RSIAgent 中的工程落点 |
| --- | --- | --- |
| **B0** | 任务内纠错 | 仅修正当前会话输出，不产生任何跨会话持久候选 |
| **L1** | 执行自主 | 在受控边界内执行人类指定的持久更新（技能或策略补丁） |
| **L2** | 策略自主 | 在已开放的方法空间中自主选择改进手段（`evo.strategy.v1` Improver） |
| **L3** | 经验获取自主 | 根据 `Feedback` 失败分类与学习者当前状态，自主决定下一步学什么、练什么 |
| **L4** | 环境适应自主 | 依据 `Application` 四阶段回执（`Attached → Observed → VerifiedBenefit`）持续自适应调整 |
| **L5** | 递归元改进 | 演进 **Improver 本身**——升级「如何提炼、过滤、评估与验收经验」的程序，并由后继轮次实际继承 |

---

## 受控进化的工程原则

**结构确实闭环、收益有独立证据、产品可安全部署——三项门禁相互独立，不能互相替代。**

1. **一次部署、单写者数据面、多宿主隔离复用**  
   共享数据目录强制单写者（`.max_connections(1)` + `WAL` + `synchronous=FULL` + 锁文件）串行化事务写入，配合安全只读 SQLite 审阅通道，杜绝多客户端并发写坏状态；按命名空间（`namespace`）、执行者（`actor`）与五类角色（`Agent` / `Host` / `Evaluator` / `Admin` / `Worker`）实施严格权限隔离。
2. **经验必须真正生效，而非停留在总结文本**  
   严格区分「已返回（Returned）→ 已挂载（Attached）→ 已观测使用（Observed）→ 已验证收益（VerifiedBenefit）」；结合正负向证据、反例保留和有界原子编辑，拒绝把模型自评或漂亮总结当成学习成果。
3. **预测必须接受现实检验，允许提前拒绝、禁止提前批准**  
   历史回放与离线仿真仅用于有限支持范围内的候选初筛；正式收益必须通过独立真实任务对照验证，采用固定保护锚点、轮换独立留出集、最小样本量、收益下限、回归上限与全链路成本比核算。
4. **改进绝不绕过治理边界**  
   以根预算、租约恢复、人工审批和原子发布约束全流程；候选仅限可演进文本与策略 JSON，默认禁止未授权代码执行、无预算付费模型调用与未监督自动发布。候选永远无权修改最终验收器、提高权限或预算上限。

---

## 发行路线图与分阶段门禁

RSIAgent 在默认档（`default_local_single_tenant`）下按严格证据门禁分阶段推进（企业多租户档位明确划出当前 v1.0–v2.1 实施范围）：

| 稳定标签 / 里程碑 | 阶段 | 当前状态 | 核心范围与硬退出门禁 |
| --- | --- | --- | --- |
| **`rsia-v1.0-kernel`** | **A-0a** | **已签发（`97d4c050`，4/4 远端 CI 全绿）** | 一期受控进化内核、冻结迁移 `0001..0008`、`pending_recheck = 0`、5 项容量项闭环、`HS01–HS04 / HS07 / HS08`、`V121–V123.a/b/c`、`/healthz` & `/v1/health`、机器台账与 CI 防漂移/RustSec 门禁（显式声明 `host_claims: none`、`R1: ci_isolated_single_author`）。 |
| **外部宿主认证** | **A-0b** | 下一步（2 周时限，不阻塞下游） | 真实外部宿主（如 Codex / Claude Code）实机联调与版本/二进制/能力面钉值认证（60 天陈旧告警 / 90 天硬过期）。 |
| **前置价值证伪** | **Gate 0** | 下一步（二期启动前的硬性 Go/No-Go 闸门） | 真实模型同预算对照试验（`Mem-Min` vs `No-Mem-Matched`，硬上限 `$450`），预登记组序贯止损，达标才批准进入二期。 |
| **`rsia-v2.0-memory`** | **A-1 / A-2** | 需先通过 Gate 0 | 默认档动态记忆底座（`0009`）、`PrepareV2`、独立运行时记忆槽、自然键作用域晋升、`rsia-checkpoint` 与万级种子确定性仿真（DST）。 |
| **`rsia-v2.1-evolved`** | **A-3** | 需先通过 A-2 | 条件经验→候选技能留一剥离整包复测与形式授权面原子回滚合同（`POST /v1/formal/release.rollback`）。 |

---

## 研究基础与工程借鉴

项目依据《**RSIAgent v4.7 定稿：受控递归自我改进系统工程实施方案**》这一唯一规范真源，参考以下前沿研究与公开工程体系推进独立 Clean-Room Rust 实现：

- **[Dream-RSI: Recursive Self-Improvement through Evolving Worlds](https://arxiv.org/pdf/2609.14858v1)**（论文）  
  [arXiv:2609.14858 · v1](https://arxiv.org/pdf/2609.14858v1)：借鉴生成与探索解耦、历史探索回放、离线「做梦」仿真与策略筛选机制。  
  参与机构：Google、Google DeepMind、马里兰大学（UMD）、弗吉尼亚大学（UVA）；作者包括 Tong Zheng、Zheng Zhang 等。

- **[The Last AI Built by Humans: Toward Genuine Recursive Self-Improvement](https://arxiv.org/pdf/2609.11873v2)**（论文）  
  [arXiv:2609.11873 · v2](https://arxiv.org/pdf/2609.11873v2)：参考 RSI 自主性分级框架（B0–L5），重点吸收学习者状态条件化的经验获取（L3），以及改进机制的跨代继承与元改良（L5）。  
  参与机构：上海交通大学、Theseus Labs、清华大学、字节跳动、面壁智能、小红书、上海人工智能实验室、Humanlaya、Agent-Native Research Lab、Frontis.AI；作者包括 Zhiyuan Liu（刘知远）、Bowen Zhou（周伯文）、Guoliang Li（李国良）、Fan Wu（吴帆）等。

- **[Memory Beyond Recall](https://arxiv.org/abs/2606.09483) & [Tencent-Hunyuan/Hy-Memory](https://github.com/Tencent-Hunyuan/Hy-Memory)**（论文与公开参考系统）  
  [arXiv:2606.09483](https://arxiv.org/abs/2606.09483)（EMNLP 2026）及腾讯混元发布的 [Hy-Memory / MemHub](https://github.com/Tencent-Hunyuan/Hy-Memory)：借鉴其 System 1 / System 2 双系统认知演进分工、生产力与编码场景的「会话事实 ↔ 可复用经验」双层解耦与双向溯源、代码版本演进差分链（Diff Chain）设计，以及跨宿主单写者受控运行时的治理范式。

- **[Harness²](https://arxiv.org/abs/2610.14224v1) & [google-research/harness2](https://github.com/google-research/harness2/tree/1cfe254e8d25b15f37048c3730134686abe60335)**（论文与公开参考系统，固定提交 `1cfe254e`，Apache-2.0）  
  一期仅以纯 Rust 独立重写可核查工程机制：`HS01`（默认关闭的 `development.probe_compose` 探索合成）、`HS02`（同一步有界候选多样性）、`HS03`（逐编辑观察假设标注）、`HS04`（复用 `OptimizationHistory` 绑定来源与不确定性）、`HS07`（参数截断单独计数）与 `HS08`（4 阶段根预算与完整失败分母），由 `V121–V123` 自动化闭环校验；`HS05 / HS06` 一期排除。上游论文、README 数据与 demo 输出一律不作为本项目的效果证明或验收阈值。

- **[RSI-Harness](https://github.com/CosmosMind-ai/RSI-Harness/tree/33c4f8dfac4359987f2e814e187de67c332498de)**（固定提交 `33c4f8df`）与 **[Microsoft SkillOpt](https://github.com/microsoft/SkillOpt/tree/79124b37e9a6371e13b753f8bcd7adb1e493ade1)**（固定提交 `79124b37`）  
  吸收版本化资产、历史经验提炼、轨迹归因分析与技能内容有界优化思路；不整体移植上游运行时，也不将上游实验结果视为本项目的效果证明。

---

## 验证路线与边界声明

**G0–G5 分阶段门禁**与 **V001–V123 验收场景族**逐作用域推进：从配置优先级定位任务开始验证真实端到端闭环，再扩展至历史回放、探索合成与来源/许可隔离合规（`V121–V123`）、课程学习、L5 元改良对照实验，以及跨宿主兼容性、故障恢复和部署安全验证。

本项目并非上述论文或参考仓库的官方实现或完整复现。跨域通用性与循环进化是设计目标，实际支持范围和改进收益以独立验证结果为准。感谢相关研究者与社区贡献者。

**当前已落地（Stage A-0a / `rsia-v1.0-kernel` 一期内核封板）：**

- 6 个 Rust workspace crate（`evo-core`、`evo-storage`、`evo-engine`、`evo-mcp`、`evo-http`、`rsia` CLI）全仓测试、格式化与 `clippy -D warnings` 全绿
- 冻结一期 7 份 SQLite 迁移（`0001, 0002, 0004, 0005, 0006, 0007, 0008`；无 `0003`、未混入二期 `0009`）、单写者持久化、只读安全审阅通道、单一来源管理注册表、`§7.2.3` 只读三重修复门禁，以及全量 `CapacityItem` 容量闭环（零伪生产者）
- 一期 `Harness²` 采纳机制（`HS01` 默认关闭 `development.probe_compose.{enable,disable}`、`HS02`、`HS03`、`HS04`、`HS07`、`HS08`）与 `V121`、`V122.a–g`、双轨 Python + Rust `V123.a/b/c` 自动化套件
- 零副作用 `GET /healthz` 与纯只读鉴权 `GET /v1/health` 端点及优雅关停接线
- 机器生成台账（`governance/decisions.toml` + `scripts/gen_ledger.py` → `docs/generated-ledger.md` & `reports/generated-ledger.json`）、`pending_recheck = 0`、`open_pr_records = 0`，并接入 CI `ledger-drift-check` / `V123` / `check_rustsec_gate` / 迁移校验和门禁
- 固定工具链、锁死构建输入、非 Rust 交付登记、零 copyleft 传递依赖许可清单及项目许可机检守卫

**截至 2026-12-18，以下明确不宣称：**

- 外部真实宿主认证通过（Codex / Claude Code；`E06` 与 `E16.4` 外部实测切片在 Stage A-0b 前保持 `blocked_or_waived`，`host_claims = "none (reference_host_structural_only)"`）
- 独立二次人工验收（当前为 `review_independence = "ci_isolated_single_author"`）
- 真实付费模型实验、实测有效递归收益或 Gate 0 / `E14` / `E15` 效果成立（`effect = not_claimed`，默认货币预算为 `0`）
- 企业多租户保证（当前为 `guarantee_tier = "default_local_single_tenant"`）或二期动态记忆能力（`0009` / `PrepareV2` / `v2.0-memory`）
- `repair_template.register` / `direction_hint.register` 的生产写入接线（维持 `400 management_operation_not_wired`）、`HS05 / HS06`（一期排除），或由非生产评价支撑的生产批准、灰度与 Active

---

## 许可

RSIAgent 采用对学术与开发者友好的源码可用许可（`source_available_personal_noncommercial_free`）：

- **个人、学术研究、教学与非商业技术评估免费**：个人开发者、高校、科研院所、非营利机构及工程团队，均可出于个人学习、学术研究、教学演示、基准评测及内部非商业技术评估目的，免费使用、复制、修改和运行本项目。
- **允许开源 Fork、学术复现与非商业分享**：在完整保留原始版权声明与 [`LICENSE`](LICENSE) 文本的前提下，欢迎自由 Fork 本仓库、发布学术复现代码，或在非商业前提下向社区分享修改与补丁。
- **商业化生产与创收使用需事先授权**：将 RSIAgent 用于商业化生产运营、作为付费或托管云服务（SaaS/PaaS）对外提供，或将其集成、打包、分发至商业产品或创收服务中，需事先获得 Acosmi 书面授权（联系邮箱：[fushihua@acosmi.com](mailto:fushihua@acosmi.com)，官网：[acosmi.com](https://acosmi.com)）。

根目录 [`LICENSE`](LICENSE) 载明完整中英双语条款；第三方组件与材料的许可及声明仍适用于其对应材料。Workspace crate 保持不发布。
