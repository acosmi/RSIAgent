<p align="center">
  <img src="docs/assets/rsia-banner.jpg" alt="RSIAgent" width="100%">
</p>

<h1 align="center">RSIAgent</h1>

<p align="center">
  <b>萬物皆可 RSI —— 面向跨域應用的通用受控遞迴自我改進執行時期</b><br>
  不僅把當前任務做得更好，更持續改進「如何變得更強」。
</p>

<p align="center">
  <a href="#快速安裝與上手"><img src="https://img.shields.io/badge/%E4%B8%80%E5%9D%80%E5%AE%89%E8%A3%9D-Agent%20Skill-f28c45?style=flat-square" alt="單網址全流程安裝技能"></a>
  <a href="#發行路線圖與分階段閘門"><img src="https://img.shields.io/badge/%E7%99%BC%E8%A1%8C-rsia--v1.0--kernel-149954?style=flat-square" alt="發行標籤"></a>
  <a href="#核心架構雙環認知與受控進化"><img src="https://img.shields.io/badge/%E6%9E%B6%E6%A7%8B-%E9%9B%99%E7%92%B0%E8%AA%8D%E7%9F%A5%E8%88%87%E9%80%B2%E5%8C%96-007ec6?style=flat-square" alt="核心架構"></a>
  <a href="#雙層事實資產管線與版本演進鏈"><img src="https://img.shields.io/badge/%E8%B3%87%E6%96%99%E9%9D%A2-%E4%BA%8B%E5%AF%A6%E8%88%87%E8%B3%87%E7%94%A2%E9%9B%99%E5%B1%A4%E7%AE%A1%E7%B7%9A-00897b?style=flat-square" alt="雙層管線"></a>
  <a href="#自主程度階梯b0l5"><img src="https://img.shields.io/badge/%E8%87%AA%E4%B8%BB%E9%9A%8E%E6%A2%AF-B0--L5-2e7d32?style=flat-square" alt="B0-L5 自主階梯"></a>
  <a href="docs/generated-ledger.md"><img src="https://img.shields.io/badge/%E6%A9%9F%E5%99%A8%E5%B8%B3%E5%86%8A-Generated%20Ledger-e65100?style=flat-square" alt="機器生成驗證帳冊"></a>
  <a href="https://acosmi.com"><img src="https://img.shields.io/badge/%E5%AE%98%E7%B6%B2-Acosmi-0052d9?style=flat-square" alt="Acosmi"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/%E6%8E%88%E6%AC%8A-Source--Available%20(Non--Commercial)-4c6ef5?style=flat-square" alt="授權條款"></a>
</p>

<p align="center">
  <a href="README.md">English</a> ·
  <a href="README.zh-CN.md">简体中文</a> ·
  <b>繁體中文</b> ·
  <a href="README.ja.md">日本語</a> ·
  <a href="README.ko.md">한국어</a> ·
  <a href="README.de.md">Deutsch</a> ·
  <a href="README.fr.md">Français</a> ·
  <a href="README.es.md">Español</a> ·
  <a href="README.pt.md">Português</a> ·
  <a href="README.ru.md">Русский</a>
</p>

**RSIAgent** 是以 **Rust** 打造的獨立受控遞迴自我改進執行時期（Controlled Recursive Self-Improvement Runtime）。它將外部智能體的「線上業務執行」與「離線自我進化治理」徹底解耦：各類程式設計助手、通用智能體與可信宿主（如 Claude Code、Cursor、Codex、Antigravity、OpenCode 及自研業務 Agent）透過 **stdio MCP、本機 HTTP 與 CLI** 接入同一本機優先執行時期與受控資料目錄，在角色授權、預算邊界與獨立驗收閘門下，將實戰經驗沉澱為可持久化、可跨代繼承的**任務技能（`Skill`）**與**元改進策略本身（`Improver`）**。**你只需專注業務邏輯本身，無須為每個場景反覆設計與重造自我增強基礎設施。**

> **當前發行（2026-12-18）：** Stage A-0a 穩定標籤 [`rsia-v1.0-kernel`](https://github.com/acosmi/RSIAgent/releases/tag/rsia-v1.0-kernel)（`97d4c050`）已正式簽發，**4 條遠端 GitHub Actions CI 全數通過**（`Rust CI`、`Dependency audit`、`Non-Rust delivery`、`Offline build kit`），基線規範 **v4.7**（`6e0ef9e3...`）。機器驗證帳冊：[docs/generated-ledger.md](docs/generated-ledger.md) · [reports/generated-ledger.json](reports/generated-ledger.json)。  
> **明確邊界聲明：** `guarantee_tier: default_local_single_tenant` · `host_claims: none (reference_host_structural_only)` · `review_independence: ci_isolated_single_author` · `effect: not_claimed`。第一期核心封板不代表外部真實宿主認證通過（Stage A-0b）、實測付費大模型收益成立（Gate 0 / E14–E15）或第二期動態記憶上線（`v2.0-memory`）。

---

## 快速安裝與上手

### 1. 單網址全流程安裝技能（推薦：交給 AI 智能體自動完成）

將下面這**一個網址**交給你的智能體（**Antigravity、Claude Code、Cursor、Codex、OpenCode** 等），即可自動完成：環境預檢 → 精確 `1.98.1` 工具鏈 → 檢出 `rsia-v1.0-kernel` 標籤並以 `--locked` 編譯安裝 → 建立 `0700` 私有資料目錄 → 接入 stdio MCP 或本機 HTTP 常駐服務 → 握手／探活自檢與安全解除安裝：

```text
https://raw.githubusercontent.com/acosmi/RSIAgent/main/skills/install-rsiagent/SKILL.md
```

- 儲存庫內正本：[skills/install-rsiagent/SKILL.md](skills/install-rsiagent/SKILL.md)（支援 Linux / macOS；內建中國大陸 `rsproxy.cn` Rustup + Cargo 稀疏鏡像選項與 `RSIA_REPO_URL` 自訂鏡像拉取及精確提交雜湊驗證）。

### 2. 手動快速安裝（Linux / macOS）

```bash
git clone https://github.com/acosmi/RSIAgent.git && cd RSIAgent
git checkout --detach rsia-v1.0-kernel
cargo build --release --locked -p rsia
install -d -m 0755 ~/.local/bin && install -m 0755 target/release/rsia ~/.local/bin/rsia
install -d -m 0700 ~/.local/share/rsiagent
```

以 **stdio MCP** 接入宿主（直接使用宿主自身模型配額，零外部 API 費用）：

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

### 3. CLI 與服務入口

CLI 入口（`apps/rsia`）將智能體工具面與管理審閱面嚴格分離（預設引導使用 `model_id = "disabled"` 與 `ToolOnly` 能力；未設定 HTTP 驗證權杖時，本機回環 `GET /healthz` 仍回傳 `200 {"status":"ok"}`，而 `/v1/health` 及所有 `/v1/*` 敏感路由以 `503 authentication_not_configured` 失敗關閉）。由於 `rsia mcp` 與 `rsia serve` 都會對 `--data` 所在目錄持有獨佔系統鎖（`.rsia.lock`），**切勿對同一資料目錄同時啟動兩者**：

- `rsia mcp` — 透過 **stdio**（`transport-io`）提供 4 個智能體執行時期 MCP 工具（`evo_prepare`、`evo_feedback`、`evo_propose`、`evo_inspect`），啟動時固定 Agent 身分（`--namespace` 預設 `default`，`--actor` 預設 `stdio-agent`；不使用亦不接受任何驗證權杖）。
- `rsia serve` — 啟動經身分驗證的本機 HTTP API（`/v1/tools/*`、`/v1/host/*`、`/v1/manage/*`）與標準健康探測服務（`--bind` 預設 `127.0.0.1:7788`，`--namespace` 預設 `default`；請務必傳入獨立 `0700` 目錄內的絕對路徑而非裸檔名；透過環境變數讀取最多 4 組互不相同的角色權杖 `RSIA_HTTP_TOKEN`、`RSIA_HOST_TOKEN`、`RSIA_ADMIN_TOKEN`、`RSIA_EVALUATOR_TOKEN`，每組長度 `16..=4096` 位元組）：
  - `GET /healthz` — 零副作用、免驗證的回環存活檢查（嚴格校驗回環 `ConnectInfo`，非回環或缺少對端位址一律 `403`，忽略轉發標頭；於 `SIGINT`/`SIGTERM` 優雅停機排空期間回傳 `503 shutting_down`）。
  - `GET /v1/health` — 經身分驗證（`Agent | Host | Admin | Evaluator`）的純唯讀狀態端點，回傳 `version`、`git_sha`、7 份凍結 `schema_digests`、`guarantee_tier`、`capability_level`、`host_claims`、`bank_epoch_id` 與 `enabled_capabilities`。
- `rsia manage <operation>` — 提交或查詢經身分驗證的管理與演進作業（`--url` 預設 `http://127.0.0.1:7788`；僅從環境變數讀取 `RSIA_MANAGEMENT_TOKEN`，支援 `--request-file` 與 `--job-id`）。
- `rsia review --kind <typed_candidate|stage_fact|formal_report> --id <id> [--detail metadata|exact]` — 透過唯讀 `Role::Admin` 安全通道審閱已存候選、階段事實與正式報告（從環境變數讀取 `RSIA_MANAGEMENT_TOKEN`，須對應 `RSIA_ADMIN_TOKEN`）。

### 4. 標準宿主閉環（7 步受控演進）

1. **啟動執行時期**：以 stdio MCP（`rsia mcp`）或本機 HTTP（`rsia serve`）掛載 RSIAgent，並透過 MCP 握手或 `/healthz` 與 `/v1/health` 確認就緒狀態。  
2. **Prepare（快照裝配）**：提交任務目標與宿主能力，取得目前版本鎖定的活躍技能快照。  
3. **執行業務任務**：宿主智能體於自身環境中完成編碼、分析或工具呼叫，不受進化路徑阻塞。  
4. **Feedback（回饋歸類）**：回報執行結果與失敗類別（推理、領域知識、工具呼叫等）。  
5. **Proposal（候選提煉）**：從可學習失敗中產出攜帶證據、適用邊界與反例的有界候選資產。  
6. **Evaluation & Release（驗收與發布）**：獨立 `Evaluator` 驗收通過 → 審批（`Approved`）→ 灰階（`Canary`）→ 啟用（`Active`）。  
7. **Application（生效回執）**：後續任務回傳 `Returned → Attached → Observed → VerifiedBenefit` 閉環證據。

### 5. 儲存庫結構

```text
apps/rsia           CLI 與常駐服務入口 (serve / mcp / manage / review)
crates/evo-core     核心領域契約、角色權限、狀態機與驗收規則
crates/evo-storage  單寫者持久化（凍結遷移 0001..0008）、唯讀審閱、血緣追溯與預算帳本
crates/evo-engine   受控改進作業、回放評估、探索合成（HS01-04/08）與候選演進引擎
crates/evo-mcp      stdio MCP 協定轉接層（智能體工具與管理介面嚴格隔離）
crates/evo-http     經身分驗證的本機 HTTP 服務（/v1/*、/healthz、/v1/health）
skills/             單網址全流程 Agent 安裝技能（skills/install-rsiagent/SKILL.md）
governance/         精簡人工裁決表（decisions.toml），驅動決定性帳冊生成
reports/            派生支援範圍索引（support-scope.json）與機器帳冊（generated-ledger.json）
scripts/            CI 校驗與帳冊生成腳本（gen_ledger.py、check_harness2_v123.py、check_rustsec_gate.py、check_support_scope.py、check_build_inputs.py）
docs/               機器生成驗證帳冊（generated-ledger.md）、實施帳冊與相依性登記清單
```

---

## 核心架構：雙環認知與受控進化

傳統 Agent 的「自我改進」往往停留在臨時反思提示詞拼接，或只增不減的技能堆疊（`Add only`）——不僅拉高線上延遲，還會因雜訊或相互衝突的經驗混入而引發檢索漂移（Library Drift）。RSIAgent 借鑑認知科學的**雙系統（System 1 快執行 + System 2 慢演進）**架構，將執行時期劃分為兩條延遲與權限截然不同的閉環：

```text
外部智能體 / 多宿主用戶端 (Claude Code / Cursor / Codex / Antigravity / Custom Agents)
        │  stdio MCP · HTTP (/v1/*, /healthz, /v1/health) · CLI
        ▼
┌──────────────────────────────────────────────────────────────────────┐
│ RSIAgent Runtime (Rust) — 單一執行時期 · 單寫者 SQLite 資料平面       │
│                                                                      │
│  [System 1 · 線上快路徑]  Prepare 快照裝配 ──► 任務執行 ──► Feedback │
│                           與 Application 四階段回執（零進化阻塞）     │
│                                    │                                 │
│                                    ▼ 不可信證據入庫（單寫者事實層）   │
│  [System 2 · 離線慢演進]  可學習失敗歸因 ──► 回放 / 可選 Probe-Compose│
│                           ──► 候選生成與反例消解 ──► 獨立 Evaluator  │
│                           ──► 人工審批 / 灰階 Canary / 原子 Active    │
└──────────────────────────────────────────────────────────────────────┘
```

| 維度 | System 1：線上任務執行環（快路徑） | System 2：受控遞迴進化環（慢演進） |
| --- | --- | --- |
| **核心職責** | 依據當前任務目標與宿主能力，裝配有界活躍技能快照並原樣記錄真實執行軌跡 | 從累積軌跡中辨識可學習失敗，離線生成、回放、可選探索合成（預設關閉）、篩選並驗收新候選資產 |
| **模型開銷** | 預設零額外 LLM 呼叫（`ToolOnly` 快照裝配），絕不阻塞宿主關鍵路徑 | 非同步作業排程，嚴格受根預算（`Budget`）、完整失敗分母與可恢復租約（Lease）約束 |
| **操作物件** | 凍結的唯讀活躍快照（Active Snapshot）與僅追加寫入的階段事實／回執 | 版本化 **Skill**（任務方法）與 **Improver**（元改進策略 JSON `evo.strategy.v1`） |
| **安全邊界** | 外部輸入與軌跡一律視為**不可信資料**，絕不作為可執行指令或自我授權依據 | 獨立 `Evaluator` 對照驗收 + 人工審批／灰階／原子發布；候選永不自批自發 |

---

## 雙層「事實—資產」管線與版本演進鏈

借鑑長程生產力與軟體工程記憶架構設計，RSIAgent 拒絕儲存含糊摘要或未經修剪的技能堆積，而是將每一次任務軌跡沉澱為**具雙向血緣追溯的雙層管線**與**版本演進鏈**：

### 1. 原樣階段事實層 ↔ 高門檻可演進資產層

| 層級 | 記錄內容 | 准入策略 | 核心結構與治理契約 |
| --- | --- | --- | --- |
| **事實層（`StageFact` & 回執）** | 該次任務實際發生的事：目標、工具軌跡、成功／失敗分類、參數截斷覆蓋計數（`HS07`）、四階段生效回執 | **零門檻原樣留存**（Append-only 不可竄改紀錄） | 追蹤 `Returned → Attached → Observed → VerifiedBenefit` 四階段回執，如實保留正向與負向結果 |
| **資產層（`Skill` & `Improver`）** | 未來遇見同類任務時可重用的方法（**Skill**），以及未來改進經驗提煉程序的元策略（**Improver**） | **高門檻閘門准入**（須通過反例校驗與獨立對照驗收） | **Skill**：窄範圍文字技能（證據 + 適用邊界 + 反例）<br>**Improver**：可演進策略 JSON（`evo.strategy.v1`，規範如何提煉、過濾與驗收經驗） |

- **雙向血緣追溯與級聯撤銷**：每一份派生候選（`Skill` 或 `Improver`）及最佳化歷史觀察紀錄（`HS04`）皆在密碼學與關聯層級強綁定上游階段事實與證據 ID。一旦上游證據被發現污染或遭撤銷，系統會沿血緣鏈自動執行級聯撤銷與清理修復，確保活躍狀態始終可稽核、可復原。
- **全生命週期技能維護（非「只增不減」）**：技能是具備完整生命週期的版本化候選。RSIAgent 透過 `Application` 回執持續追蹤下游實際貢獻，強制執行按 Claim 與實例作用域的容量上限，限制單次 `Prepare` 快照掛載的活躍技能數量，並依據實測效用而非存續時間淘汰或歸檔低效資產。

### 2. 為何需要版本演進鏈與反例保留（摘要 ≠ 學習）

在長程程式開發與複雜工具呼叫場景中，單純文字摘要必然遺失**曾嘗試卻被回退的失敗方案**、**負向軌跡**，以及**已不在目前 `HEAD` 上的中間修訂細節**。RSIAgent 強制保留精確演進脈絡：

- **有界原子編輯與狀態演進鏈**：候選資產沿 `Proposed → Validated → AcceptancePassed → Approved → Canary → Active`（及 `Retired / Rejected / Revoked`）演進，完整保留每次修訂的精確差分、逐編輯觀察假設標註（`HS03`）與變更理由，絕不原地覆寫歷史。
- **反例（Counterexample）一等公民**：每份技能提案皆須明列適用邊界與反例，使後續執行同時掌握「何時適用」與「何時不可套用」。
- **結構性遞迴 ≠ 有效性遞迴**：修改了改進機制（Structural Recursion）並不代表變得更強；唯有當新 `Improver` 在同等預算下、於固定保護錨點與獨立留出泛化任務（Held-out Tasks）上產出實測效用更高的後繼技能且對既往已解任務零退化時，才認定達成有效性遞迴（Effective Recursion）。

---

## 自主程度階梯（B0–L5）

此階梯評量的是**誰掌控改進決策與演進深度**，而非底層基礎模型的原始智商：

| 層級 | 名稱 | 在 RSIAgent 中的工程落點 |
| --- | --- | --- |
| **B0** | 任務內糾錯 | 僅修正當前工作階段輸出，不產生任何跨工作階段持久候選 |
| **L1** | 執行自主 | 在受控治理邊界內套用人類指定的持久更新（技能或策略修補） |
| **L2** | 策略自主 | 在允許的改進方法空間中自主選擇改進手段（`evo.strategy.v1` Improver） |
| **L3** | 經驗獲取自主 | 依據 `Feedback` 失敗分類與學習者目前狀態，自主決定下一步要學習或演練的內容 |
| **L4** | 環境適應自主 | 依據四階段 `Application` 回執（`Attached → Observed → VerifiedBenefit`）持續自適應調整 |
| **L5** | 遞迴元改進 | 演進 **Improver 本身**——升級「如何提煉、過濾與驗收經驗」的程序，並由後續世代實際繼承 |

---

## 受控進化的工程原則

**結構閉環、獨立收益證據、以及可安全部署的產品——三項閘門彼此獨立，互不替代。**

1. **單一執行時期、單寫者資料平面、多宿主隔離重用**  
   共享資料目錄以單寫者（`.max_connections(1)` + `WAL` + `synchronous=FULL` + 鎖檔）序列化持久寫入，並搭配安全唯讀 SQLite 讀取通道供審閱查核；依命名空間（`namespace`）、執行者（`actor`）與五種明確角色（`Agent` / `Host` / `Evaluator` / `Admin` / `Worker`）實施權限隔離。
2. **經驗必須證明真實下游效用**  
   執行時期嚴格區分 `Returned → Attached → Observed → VerifiedBenefit` 回執，結合正負向證據與保留反例，拒絕將模型自評當作學習成立的證據。
3. **預測必須接受留出現實檢驗（允許提前拒絕，禁止提前批准）**  
   歷史回放與離線模擬僅用於有界候選初篩；正式收益須經獨立評估，在固定保護錨點與輪換留出任務上通過最小樣本數、收益下限、回歸上限與全成本比約束。
4. **進化絕不繞過治理邊界**  
   根預算、租約恢復、人工審批與原子發布約束所有狀態轉換。候選資產嚴格限定於可演進文字與 `evo.strategy.v1` JSON——絕不包含任意可執行程式碼、無人監管的自動發布，或未列預算的付費模型呼叫。

---

## 發行路線圖與分階段閘門

RSIAgent 在預設保證層級（`default_local_single_tenant`）下依嚴格證據閘門分階段推進（企業多租戶能力明確排除在目前 v1.0–v2.1 範圍之外）：

| 里程碑 / 標籤 | 階段 | 目前狀態 | 範圍與硬性退出閘門 |
| --- | --- | --- | --- |
| **`rsia-v1.0-kernel`** | **A-0a** | **已發行（`97d4c050`，4/4 遠端 CI 全綠）** | 第一期受控進化核心、凍結遷移 `0001..0008`、`pending_recheck = 0`、5 項容量項閉環、`HS01–HS04 / HS07 / HS08`、`V121–V123.a/b/c`、`/healthz` 與 `/v1/health`、機器生成帳冊與 CI 防漂移／RustSec 豁免閘門（`host_claims: none`、`R1: ci_isolated_single_author`）。 |
| **外部宿主認證** | **A-0b** | 下一步（2 週時程，不阻塞下游） | 真實外部宿主（如 Codex / Claude Code）實機驗證，含版本／二進位／能力面釘值與漂移過期機制（60 天陳舊告警／90 天硬阻斷）。 |
| **前置價值證偽** | **Gate 0** | 下一步（第二期啟動前硬性 Go/No-Go 閘門） | 真實模型同預算對照試驗（`Mem-Min` vs `No-Mem-Matched`，硬上限 `$450`），依預登記群組序貫止損規則判定是否啟動第二期。 |
| **`rsia-v2.0-memory`** | **A-1 / A-2** | 須先通過 Gate 0 | 預設層級動態記憶底座（`0009`）、`PrepareV2`、執行時期記憶槽、自然鍵作用域晉升、`rsia-checkpoint` 與萬級種子決定性模擬（DST）。 |
| **`rsia-v2.1-evolved`** | **A-3** | 須先通過 A-2 | 條件經驗 → 候選技能留一剝離消融重評，以及正式回滾 SLA 合約（`POST /v1/formal/release.rollback`）。 |

---

## 研究基礎與工程借鑑

本專案以規範性文件《**RSIAgent v4.7 定稿：受控遞迴自我改進系統工程實施方案**》為準據，參考以下研究論文與公開工程參考系統推進獨立 Clean-Room Rust 實作：

- **[Dream-RSI: Recursive Self-Improvement through Evolving Worlds](https://arxiv.org/pdf/2609.14858v1)** *(論文)*  
  [arXiv:2609.14858 · v1](https://arxiv.org/pdf/2609.14858v1)：啟發生成與探索解耦、歷史探索回放、離線「做夢」模擬與策略篩選機制。  
  參與機構：Google、Google DeepMind、馬里蘭大學（UMD）、維吉尼亞大學（UVA）；作者包含 Tong Zheng、Zheng Zhang 等。

- **[The Last AI Built by Humans: Toward Genuine Recursive Self-Improvement](https://arxiv.org/pdf/2609.11873v2)** *(論文)*  
  [arXiv:2609.11873 · v2](https://arxiv.org/pdf/2609.11873v2)：啟發 B0–L5 RSI 自主性分級架構、依學習者狀態條件化的經驗獲取（L3），以及改進程序的跨代繼承與元改良（L5）。  
  參與機構：上海交通大學、Theseus Labs、清華大學、字節跳動、面壁智能、小紅書、上海人工智慧實驗室、Humanlaya、Agent-Native Research Lab、Frontis.AI；作者包含 Zhiyuan Liu（劉知遠）、Bowen Zhou（周伯文）、Guoliang Li（李國良）、Fan Wu（吳帆）等。

- **[Memory Beyond Recall](https://arxiv.org/abs/2606.09483) & [Tencent-Hunyuan/Hy-Memory](https://github.com/Tencent-Hunyuan/Hy-Memory)** *(論文與公開參考系統)*  
  [arXiv:2606.09483](https://arxiv.org/abs/2606.09483)（EMNLP 2026）及騰訊混元發布的 [Hy-Memory / MemHub](https://github.com/Tencent-Hunyuan/Hy-Memory)：啟發 System 1 / System 2 認知分工、具雙向血緣的「工作階段事實 ↔ 可重用經驗」雙層管線、程式碼軌跡版本演進差分鏈設計，以及本機優先單寫者跨宿主執行時期模型。

- **[Harness²](https://arxiv.org/abs/2610.14224v1) & [google-research/harness2](https://github.com/google-research/harness2/tree/1cfe254e8d25b15f37048c3730134686abe60335)** *(論文與公開參考系統，固定提交 `1cfe254e`，Apache-2.0)*  
  啟發第一期 Clean-Room 機制：`HS01`（預設關閉之 `development.probe_compose`）、`HS02`（同步驟有界候選多樣性）、`HS03`（逐編輯觀察假設標註）、`HS04`（於 `OptimizationHistory` 綁定來源與不確定性）、`HS07`（參數截斷單獨計數）與 `HS08`（4 階段根預算與完整失敗分母核算），並由 `V121–V123` 自動驗證（`HS05` / `HS06` 於第一期排除）。上游論文、README 數據與展示結果嚴格排除於 RSIAgent 證據與門檻之外。

- **[RSI-Harness](https://github.com/CosmosMind-ai/RSI-Harness/tree/33c4f8dfac4359987f2e814e187de67c332498de)**（固定提交 `33c4f8df`）與 **[Microsoft SkillOpt](https://github.com/microsoft/SkillOpt/tree/79124b37e9a6371e13b753f8bcd7adb1e493ade1)**（固定提交 `79124b37`）  
  啟發版本化資產管理、歷史經驗提煉、軌跡歸因分析與有界技能精煉；不整體移植上游執行時期，亦不將上游基準數據宣稱為本儲存庫之效果證明。

---

## 驗證路線與邊界聲明

**G0–G5 分階段閘門**與 **V001–V123 驗證情境族**逐一推進作用域：自端對端設定優先權定位任務起步，陸續擴展至歷史回放、探索合成與來源／授權合規（`V121–V123`）、課程學習、L5 元改進對照實驗、跨宿主相容性、故障復原與部署安全。

本儲存庫為**執行時期與契約介面**，並非模型權重訓練程式碼庫，亦非所引論文或參考儲存庫的官方實作或完整複現。誠摯感謝相關研究人員與社群貢獻者。

**目前樹中已落實項目（Stage A-0a / `rsia-v1.0-kernel` 核心封板）：**

- Workspace crates `evo-core`、`evo-storage`、`evo-engine`、`evo-mcp`、`evo-http` 與 `rsia` CLI（`serve` / `mcp` / `manage` / `review`）
- 凍結第一期 7 份 SQLite 遷移（`0001, 0002, 0004, 0005, 0006, 0007, 0008`；無 `0003`，未混入第二期 `0009`）、單寫者持久化、安全唯讀 SQLite 審閱、單一來源管理註冊表、失敗關閉之時鐘與修復血緣閘門（`§7.2.3`），以及全量 `CapacityItem` 容量核算閉環（零偽造生產者）
- 第一期 `Harness²` 機制（`HS01` 預設關閉 `development.probe_compose.{enable,disable}`、`HS02`、`HS03`、`HS04`、`HS07`、`HS08`）與自動化 `V121`、`V122.a–g` 及雙軌 Python + Rust `V123.a/b/c` 驗證套件
- 零副作用 `GET /healthz` 與經身分驗證之純唯讀 `GET /v1/health`（含優雅停機排空）
- 決定性機器生成帳冊（`governance/decisions.toml` + `scripts/gen_ledger.py` → `docs/generated-ledger.md` 與 `reports/generated-ledger.json`）、`pending_recheck = 0`、`open_pr_records = 0`，以及 CI `ledger-drift-check` / `V123` / `check_rustsec_gate` / 遷移雜湊校驗閘門
- 固定工具鏈、鎖定建置輸入、非 Rust 交付登記、零 copyleft 相依授權來源清單與專案授權機檢守衛

**截至 2026-12-18，明確不宣稱之事項：**

- 外部真實宿主認證（Codex / Claude Code；`E06` 與 `E16.4` 外部切片於 Stage A-0b 前維持 `blocked_or_waived`，`host_claims = "none (reference_host_structural_only)"`）
- 獨立第二人人工驗收（目前為 `review_independence = "ci_isolated_single_author"`）
- 真實付費模型實驗、實測有效遞迴收益或 Gate 0 / `E14` / `E15` 實證結果（`effect = not_claimed`；預設貨幣預算為 `0`）
- 企業多租戶保證（`guarantee_tier = "default_local_single_tenant"`）或第二期動態記憶功能（`0009` / `PrepareV2` / `v2.0-memory`）
- `repair_template.register` / `direction_hint.register` 的生產寫入接線（維持 `400 management_operation_not_wired`）、`HS05` / `HS06`（第一期排除），或由非生產評估支撐的生產核准、灰階與 `Active`

---

## 授權條款

RSIAgent 採用對學術研究與社群友善的原始碼可用非商業授權（`source_available_personal_noncommercial_free`）：

- **個人、學術研究、教學與非商業技術評估免費**：個人開發者、大專院校、科研機構、非營利組織及工程團隊，皆可基於個人學習、學術研究、教學展示、基準評測及內部非商業技術評估目的，免費使用、複製、修改與執行本專案。
- **允許開源 Fork、學術重現與非商業分享**：在完整保留原始著作權聲明與根目錄 [`LICENSE`](LICENSE) 條文的前提下，歡迎自由 Fork 本儲存庫、發布學術重現產物，或於非商業前提下向社群分享修改內容。
- **商業化生產與營利使用須事先取得授權**：將 RSIAgent 部署於商業生產營運、作為付費或託管雲端服務（SaaS/PaaS）對外提供，或嵌入／分發至商業產品或創收服務中，須事先取得 Acosmi 書面授權（聯繫信箱：[fushihua@acosmi.com](mailto:fushihua@acosmi.com)，官網：[acosmi.com](https://acosmi.com)）。

所有授權條款以根目錄 [`LICENSE`](LICENSE) 為準；第三方元件與材料仍適用其各自之授權條款與聲明。Workspace crates 維持不公開發布。
