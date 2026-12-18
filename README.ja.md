<p align="center">
  <img src="docs/assets/rsia-banner.jpg" alt="RSIAgent" width="100%">
</p>

<h1 align="center">RSIAgent</h1>

<p align="center">
  <b>クロスドメイン LLM エージェント向け 制御型再帰的自己改善ランタイム</b><br>
  ただ強くなるだけでなく、「いかに強くなるか」そのものを継続的に改善する。
</p>

<p align="center">
  <a href="#クイックインストールと利用開始"><img src="https://img.shields.io/badge/%E3%82%A4%E3%83%B3%E3%82%B9%E3%83%88%E3%83%BC%E3%83%AB-One--URL%20Agent%20Skill-f28c45?style=flat-square" alt="One-URL Agent Install Skill"></a>
  <a href="#リリースロードマップと段階的ゲート"><img src="https://img.shields.io/badge/%E3%83%AA%E3%83%AA%E3%83%BC%E3%82%B9-rsia--v1.0--kernel-149954?style=flat-square" alt="リリース"></a>
  <a href="#コアアーキテクチャデュアルループ認知と制御された進化"><img src="https://img.shields.io/badge/%E3%82%A2%E3%83%BC%E3%82%AD%E3%83%86%E3%82%AF%E3%83%81%E3%83%A3-%E3%83%87%E3%83%A5%E3%82%A2%E3%83%AB%E3%83%AB%E3%83%BC%E3%83%97%20RSI-007ec6?style=flat-square" alt="アーキテクチャ"></a>
  <a href="#2層ファクトアセットパイプラインとバージョン進化チェーン"><img src="https://img.shields.io/badge/%E3%83%87%E3%83%BC%E3%82%BF%E3%83%97%E3%83%AC%E3%83%BC%E3%83%B3-%E3%83%95%E3%82%A1%E3%82%AF%E3%83%88%20%E2%86%94%20%E3%82%A2%E3%82%BB%E3%83%83%E3%83%88-00897b?style=flat-square" alt="2層パイプライン"></a>
  <a href="#自律性ラダーb0l5"><img src="https://img.shields.io/badge/%E8%87%AA%E5%BE%8B%E6%80%A7-B0--L5%20%E3%83%A9%E3%83%80%E3%83%BC-2e7d32?style=flat-square" alt="B0-L5 自律性ラダー"></a>
  <a href="docs/generated-ledger.md"><img src="https://img.shields.io/badge/%E5%8F%B0%E5%B8%B3-%E6%A9%9F%E6%A2%B0%E6%A4%9C%E8%A8%BC%E6%B8%88%E3%81%BF-e65100?style=flat-square" alt="機械生成検証台帳"></a>
  <a href="https://acosmi.com"><img src="https://img.shields.io/badge/%E5%85%AC%E5%BC%8F%E3%82%B5%E3%82%A4%E3%83%88-Acosmi-0052d9?style=flat-square" alt="Acosmi"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/%E3%83%A9%E3%82%A4%E3%82%BB%E3%83%B3%E3%82%B9-Source--Available%20(Non--Commercial)-4c6ef5?style=flat-square" alt="ライセンス"></a>
</p>

<p align="center">
  <a href="README.md">English</a> ·
  <a href="README.zh-CN.md">简体中文</a> ·
  <a href="README.zh-TW.md">繁體中文</a> ·
  <b>日本語</b> ·
  <a href="README.ko.md">한국어</a> ·
  <a href="README.de.md">Deutsch</a> ·
  <a href="README.fr.md">Français</a> ·
  <a href="README.es.md">Español</a> ·
  <a href="README.pt.md">Português</a> ·
  <a href="README.ru.md">Русский</a>
</p>

**RSIAgent** は **Rust** で構築された独立型の制御型再帰的自己改善ランタイム（Controlled Recursive Self-Improvement Runtime）です。**オンラインのタスク実行**と**オフラインの自己進化ガバナンス**を明確に分離します。コーディングアシスタント、汎用エージェント、信頼されたホスト（Claude Code、Cursor、Codex、Antigravity、OpenCode、独自業務エージェントなど）は、**stdio MCP・ローカル HTTP・CLI** を通じて単一のローカルファースト／シングルライター構成ランタイム（`Prepare → Feedback → Proposal → Evaluation → Release → Application`）に接続します。厳格なロール境界・ルート予算・独立受入ゲートのもとで、実行経験を永続的かつ世代を超えて継承可能な **タスクスキル（`Skill`）** と **メタ改善戦略そのもの（`Improver`）** の双方へ昇華させます。**シナリオごとに自己改善基盤を作り直すことなく、本来の業務ロジックに集中できます。**

> **現在のリリース（2026-12-18）：** Stage A-0a タグ [`rsia-v1.0-kernel`](https://github.com/acosmi/RSIAgent/releases/tag/rsia-v1.0-kernel)（`97d4c050`）をリリース済み。**リモート GitHub Actions CI 4/4 ワークフロー全通過**（`Rust CI`、`Dependency audit`、`Non-Rust delivery`、`Offline build kit`）、規範設計書 **v4.7**（`6e0ef9e3...`）準拠。機械検証台帳：[docs/generated-ledger.md](docs/generated-ledger.md) · [reports/generated-ledger.json](reports/generated-ledger.json)。  
> **明示的な境界宣言：** `guarantee_tier: default_local_single_tenant` · `host_claims: none (reference_host_structural_only)` · `review_independence: ci_isolated_single_author` · `effect: not_claimed`。カーネル封鎖（Stage A-0a）は、実外部ホスト認証（Stage A-0b）、有料モデルでの実測改善効果（Gate 0 / E14–E15）、および Phase-2 動的メモリ（`v2.0-memory`）の達成を意味するものではありません。

---

## クイックインストールと利用開始

### 1. One-URL エージェント自動インストール（推奨：エンドツーエンド自動構築）

お使いのコーディングエージェント（**Antigravity、Claude Code、Cursor、Codex、OpenCode**）に次の URL を 1 つ渡すだけで、環境チェック・固定ツールチェーン `1.98.1`・`rsia-v1.0-kernel` からの `--locked` ビルド・`0700` データディレクトリ作成・stdio MCP またはローカル HTTP デーモン設定・疎通検証まで自動で完了します：

```text
https://raw.githubusercontent.com/acosmi/RSIAgent/main/skills/install-rsiagent/SKILL.md
```

- リポジトリ内原本：[skills/install-rsiagent/SKILL.md](skills/install-rsiagent/SKILL.md)（Linux / macOS 対応。中国本土向け `rsproxy.cn` Rustup + Cargo スパースミラー設定および厳密なコミット検証付き `RSIA_REPO_URL` カスタムミラー対応）。

### 2. 手動クイックインストール（Linux / macOS）

```bash
git clone https://github.com/acosmi/RSIAgent.git && cd RSIAgent
git checkout --detach rsia-v1.0-kernel
cargo build --release --locked -p rsia
install -d -m 0755 ~/.local/bin && install -m 0755 target/release/rsia ~/.local/bin/rsia
install -d -m 0700 ~/.local/share/rsiagent
```

**stdio MCP** 経由でホストに接続します（ホスト側のモデル枠をそのまま利用し、外部 API 追加課金はゼロ）：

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

### 3. CLI およびサービスエントリーポイント

CLI（`apps/rsia`）はエージェントツール面と認証付き管理・レビュー面を厳格に分離しています（デフォルト起動は `model_id = "disabled"` および `ToolOnly` 機能を使用。HTTP 認証トークン未設定時、ループバック `GET /healthz` は `200 {"status":"ok"}` を返しますが、`/v1/health` と全 `/v1/*` 機密ルートは `503 authentication_not_configured` でフェイルクローズします）。`rsia mcp` と `rsia serve` はいずれも `--data` ディレクトリ上の排他 OS ロック（`.rsia.lock`）を取得するため、**同一データディレクトリに対して両者を同時に起動しないでください**：

- `rsia mcp` — **stdio**（`transport-io`）経由で 4 つのエージェント MCP ツール（`evo_prepare`、`evo_feedback`、`evo_propose`、`evo_inspect`）を提供。起動時に固定された Agent ID を使用（`--namespace` のデフォルトは `default`、`--actor` は `stdio-agent`、認証トークン不要）。
- `rsia serve` — 認証付きローカル HTTP API（`/v1/tools/*`、`/v1/host/*`、`/v1/manage/*`）と標準ヘルスプローブを提供（`--bind` のデフォルトは `127.0.0.1:7788`、`--namespace` は `default`。ベアファイル名ではなく専用の `0700` ディレクトリ内パスを指定してください。環境変数から最大 4 つの互いに異なるロールトークン `RSIA_HTTP_TOKEN`、`RSIA_HOST_TOKEN`、`RSIA_ADMIN_TOKEN`、`RSIA_EVALUATOR_TOKEN`（各 `16..=4096` バイト）を読み込みます）：
  - `GET /healthz` — 副作用ゼロ・未認証のライブネスチェック。ループバック接続に厳密制限（それ以外は `403`、転送ヘッダは無視、`SIGINT`/`SIGTERM` グレースフルシャットダウン排空時は `503 shutting_down`）。
  - `GET /v1/health` — 認証済み（`Agent | Host | Admin | Evaluator`）かつ書き込みゼロのステータスエンドポイント。`version`、`git_sha`、凍結された 7 つの `schema_digests`、`guarantee_tier`、`capability_level`、`host_claims`、`bank_epoch_id`、`enabled_capabilities` を返却。
- `rsia manage <operation>` — 認証付きの管理・進化ジョブを投入または照会（`--url` のデフォルトは `http://127.0.0.1:7788`。環境変数 `RSIA_MANAGEMENT_TOKEN` を読み込み、`--request-file` と `--job-id` をサポート）。
- `rsia review --kind <typed_candidate|stage_fact|formal_report> --id <id> [--detail metadata|exact]` — 認証付き読み取り専用 `Role::Admin` 経路で保存済み候補・ステージファクト・公式レポートを閲覧（環境変数 `RSIA_MANAGEMENT_TOKEN` を使用し、`RSIA_ADMIN_TOKEN` と一致が必要）。

### 4. 標準 7 ステップ・ホストループ

1. **ランタイム起動** — stdio MCP（`rsia mcp`）またはローカル HTTP（`rsia serve`）で RSIAgent を起動し、MCP ハンドシェイクまたは `/healthz`・`/v1/health` で準備完了を確認。  
2. **Prepare（スナップショット生成）** — タスク目標とホスト機能を渡し、バージョン固定のアクティブスキルスナップショットを取得。  
3. **タスク実行** — 進化経路によるブロックなしで、ホストエージェント内でタスクを実行。  
4. **Feedback（フィードバック記録）** — 実行結果と失敗カテゴリ（推論、ドメイン知識、ツール使用など）を報告。  
5. **Proposal（候補提案）** — 学習可能な失敗から、根拠・適用境界・反例を備えた有界な候補資産を生成。  
6. **Evaluate & Release（評価・リリース）** — 独立 `Evaluator` の受入判定 → `Approved` → `Canary` → `Active`。  
7. **Application（適用レシート）** — 後続の実行で `Returned → Attached → Observed → VerifiedBenefit` のクローズドループ証跡を記録。

### 5. リポジトリ構成

```text
apps/rsia           CLI およびデーモンエントリーポイント (serve / mcp / manage / review)
crates/evo-core     純粋ドメイン契約、ロール権限、ステートマシン、受入ルール
crates/evo-storage  シングルライター永続化（凍結マイグレーション 0001..0008）、読み取り専用検査、系譜・予算台帳
crates/evo-engine   制御型改善ジョブ、リプレイ評価、探索合成（HS01-04/08）、候補進化エンジン
crates/evo-mcp      stdio MCP アダプター（エージェントツールと管理面を分離）
crates/evo-http     認証付きローカル HTTP サービス（/v1/*, /healthz, /v1/health）
skills/             One-URL エージェント自動インストールスキル（skills/install-rsiagent/SKILL.md）
governance/         人間裁定テーブル（decisions.toml）による決定論的台帳生成入力
reports/            派生サポート範囲インデックス（support-scope.json）および機械台帳（generated-ledger.json）
scripts/            検証・CI ドリフトチェッカー（gen_ledger.py, check_harness2_v123.py, check_rustsec_gate.py, check_support_scope.py, check_build_inputs.py）
docs/               機械生成検証台帳（generated-ledger.md）、実装台帳、依存関係レジスタ
```

---

## コアアーキテクチャ：デュアルループ認知と制御された進化

従来の「エージェント自己改善」は、アドホックな振り返りプロンプトや増える一方（`Add only`）のスキル集積にとどまりがちで、レイテンシ増大とノイズ・矛盾ルール混入によるライブラリドリフト（Library Drift）を招きます。RSIAgent は二重過程認知アーキテクチャ（**System 1 の高速実行 + System 2 の低速進化**）に着想を得て、ランタイム実行と再帰的進化を異なるレイテンシ・権限境界を持つ 2 つのループへ分離しています：

```text
外部タスクエージェント / マルチホストクライアント (Claude Code / Cursor / Codex / Antigravity / Custom Agents)
        │  stdio MCP · HTTP (/v1/*, /healthz, /v1/health) · CLI
        ▼
┌──────────────────────────────────────────────────────────────────────┐
│ RSIAgent Runtime (Rust) — 単一ランタイム · シングルライター SQLite    │
│                                                                      │
│  [System 1 · オンライン高速ループ] Prepare スナップショット ──► 実行  │
│                                   ──► Feedback・4段階適用レシート     │
│                                       （進化経路によるブロックゼロ）   │
│                                           │                          │
│                                           ▼ 非信頼証跡ストア          │
│  [System 2 · オフライン低速進化]  学習可能失敗の帰属分析              │
│                                   ──► リプレイ / 任意 Probe-Compose  │
│                                   ──► 候補提案と反例生成              │
│                                   ──► 独立 Evaluator 受入判定        │
│                                   ──► 承認 / Canary / 原子的 Active  │
└──────────────────────────────────────────────────────────────────────┘
```

| 観点 | System 1：オンラインタスク実行ループ（高速パス） | System 2：制御型再帰的進化ループ（低速パス） |
| --- | --- | --- |
| **責務** | タスク目標とホスト機能に応じた有界アクティブスキルスナップショットを組み立て、生トレースをそのまま記録 | 蓄積トレースから学習可能な失敗を特定し、新候補をオフラインで生成・リプレイ・任意探索合成（デフォルト OFF）・選別・評価 |
| **モデル負荷** | デフォルトで追加 LLM 呼び出しゼロ（`ToolOnly` スナップショット構築）。ホストのクリティカルパスをブロックしない | ルート予算（`Budget`）、完全な失敗分母、回復可能リースにより厳密に制約された非同期ジョブ実行 |
| **対象オブジェクト** | 凍結された読み取り専用アクティブスナップショット + 追記専用ステージファクト／レシート | バージョン管理された **Skill**（タスク手法）および **Improver**（`evo.strategy.v1` メタ改善戦略 JSON） |
| **安全境界** | 外部入力およびトレースは厳密に**非信頼データ**として扱い、実行可能指示や自己認可として解釈しない | 独立 `Evaluator` による受入判定 + 人間承認／カナリア／原子的リリース。候補が自己承認することは一切不可 |

---

## 2層ファクト↔アセットパイプラインとバージョン進化チェーン

長時間の生産性・ソフトウェア工学向けメモリ設計を踏まえ、RSIAgent は曖昧な要約や剪定されないスキル蓄積を避け、すべてのタスク実行トレースを**双方向来歴（Provenance）付き 2 層パイプライン**と**バージョン進化チェーン**へ流し込みます：

### 1. 生ステージファクト層 ↔ 厳格ゲート付き進化可能アセット層

| レイヤー | 記録内容 | 登録ポリシー | 構造およびガバナンス契約 |
| --- | --- | --- | --- |
| **ファクト層（`StageFact` & レシート）** | 実行で実際に起きたこと：目標、ツールトレース、成功／失敗分類、引数切り捨て網羅カウント（`HS07`）、4 段階適用レシート | **無条件の生データ保持**（追記専用の不変レコード） | `Returned → Attached → Observed → VerifiedBenefit` を追跡し、成功と失敗の双方を忠実に保持 |
| **アセット層（`Skill` & `Improver`）** | 将来の類似タスクで再利用する手法（**Skill**）と、今後の改善精製を統御するメタ戦略（**Improver**） | **高閾値ゲート付き登録**（反例検証と独立評価の通過が必須） | **Skill**：狭いスコープのテキストスキル（根拠 + 適用境界 + 反例）<br>**Improver**：経験の精製・選別・受入を規定する進化可能戦略 JSON（`evo.strategy.v1`） |

- **双方向来歴追跡とカスケード失効**：すべての派生候補（`Skill`・`Improver`）および最適化履歴観測（`HS04`）は、上流ステージファクトと証跡 ID に暗号学的かつ関係的に結合されます。上流証跡の汚染や取り消しが判明した場合、ランタイムは派生アセット全体へ連鎖失効とクリーンアップを実行し、監査可能性と回復性を維持します。
- **フルライフサイクルのスキル保守（`Add only` からの脱却）**：スキルは完全なライフサイクルを持つバージョン管理候補です。RSIAgent は `Application` レシートにより下流貢献度を追跡し、クレーム単位・インスタンス単位の容量上限と `Prepare` スナップショット当たりのアクティブスキル数上限を強制し、経過時間ではなく実測効用に基づいて低効用アセットを整理・退役させます。

### 2. なぜバージョン進化チェーンと反例が不可欠か（要約 ≠ 学習）

長時間のコーディングや複雑なツール利用では、単なるテキスト要約では**取り消された試行**、**失敗軌跡**、および**現在の `HEAD` にもはや残っていない中間修正**が必ず失われます。RSIAgent は正確な進化系譜を強制します：

- **有界な原子的編集と状態進化チェーン**：候補は `Proposed → Validated → AcceptancePassed → Approved → Canary → Active`（および `Retired / Rejected / Revoked`）を経て遷移し、履歴を上書きせず各改訂の正確な差分・編集単位の仮説注釈（`HS03`）・根拠を保存します。
- **ファーストクラスの反例（Counterexample）**：すべてのスキル提案には明示的な適用境界と反例を含める必要があり、将来の実行が「いつ使うべきか」と同時に「いつ使うべきでないか」を把握できます。
- **構造的再帰 vs. 実効的再帰**：改善機構自体を変更したこと（Structural Recursion）と、新しい `Improver` が同一予算・ホールドアウト汎化タスク・既解決タスクの非回帰検証のもとで実際に高効用な後継スキルを生み出すこと（Effective Recursion）は厳密に区別して追跡されます。

---

## 自律性ラダー（B0–L5）

この段階は基盤モデルの素の知能ではなく、**誰が改善判断を制御し、どこまで深く進化できるか**を評価します：

| レベル | 名称 | RSIAgent における定義 |
| --- | --- | --- |
| **B0** | タスク内修正 | 現在の出力のみを修正し、セッションを跨ぐ永続候補は生成しない |
| **L1** | 実行自律 | ガバナンス境界内で、人間が指定した永続更新（スキルやポリシーパッチ）を適用 |
| **L2** | 戦略自律 | 許可された改善手法群（`evo.strategy.v1` Improver）から自律的に選択 |
| **L3** | 経験獲得自律 | `Feedback` の失敗分類と学習者状態に基づき、次に何を学び練習するかを決定 |
| **L4** | 環境適応自律 | 4 段階 `Application` レシート（`Attached → Observed → VerifiedBenefit`）に基づき継続的に適応 |
| **L5** | 再帰的メタ改善 | **Improver 自体**（経験をどう精製・選別・受入するか）を進化させ、後続世代へ継承 |

---

## 制御された進化のエンジニアリング原則

**構造的クローズドループ、独立した効果証跡、安全にデプロイ可能な製品——これら 3 つのゲートは互いに独立しており、いずれも他を代替しません。**

1. **単一ランタイム・シングルライターデータプレーン・マルチホスト分離**  
   共有データディレクトリのシングルライター（`.max_connections(1)` + `WAL` + `synchronous=FULL` + ロックファイル）により永続書き込みを直列化し、安全な読み取り専用 SQLite リーダーを検査用に併設します。アクセスは `namespace`、`actor`、および 5 つの明示ロール（`Agent` / `Host` / `Evaluator` / `Admin` / `Worker`）で分離されます。
2. **経験は実際の下流効用を証明しなければならない**  
   ランタイムは `Returned → Attached → Observed → VerifiedBenefit` レシートを区別し、正負の証跡と保存された反例を組み合わせて評価し、モデルの自己申告を学習の証拠として認めません。
3. **予測はホールドアウト現実で検証する（早期棄却は可、早期承認は不可）**  
   過去リプレイとオフラインシミュレーションは有界な候補一次選別にのみ使用します。正式な効果判定には、固定保護アンカーとローテーション付きホールドアウトタスクにおける独立評価（最小サンプル数、利得下限、回帰上限、総コスト比制約）が必須です。
4. **進化は決してガバナンスを迂回しない**  
   すべての状態遷移はルート予算・リース回復・人間承認・原子的リリースによって統御されます。候補は進化可能テキストと `evo.strategy.v1` JSON に限定され、任意の実行可能コード、無監督自動公開、予算外の有料モデル呼び出しは一切許可されません。

---

## リリースロードマップと段階的ゲート

RSIAgent は `default_local_single_tenant` 保証ティアのもとで厳格な証跡ゲートに従って段階的に進展します（エンタープライズ向けマルチテナント機能は現行 v1.0–v2.1 スコープ外です）：

| マイルストーン / タグ | ステージ | ステータス | スコープとハードゲート |
| --- | --- | --- | --- |
| **`rsia-v1.0-kernel`** | **A-0a** | **リリース済み（`97d4c050`, リモート CI 4/4 通過）** | Phase-1 制御型進化カーネル、凍結マイグレーション `0001..0008`、`pending_recheck = 0`、5 容量項目クローズ、`HS01–HS04 / HS07 / HS08`、`V121–V123.a/b/c`、`/healthz` & `/v1/health`、機械生成台帳 + CI ドリフト／RustSec 免除ゲート（`host_claims: none`, `R1: ci_isolated_single_author`）。 |
| **外部ホスト認証** | **A-0b** | 次段階（2 週間トラック、非ブロッキング） | 実外部ホスト（Codex / Claude Code 等）のライブ検証（バージョン・バイナリ・機能面のピン留めとドリフト失効：`60d stale / 90d blocked`）。 |
| **価値反証試験** | **Gate 0** | 次段階（Phase-2 着手前の厳格 Go/No-Go） | 実モデル同予算比較試験（`Mem-Min` vs `No-Mem-Matched`、上限 `$450`）。Phase-2 開始前に事前登録された群逐次ストップロス基準で判定。 |
| **`rsia-v2.0-memory`** | **A-1 / A-2** | Gate 0 通過が条件 | デフォルト層動的メモリ基盤（`0009`）、`PrepareV2`、ランタイムメモリスロット、自然キーによるスコープ昇格、`rsia-checkpoint`、1 万シード決定論的シミュレーション（DST）。 |
| **`rsia-v2.1-evolved`** | **A-3** | A-2 通過が条件 | 条件付き経験 → 候補スキルの 1 つ抜きアブレーション再評価および公式ロールバック SLA（`POST /v1/formal/release.rollback`）。 |

---

## 研究基盤とエンジニアリング参考資料

規範書 **RSIAgent v4.7 エンジニアリング実装計画**に基づき、本リポジトリは以下の研究論文および公開エンジニアリング参考システムから知見を得て、独立したクリーンルーム Rust 実装を推進しています：

- **[Dream-RSI: Recursive Self-Improvement through Evolving Worlds](https://arxiv.org/pdf/2609.14858v1)** *(論文)*  
  [arXiv:2609.14858 · v1](https://arxiv.org/pdf/2609.14858v1)：生成と探索の分離、履歴探索リプレイ、オフライン「ドリーミング」シミュレーション、戦略フィルタリングの設計根拠。  
  機関：Google、Google DeepMind、メリーランド大学（UMD）、バージニア大学（UVA）；著者：Tong Zheng、Zheng Zhang ほか。

- **[The Last AI Built by Humans: Toward Genuine Recursive Self-Improvement](https://arxiv.org/pdf/2609.11873v2)** *(論文)*  
  [arXiv:2609.11873 · v2](https://arxiv.org/pdf/2609.11873v2)：B0–L5 RSI 自律性分類、学習者状態に基づく経験獲得（L3）、改善手順の世代間継承およびメタ洗練（L5）の設計根拠。  
  機関：上海交通大学、Theseus Labs、清華大学、ByteDance、ModelBest、Xiaohongshu、上海 AI ラボ、Humanlaya、Agent-Native Research Lab、Frontis.AI；著者：Zhiyuan Liu、Bowen Zhou、Guoliang Li、Fan Wu ほか。

- **[Memory Beyond Recall](https://arxiv.org/abs/2606.09483) & [Tencent-Hunyuan/Hy-Memory](https://github.com/Tencent-Hunyuan/Hy-Memory)** *(論文および公開参考システム)*  
  [arXiv:2606.09483](https://arxiv.org/abs/2606.09483)（EMNLP 2026）および Tencent Hunyuan の [Hy-Memory / MemHub](https://github.com/Tencent-Hunyuan/Hy-Memory)：System 1 / System 2 認知分担、双方向来歴を備えた 2 層 `Session Fact ↔ Reusable Experience` パイプライン、コーディング軌跡のバージョン進化差分チェーン思想、ローカルファースト単一ライター型クロスホストランタイムモデルの参考元。

- **[Harness²](https://arxiv.org/abs/2610.14224v1) & [google-research/harness2](https://github.com/google-research/harness2/tree/1cfe254e8d25b15f37048c3730134686abe60335)** *(論文および公開参考システム、固定コミット `1cfe254e`、Apache-2.0)*  
  Phase-1 クリーンルーム機構 `HS01`（オプトイン `development.probe_compose`）、`HS02`（有界な兄弟候補多様性）、`HS03`（編集ごとの仮説注釈）、`HS04`（`OptimizationHistory` 上の来歴・不確実性バインディング）、`HS07`（パラメータ切り捨て計上）、`HS08`（完全失敗分母付き 4 段階ルート予算計上）の参考元であり、`V121–V123` で検証（`HS05` / `HS06` は Phase-1 で除外）。上流論文・README の数値やデモ出力は RSIAgent の根拠および閾値から厳格に除外されています。

- **[RSI-Harness](https://github.com/CosmosMind-ai/RSI-Harness/tree/33c4f8dfac4359987f2e814e187de67c332498de)**（固定コミット `33c4f8df`）および **[Microsoft SkillOpt](https://github.com/microsoft/SkillOpt/tree/79124b37e9a6371e13b753f8bcd7adb1e493ade1)**（固定コミット `79124b37`）  
  バージョン管理アセット、履歴経験蒸留、軌跡帰属分析、有界スキル最適化の着想源。上流ランタイムの直接移植や上流ベンチマーク数値の本リポジトリ効果証明としての流用は行いません。

---

## 検証ルートとスコープ境界

**G0–G5 段階ゲート**と **V001–V123 検証シナリオ群**をスコープ単位で段階的に進めます。エンドツーエンドの設定優先順位特定タスクから始め、履歴リプレイ、探索合成と来歴コンプライアンス（`V121–V123`）、カリキュラム学習、L5 メタ改善対照実験、クロスホスト互換性、障害復旧、デプロイ安全性へと拡張します。

本リポジトリは**ランタイムおよび契約インターフェース**であり、モデル重みの学習コードベースや、引用論文・参考リポジトリの公式再現ではありません。関係する研究者およびコミュニティ貢献者の皆さまに感謝いたします。

**現行ツリーに含まれる実装（Stage A-0a / `rsia-v1.0-kernel` カーネル封鎖）：**

- Workspace クレート `evo-core`、`evo-storage`、`evo-engine`、`evo-mcp`、`evo-http`、および `rsia` CLI（`serve` / `mcp` / `manage` / `review`）
- 凍結された Phase-1 SQLite スキーマ（`0001, 0002, 0004, 0005, 0006, 0007, 0008`；`0003` なし、Phase-2 `0009` なし）、シングルライター永続化、安全な読み取り専用 SQLite 検査、単一ソース管理レジストリ、フェイルクローズなクロック／修復来歴ゲート（`§7.2.3`）、全 `CapacityItem` スコープにわたる容量計上クローズ（擬似プロデューサーゼロ）
- Phase-1 `Harness²` 機構（`HS01` オプトイン `development.probe_compose.{enable,disable}`、`HS02`、`HS03`、`HS04`、`HS07`、`HS08`）と自動化済み `V121`、`V122.a–g`、Python + Rust デュアルトラック `V123.a/b/c` スイート
- 副作用ゼロの `GET /healthz` と認証付き書き込みゼロの `GET /v1/health`（グレースフルシャットダウン排空付き）
- 決定論的機械生成台帳（`governance/decisions.toml` + `scripts/gen_ledger.py` → `docs/generated-ledger.md` & `reports/generated-ledger.json`）、`pending_recheck = 0`、`open_pr_records = 0`、および CI `ledger-drift-check` / `V123` / `check_rustsec_gate` / マイグレーションチェックサムゲート
- 固定ツールチェーン、ロック済みビルド入力、非 Rust 成果物レジスタ、ロック済み依存ライセンス来歴（コピーレフトゼロ）、レビュー済みプロジェクトライセンスガード

**明示的に主張しない項目（2026-12-18 時点）：**

- ライブ外部ホスト認証（Codex / Claude Code；`E06` および `E16.4` の外部スライスは Stage A-0b まで `blocked_or_waived` を維持、`host_claims = "none (reference_host_structural_only)"`）
- 独立した第 2 の人間による受入レビュー（`review_independence = "ci_isolated_single_author"`）
- ライブ有料モデル実験、実測による実効的再帰利得、または Gate 0 / `E14` / `E15` の実証結果（`effect = not_claimed`；デフォルト金銭予算は `0`）
- エンタープライズ向けマルチテナント保証（`guarantee_tier = "default_local_single_tenant"`）または Phase-2 動的メモリ機能（`0009` / `PrepareV2` / `v2.0-memory`）
- `repair_template.register` / `direction_hint.register` の本番書き込み配線（`400 management_operation_not_wired` を維持）、`HS05` / `HS06`（Phase-1 除外）、または非本番評価に基づく本番承認・カナリア・`Active` 昇格

---

## ライセンス

RSIAgent は研究およびコミュニティ利用に配慮したソース公開・非商用ライセンス（`source_available_personal_noncommercial_free`）のもとで提供されます。すべての許諾条件はルートディレクトリの [`LICENSE`](LICENSE) が規定します。個人学習、学術・科学研究、教育利用、ベンチマーク評価、および非商用の内部技術評価（個人・大学・研究機関・非営利団体・エンジニアリングチーム）は無償で利用可能です。元の著作権表示および [`LICENSE`](LICENSE) を保持する限り、オープンソースフォーク、学術再現アーティファクト、および非商用コミュニティでの改変共有が許可されます。商用本番運用へのデプロイ、有料またはマネージドクラウド／SaaS サービスとしての提供、商用製品や収益を生むサービスへの組み込み・配布には、事前に Acosmi（[fushihua@acosmi.com](mailto:fushihua@acosmi.com), [https://acosmi.com](https://acosmi.com)）からの書面による許諾が必要です。サードパーティ製コンポーネントには各々のライセンスと通知が適用されます。Workspace クレートは未公開（unpublished）のまま維持されます。
