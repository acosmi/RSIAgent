# P0-8 (j)：从未撤权的命名空间没有撤权水位行

依据条款：plan2:D-112 第 6 项 (j)、plan2:RV-114。基线 `df5fc783d9df03d0ef5385b7b27ff0e0de2e5af6`。全部用例只用进程内假模型传输或本机回环，没有访问任何模型 API。

术语：“无行”指 `revoke_watermark` 表里没有本命名空间的行；“0 级行”指序号 0、摘要为 64 个 `0` 的一行；“出生行”指命名空间首次写入状态时由存储层写下的 0 级行。

以下标“裁定”的内容，均为：裁定（待规范窗口写回并经审定，审定前现状不变）。

- 裁定：水位 0 只有一种表示，即 0 级行；不把“无行”读作 0，缺行继续拒绝；读取处不为冷启动改动。落行之后，把合法的 0 级当成“没有水位”的比较另行处理（4.3 节）。
- 裁定：出生行只随命名空间的首次真实写入产生；读路径不落行，也不为没有任何状态的命名空间单独落行。不变式双向：有状态必有行，有行必有状态。
- 裁定：内核标签之前水位语义不改，无行即放行的写法保持原样，登记为一期已知限制；二期把 `formal_authority.rs:3940`、`:7956`、`:5978` 收紧为缺行即拒。
- 裁定：已有实例在升级前由一条新版离线命令处理，次序为取锁、不迁移打开、扫描、补 0 级行、检查点、快照。前提是升级前后使用同一命名空间；要更换命名空间，须在快照之前先开通（完成首次真实写入），否则退回窗口在新版首次启动时关闭。撤权痕迹类判据命中即硬拒；只有“水位为 null”的记录可凭操作者同意放行（第 6 节）。

## 1. 结论表

| 探路点 | 结论 | 一句话依据 | 证据（`evidence/`） |
|---|---|---|---|
| J-1 改前 `optimization.step`（无行） | 不通 | 作业 `failed` / `conflict`，模型调用 0 次，根预算表没有新行 | `before.txt` |
| J-2 只补 0 级行、产品代码不改 | 通 | 五个目标 5/5、41/41、9/9、15/15、14/14；`optimization.step` 与有行对照相同 | `zero-row.txt` |
| J-3 出生行原型、不预置任何行 | 通（夹具须先开通命名空间） | 同上全过；不开通时 `import_v41` 30/41 | `birth-row.txt`、`birth-row-no-open.txt` |
| J-4 产品受理路径是否存在“先读后写” | 通（已测两个操作） | 出生行原型、全程不预置水位行：经真实管理受理提交 `import.register` 与 `asset.stage`，均 `succeeded`，没有出现 `missing … watermark`，结束后为 `(0, 64 个 0)`；基线上同一用例两者 `failed` | `product-path.txt`、`before-product.txt` |
| J-5 `rsia serve` 首次启动 | 通 | 新数据目录启动一次，所配命名空间的行为 `(0, 64 个 0)` | `serve.txt` |
| J-6 导入、回放、探索、正式评测绑定 | 部分通 | 前三项与评测绑定用例通过；`ga18` 复核未测，正式权威的签发与校验没有在冷命名空间跑过 | `birth-row.txt` |
| J-7 行丢失 | 通 | 删行后期望 0 与 1 都返回 `missing source revoke watermark`，再次写入也拒绝，不自动补 | `birth-new.txt` |
| J-8 首次撤权 | 通 | 水位变 `(1, d)`，墓碑与清理作业序号 1，0 级时的来源校验随即拒绝 | `birth-new.txt` |
| J-9 冷命名空间的备份与控制面事实 | 通 | `backup.create` 成功，控制面事实收到该命名空间的受保护对象 | `birth-new.txt` |
| J-10 “有行无状态”能否存在 | 不能 | 基线上给没有任何状态的命名空间单独插 0 级行后做内核备份，`restore_backup.py` 以退出码 1 报 `ISOLATE manifest/database watermark mismatch; not mounting`；不插这一行时恢复成功 | `restore-bare-row.txt` |
| J-11 无行时能否造出包凭证 | **能（库入口）** | 基线上编译保存成功；补 0 级行后复核失败，同一输入无法重新编译 | `package-credential.txt` |
| J-12 0 级行下仍然更严的读取处 | 已查清 | 经济实验水位 0 返回 `Invalid`；0 级安装的种子在无关撤权后不能重置（1 级安装可以）。去掉这两处条件后都通，处置见 4.3 | `limits.txt`、`level-zero.txt` |
| J-13 只走产品入口能否落下水位为“无”的记录 | **未发现**（不等于不可能） | 已走到的入口见 2.9，落库结果没有一处水位为 null | `entry-serve.txt`、`stage-current.txt`、`before-product.txt`、`rowless-probes.txt`、`sweep.txt` |
| J-14 出生行原型遇到“有状态、无行”的已有实例 | **写入被拒（按不变式）** | 用原始 SQL 装入旧实例的 4 条既有用例失败于 `missing source revoke watermark`；给这些夹具补 0 级行后 14/14 通过。另 1 条既有用例的前提改变 | `normal.txt`、`attribution.txt` |
| J-15 三处收紧为缺行即拒会影响什么 | 已测（第 9 节） | 用例不改时只有 9 条因收紧而失败（范围见 9.1）；收紧后冒烟脚本通过；产品入口 `optimization.step` 在无行时会走到宽容读取，但不写记录 | `tighten-full.txt`、`masked.txt`、`masked-sqlite.txt`、`tighten.txt` |

## 2. 实测过程

### 2.1 开关与预置

- `RSIA_PROBE_WATERMARK`：未设时各夹具照旧自己写一行（期望 1）；`zero` 只插入 0 级行、期望 0；`none` 什么都不插、期望 0。涉及 `exploration_v41`、`import_v41`（全部 12 处前置写行）、`replay_root_source_v43`、`streaming_evaluator`、`evo-storage` `replay`，以及 `management_cancellation_v43` 的付费夹具。
- `none` 模式下 `import_v41` 另写一条审计开通命名空间。这是夹具开通，不是产品改动；`RSIA_PROBE_NO_OPEN=1` 去掉它。
- 断言没有放宽或删除。
- 一次跑全部：`run.sh <仓库根目录>`；加 `--sweep` 另跑可选的“从不建行”全量（2.10）。`run.sh` 末尾依次调用 `attribution.sh`、`tighten.sh`、`tighten-full.sh`（也可单独运行）。`masked.sh`、`masked-sqlite.sh`、`level-zero.sh` 不在 `run.sh` 里，单独运行。各证据文件首部写明所用补丁。

### 2.2 三种补丁状态

| 证据 | 产品代码 |
|---|---|
| `before*.txt`、`zero-row.txt`、`restore-bare-row.txt`、`package-credential.txt`、`stage-current.txt`、`entry-serve.txt` | 基线（只加 `repro.patch`） |
| `rowless-probes.txt`、`sweep.txt` | 基线，测试树经 `make_rowless_tests.py` 改写；前者另加 `rowless-probes.patch` |
| `attribution.txt` | 依次为基线、原型、原型加 `attribution.patch` |
| `tighten.txt`、`tighten-full.txt`、`masked.txt`、`masked-sqlite.txt` | 基线与基线加 `tighten.patch` 对照（第 9 节） |
| `level-zero.txt` | 原型加 `level-zero.patch`（4.3 节） |
| `read-as-zero.txt` | 对照 `read-as-zero.patch`，不建议合入 |
| `birth-*.txt`、`product-path.txt`、`serve.txt`、`limits.txt`、`unit.txt`、`normal.txt`、`verdicts.txt` | 原型 `changes.patch` |

### 2.3 出生行原型下不开通时的 11 条失败

`birth-row-no-open.txt`：11 条全部是 `missing source revoke watermark`。原因是导入在本命名空间写任何东西之前先读水位（`import.rs:4070` `current_watermark`），测试直接调库函数。`stage_package` 同样：空命名空间直接调用得 `missing current revocation watermark`，写过一条审计后成功（`birth-new.txt`）。经管理受理提交时，作业与审计先落库，读取在后（J-4）。

J-4 只覆盖 `import.register` 与 `asset.stage` 两个操作，没有逐个核过其余管理操作和 HTTP、MCP 入口。

### 2.4 包凭证（J-11）

`package_credential_before_row_v42.rs`：按产品登记顺序注册 host、provider、冻结 profile、空根，不写水位行，期望水位 0。

| 步骤 | `compile_in_session` | `compile_current_in_session` |
|---|---|---|
| 编译并保存（无行） | 成功 | 成功 |
| 无行时复核 | 成功 | 成功 |
| 补 0 级行后复核同一凭证 | `compiled bundle restored with stale inputs` | 同 |
| 补行后同一输入再编译保存 | `compiled bundle identity reused` | 同 |

换内容（改 `SkillPatch`，包摘要不同）可以保存并复核通过，旧凭证仍然失效。记录 id 只含包摘要，换来源不改变它（读码），所以同一内容的包在本实例再也得不到有效凭证。

原因：`formal_authority.rs:3940`、`:7956` 在“无行且期望 0”时放行，绑定把水位记成“无”；补行后重算为 `(0, 摘要)`，指纹不同，而记录 id 只由包摘要决定。

范围：走到它的是公开库函数，产品入口下的情况见 2.9。出生行原型下不会出现无行时写下的绑定，受影响的是给已有实例补行的那一步。

### 2.5 记录冲突（发布核对与正式权威）

- 函数级实测：`release_store.rs` 的既有单元用例追加断言，报告视图水位为“无”、候选水位 0 时返回 `report revoke watermark mismatch`，换成 0 级行的值后通过（`unit.txt`）。
- 夹具级**未实测**：发布核对在水位比较之前要求外部 Host 级晋升资格，现有用例里只有历史（legacy）数据能达到；因此也没有用 `read-as-zero.patch` 走到这一步。
- “签发绑定后再插 0 级行，`ga18` 复核失败”**未实测**，保留读码依据：`formal_authority.rs:5978` 把 `session.watermark` 原样写进不可变记录，`:6005`、`:8933` 复核时要求相等。

### 2.6 首次撤权竞态

`first_revocation_after_the_zero_read_is_seen_before_commit`：模型回答被扣住时对一个不在选源内的运行执行撤权，再放行。0 级行与出生行下结果相同：`Failed` / `conflict`，模型调用 1 次，停在模型回执之后，无结果。

### 2.7 对照：把“无行”读作 0

`read-as-zero.patch`（9 处读取改走一个新函数）在不预置时：探索、导入、评测绑定通过，回放根来源与 `evo-storage` `replay` 仍有失败（备份拒绝无行命名空间，控制面事实不收其受保护对象）。见 `read-as-zero.txt`。该方案按裁定不采用。

### 2.8 原型下的既有用例（不设开关）

- `normal.txt`：9 个目标 142 条通过、5 条失败。失败**是原型引起的**：同两个目标在基线上不设开关时，原有用例全部通过（`attribution.txt` 第一段；那里另有 2 条失败是本任务新加的探针用例，它们期望出生行下的行为）。
- `verdicts.txt`：`streaming_verdicts_v42` 20 条用 release 构建全部通过。

| 失败用例 | 原因 | 验证 |
|---|---|---|
| `management_cancellation_v43` 4 条：`cancel_before_first_commit_has_no_business_side_effect`、`cancel_after_control_commit_blocks_partial_and_skips_holdout`、`holdout_failure_keeps_actual_control_reference`、`draining_recovery_never_claims_or_reexecutes_request` | 夹具用原始 SQL 装入旧实例的对象和审计（或直接改库），命名空间有状态、无行；原型按不变式拒绝之后的写入 | `attribution.txt`：给装入旧实例的夹具补 0 级行后，该目标 14/14 通过 |
| `optimization::g1_step_requires_journal_and_reaches_development_candidate_without_active_state` | 第 1812 行一段期望“缺行”时 `reload` 报错；原型下前一步写入已经落行 | `attribution.txt`：补行不改变它 |

含义：出生行进内核时，已有实例必须先补行，否则任何写入都被拒；二期须同步改这类夹具与这一处断言。本任务没有改它们。

没有做全部测试目标的影响面对照：只核了上面这些目标，其余目标在原型下是否有同类失败**未实测**。`attribution.txt` 由 `attribution.sh` 生成。

### 2.9 只走产品入口，有没有记录把水位写成“无”

基线，产品代码不改，不预置水位行。查法（`scan_null_watermarks.py`）：扫每个 SQLite 库的全部表，递归找键名含 `watermark` 且值为 null 的 JSON 字段（含幂等回复和审计）。

已走到的入口，null 数均为 0：

| 入口 | 走法 | 结果 |
|---|---|---|
| `rsia serve` 冷启动、HTTP prepare/snapshot/application、MCP prepare/feedback/propose/inspect、管理 `replay.run` 提交、恢复门与单写者锁（脚本不含正式评测、批准、放行） | 原样跑 `scripts/smoke_cli.py`，只保留它的临时目录 | 通过；见 `entry-serve.txt` |
| 导入登记、资产暂存 | 真实管理受理 | 两者 `failed` / `conflict`，结束后仍无行；见 `before-product.txt`。归因于缺行是按读码并对照原型下同一用例成功，作业状态不带错误文字 |
| `optimization.step`，授权不允许模型摘录 | 真实管理受理 | `failed` / `forbidden`，模型调用 0 次。按读码，`optimization.rs:2591-2603` 在任何写入前先验授权、再 `validate_stored_sources`；授权允许时同样在此被拒 |
| StageCurrent | 直接调 `ReleaseStore::stage_current_bundle` | 来源为空：`release candidate requires source closure`（在查水位之前）；来源非空：`missing source revoke watermark`；见 `stage-current.txt` |
| EmptyRoot、FreezeProfile(Complete) | 直接调库的登记与冻结函数（批量跑法中的夹具安装步骤） | 无行命名空间里成功落库，产物无 null |

只有直接调公开库函数才写得出“无”，共三类：

1. 编译结果的包凭证，即 `rsia.authenticated_bundle.v1` / `.v2`（`compile_in_session`、`compile_current_in_session`）。
2. `rsia.optimization.compiler_use.v2`（`run_optimization_step` 配 `StoreOptimizationJournal` 的 `grant_unavailable` 分支，或 journal 的 `claim_source_bound` / `commit_source_bound`）。
3. 带绑定的 `rsia.optimization.stage_fact.v1` 及其幂等回复。

第 2 类补行后的后果（`rowless-probes.txt`）：不补行时重放同一 episode 正常返回原结果；补 0 级行后重放同一 episode 返回 `legacy unbound continuation; quarantine`；新 episode 正常。

没有走到或没有逐一驱动的入口（二期补行命令合入前补齐）：

| 入口 | 原因 |
|---|---|
| `FormalOperatorCommand` 经套接字分发的 StageCurrent | 未实测。需要授权进程与 worker 对端分属不同的非 root 系统用户，本环境以 root 运行；现有夹具只驱动过套接字的拒绝路径（bootstrap），没有发过 StageCurrent。分发处按读码只是转到 `ReleaseStore` 的公开函数 |
| 归纳与漂移监控、开发执行登记中写绑定的分支 | 按读码写前先 `validate_stored_sources`（要求有行），没有单独构造 |
| 正式权威签发（`formal_authority.rs:5981` 一带） | 按读码需要现行发布候选，而候选只能经 StageCurrent，见上表；未实测 |
| `meta.start`、`exploration.start` 的成功路径 | 只有批量跑法里的记录，没有单独构造 |

### 2.10 可选：测试树“从不建行”全量跑

`run.sh <仓库根目录> --sweep`（即 `make_rowless_tests.py` 加 `sweep.sh`）：把引擎测试夹具里的 `bump_watermark` 换成空操作、期望水位改 0、保留临时库，逐个跑 `evo-engine` 的测试二进制后扫库；慢用例 `batch_and_read_recompute_use_same_threshold` 跳过。大量用例按设计失败，只看库。

`sweep.txt` 列出总数、13 处 null 所在的目标和逐用例归属。来源分类：

| 写法 | 处数 | 用例所在目标 |
|---|---|---|
| 测试直接编译并保存包凭证（`persist_bundle_current`、`compile_in_session`、`compile_current_in_session`） | 8 | `candidate_review` 1、`compiler_input_binding_v42` 1、`compiler_preflight_atomic_v42` 3、`formal_report_versions_v43` 1、`management_cleanup_v42` 1、`submit_upstream_gate_v42` 1 |
| 测试直接用 journal 写阶段事实 | 4 | `optimization` 1、`step_terminal_classes_v42` 3 |
| 测试直接调 `run_optimization_step`（`grant_unavailable`） | 1 | `step_terminal_classes_v42` 1 |

这批跑法里不少管理作业在无行命名空间有记录，但多数作业与测试期望不符，**拒绝原因没有逐个核对**，只能说落库结果里除上述 13 处外没有 null。

### 2.11 补行前置检查脚本

`precheck_rowless_bindings.py` 只读打开数据库，只看无行命名空间的 `objects.body` 与 `idempotency.response`，两种形态：含 `binding_digest` 与 `profile_registration_id` 的对象（编译输入绑定）、含 `closure_roots` 与 `issued_by` 的对象（正式权威记录），且 `watermark` 为 null。命中或库读不开时退出码非 0。`--compare` 同时列出“任意键名含 `watermark` 且为 null”而两种形态没有抓到的行。

| 库 | 结果 | 证据 |
|---|---|---|
| “从不建行”全量跑法的库（1591 个） | 列出 13 条，与宽扫描的 13 处一一对应：包凭证 8、`compiler_use` 3、`stage_fact` 对象 1、幂等回复 1（按来源分类见 2.10）；两种形态没有漏掉任何一处（`not_caught=0`）。另有 6 个库打不开，脚本按失败处理（退出码 1） | `sweep.txt` |
| 冒烟脚本的库（含 serve、MCP；不含正式评测与放行） | 0 条 | `entry-serve.txt` |
| 导入登记、资产暂存 | 0 条 | `before-product.txt` |
| `optimization.step`（授权拒绝与允许各一次） | 0 条 | `rowless-probes.txt` |
| StageCurrent | 0 条 | `stage-current.txt` |

正式权威记录这一形态在现有用例里没有无行样本，只按结构定义写了条件，**未实测命中**。

## 3. 源码证据（基线行号）

- `crates/evo-storage/src/lib.rs:5960-5973`：`Session::watermark` 无行返回 `None`；`:5941-5958`：`bump_watermark`，无行按 0 起算，`0 → 1` 与无行起步结果一致。
- 命名空间状态的写入语句只有 5 处：`evo-storage/src/lib.rs:5150`（objects）、`:5711`（audit）、`typed_budget.rs:583`、`budget.rs:5768`（objects）、`budget.rs:3664`（root_budget_namespaces）。迁移 `0007` 的整表改名只搬已有数据。
- `crates/evo-storage/src/lifecycle.rs:1883-1915`：备份要求每个有状态的命名空间有行；清单只列有状态的命名空间。
- `scripts/restore_backup.py:609-613`：拿整张水位表与清单比较；`:756` 重放撤权只用 `UPDATE`。
- 产品代码没有 `DELETE FROM revoke_watermark`。
- `apps/rsia/src/main.rs` 的 `bootstrap` 在所配命名空间登记宿主面，是服务首次启动的写入。

## 4. 须改的函数与最小改动

### 4.1 原型（`changes.patch` 的产品部分）

`evo-storage` 新增常量 `INITIAL_WATERMARK_DIGEST` 与函数 `require_watermark_row`，在第 3 节 5 处写入语句之前各调用一次。语义：有行返回；无行且本命名空间没有任何状态则插入 0 级行；无行但有状态返回 `missing source revoke watermark`，不补。同一事务内第二次写入看得到第一次插入的行。守卫用例 `birth_row_guard_v42.rs` 固定“写入点只有这 5 处且前面都有调用”。

### 4.2 二期另须做（本任务没有实现）

- 已有实例的离线补行与快照命令，见第 6 节。
- `formal_authority.rs:3940`、`:7956`、`:5978` 收紧为缺行即拒；此前裁定同样收紧的 `development_projection.rs:164` 一并处理（本任务没有单独实测它）。
- 装入旧实例的测试夹具同步补行，`optimization` 那一处“缺行”断言改预期（2.8）。
- 原型下，`scripts/smoke_cli.py:810` 的 `INSERT OR IGNORE ... seq 1` 在出生行下不再生效，其后断言的 `seq 1 → 2` 会变（读码判断，脚本未跑）。

### 4.3 读取处逐处处置

| 读取处（基线） | 无行时 | 处置 |
|---|---|---|
| `evidence.rs:677` `validate_stored_sources` | 拒绝 | 不改，随 0 级行而通 |
| `exploration.rs:3260` `check_world_live` | 拒绝 | 同上 |
| `import.rs:4070` `current_watermark` | 拒绝 | 同上 |
| `lib.rs:4703` `registered_blob_producer` | 拒绝 | 同上 |
| `replay.rs:598`、`:1729`、`:2116` | 拒绝 | 同上 |
| `streaming_evaluator.rs:6982` | 拒绝 | 同上 |
| `streaming_evaluator.rs:9057` `ga18_candidate_binding` | 拒绝 | 同上（冷路径未实测） |
| `streaming_evaluator.rs:4404` | 读到 `None`，下游发布核对必然失败 | 不改，随 0 级行而通 |
| `release_store.rs:1841-1846`、`:3363-3368` | 视图 `None` 与 `Some(0)` 不等 | 同上 |
| `formal_authority.rs:5978` | 把 `None` 写进不可变记录，之后补行即冲突 | 标签前不改，二期收紧为缺行即拒；已有记录按第 6 节扫描 |
| `formal_authority.rs:6005`、`:8933` | 与记录比较 | 同上 |
| `formal_authority.rs:3940`、`:7956` | 期望 0 时继续，绑定把水位记为“无” | 一期不改（已知限制，见下），二期收紧 |
| `development_projection.rs:164` | 取 0 | 同上 |
| `dependency_integrity.rs:259` | 导入记录全部报 `WatermarkUnavailable` | 不改，随 0 级行而通 |
| `review.rs:579` | 读集内部自洽 | 不改 |
| `review.rs:899`、`:1667` | 只是显示值为空 | 不改 |
| `lifecycle.rs:1902`（备份） | `namespace lacks revoke watermark` | 不改，随 0 级行而通（J-9） |
| `lifecycle.rs:5073`（控制面事实） | 静默不纳入 | 同上 |
| `startup_gate.rs:762` | 库内一行都没有时隔离 | 同上 |
| `restore_backup.py:609`、`:756` | 整表比较；重放只更新已有行 | 同上 |
| `packages.rs:1543` | `missing current revocation watermark` | 同上（`stage_package` 已测） |
| `lib.rs:3920`、`:4042`、`:4110`、`curriculum.rs:1148`、`:2181` | 拒绝 | 同上（未实测） |
| `replay_experiment.rs:879` | 拒绝，随后要求与当前水位相等 | 不改 |
| `evo-core/src/replay_economics.rs:403` | 与缺行无关：把合法的 0 级当成缺失 | 裁定：随经济实验合同推到三期改，此前保持拒绝，登记为已知限制 |
| `seeds.rs:745` | 与缺行无关：0 级安装的种子在水位前进后不能重置。安装与重置都经 `packages.rs:1541` 读水位、缺行即拒，所以记录里的 0 只来自 0 级行 | 裁定：二期去掉“等于 0”的条件，与落 0 级行同一个 PR；验收四条见表后 |
| `seeds.rs:1605` 一带、`revocation.rs:174` | 当前水位高于记录水位时才走到，此时当前水位必大于 0 | 不改 |
| `monitoring.rs:3475` `require_watermark` | 显式拒绝“不推断为 0” | 漂移监控保守限制，不放宽；0 级行下的行为未实测 |
| `lifecycle.rs:4723` | 拒绝（仅撤权之后） | 不改 |

`seeds.rs:745` 的验收四条（裁定）：0 级安装后，无关撤权仍可重置；相关来源被撤则拒；缺行仍拒；记录水位大于当前水位仍拒。原型加 `level-zero.patch` 实测四条都符合（`level-zero.txt`），直接调 `stage_reset_to_baseline`；没有经管理操作 `seed.reset_stage` 走一遍。

同一补丁也去掉了 `replay_economics.rs:403` 的条件，只作三期依据：水位 0 的经济实验能登记、开始、取消，三条既有用例留在 0 级行上全过。

一期已知限制（上述宽容读取）。这类记录只在命名空间还没有水位行期间有效：在内核里首次撤权同样使它失效，补行没有引入新的失败类别，且失败时是拒绝。

现有实例的影响范围：经已走到的产品入口（服务启动与提交、MCP、管理作业）未发现会写下这类记录的路径；正式评测与放行路径未走到；直接调用库函数可以写下；升级前逐实例检查，查到即拒绝并列出。

盲区（基线上就有，不是本原型造成的）：控制面事实与恢复核对的受保护对象只收有水位行的命名空间。Rust 生成的备份不可能含无行命名空间，所以漏比的是备份之后才出现、尚未撤权的命名空间。出生行原型下这类命名空间一出现就有行。

## 5. 与规范写法不一致的地方

| 条款 | 一致/不一致 | 实测 | 建议 |
|---|---|---|---|
| plan2:RV-114（缺行的处理） | 不一致 | J-2、J-11、2.7 | 按裁定改为出生行 |
| plan2:RV-114（点名的读取处） | 缺行读取处不再需要改；另有两处把合法的 0 级当缺失 | J-2、J-12 | 以 4.3 清单为准：`seeds.rs:745` 二期改，`replay_economics.rs:403` 三期改 |
| plan2:D-112 第 6 项 (j) | 不一致：读取处多于所列 | 4.3 | 改为引用清单 |
| plan2:RV-37 | 未实测 | 该操作尚不存在 | 无行即拒，不返回 0 |

## 6. 回填建议

裁定（待规范窗口写回并经审定，审定前现状不变）：水位 0 即 0 级行；出生行随首次真实写入；无行继续拒绝；已有实例离线补行；宽容写法二期收紧。

被否决的做法与理由：

- 读取处把无行读作 0（本任务上一轮的倾向）：内核的恢复脚本与启动门要求行存在，内核定版后改不了，要能退回就必须落行；落行后再保留“无行读 0”就是两种表示并存，而两者在现有代码里不等价（`streaming_evaluator.rs:4404` 一路到发布核对，`formal_authority.rs:5978` 写进不可变记录）。代码现有立场本来就是缺行即拒（`evidence.rs:667`、`monitoring.rs:3475`）。
- 在读取之前的各入口另加生行调用、读取处无状态时放行：产品里首写总是先于读取，不需要新增落点。
- 单独的命名空间开通操作：只取最小形态，即首次真实写入。
- 为没有状态的命名空间单独落行：备份将无法恢复（J-10）。

补充建议：

- 内核标签之前不改内核（理由见 4.3）。
- 补行与离线快照合成一条离线命令（二期实现），次序：取锁 → 不做迁移地打开 → 扫描 → 补 0 级行 → 检查点 → 快照。
- 扫描的两类判据处置不同：
  - 撤权痕迹类判据（无行却有撤权痕迹）：命中即硬拒，没有放行开关。
  - 水位为 null 的记录：按形态扫描待补行命名空间内的对象体与幂等回复体，命中条件是编译输入绑定或正式权威记录的水位为 null；不按 schema 名单枚举，未识别的 schema 命中也拒绝。默认拒绝并列出（零写入、非零退出，逐条输出命名空间、kind、id、schema）；操作者用专用开关显式同意后照常补行，清单条数与摘要写入该次审计。不提供跳过，不改写记录，复核时也不把“无”当 0。
  - 二期实现时，逐列列出全部存 JSON 正文的列，写明查或不查及理由（裁定）。原型查了对象体与幂等回复体两列，13 处命中里有 1 处在幂等回复体。
- 被拒后嵌入方的三条出路：带同意开关补行，再改内容重编译、开新 episode；升级前先在该命名空间做一次真实撤权；弃用该命名空间另起。
- 0 级行常量写明固定值（64 个 `0`），配固定向量。

扫描形态的原型是只读脚本 `precheck_rowless_bindings.py`（结果见 2.11）。它只实现了“水位为 null”这一类，撤权痕迹类判据没有实现。

## 7. 未覆盖与限制

- 未实测：原型对其余测试目标的影响面；`ga18_candidate_binding` 冷路径；正式权威在冷命名空间的签发与校验；发布核对的夹具级路径；2.9 末表所列入口；`curriculum.step`、导出后续、漂移监控在 0 级行下的行为；经济实验在 0 级行下的完整执行（`level-zero.patch` 下只跑了三条既有用例）；种子重置经管理操作的路径；除 `import.register`、`asset.stage` 外的管理操作首写顺序；原型下的 `smoke_cli.py`（基线与收紧补丁下跑过，均通过）。
- 退出码 0 只表示用例跑完、没有断言失败，**不等于结论通过**。`package-credential.txt`（J-11）与 `stage-current.txt` 的用例没有断言，`sweep.txt` 按设计有大量用例失败，三者的结论都取自打印行与扫库结果；转成验收用例时须补断言。
- 所有 `*.patch` 仅供探路，不可照搬合入。
- 没有实现补行子命令。
- 没有跑 clippy 和登记检查脚本。
- `evidence/` 取自最终补丁与脚本从干净基线的重跑。主体、`attribution.sh`、`tighten.sh` 由 `run.sh` 一次串接跑出；`tighten-full.sh` 与 `sweep.sh` 因单次运行时长限制分别单独跑，`masked.sh`、`masked-sqlite.sh`、`level-zero.sh` 是后补的单独跑，所以 `run.sh --sweep` 没有从头到尾一次跑完过。
- “从不建行”跑法里扫描不到的 6 个库没有逐个查明原因。
- 预置数据清单：
  - 各夹具原有的来源、授权、控制、根预算。
  - `zero` 模式：SQL 插入 0 级行。
  - `none` 模式下 `import_v41`：一条审计（开通）。
  - `missing_watermark_v42`：SQL 删除水位行（构造行丢失）；一个 `budget` 对象、一个 `run` 对象；三个暂存工件。
  - `bare_watermark_row_v42`：`bump_watermark` 与一条审计；实验组另用 SQL 插一行无状态的 0 级行。
  - `package_credential_before_row_v42`：SQL 插入 0 级行。
  - 种子用例：额外写一个与种子无关的 `run` 再撤权。
  - 管理产品路径用例：只写一个受控 blob 文件（不入库）。
  - `stage_current_rowless_v42`：按现行来源安装包来源并写一条受信轨迹来源。
  - `rowless-probes`：测试树改写（见 2.10），`step_terminal` 探针另用 SQL 插入 0 级行。

## 8. 登记增量清单

- 新常量：0 级行摘要。
- 新增离线命令：给已有实例补 0 级行并做快照（二期）。
- 无新增迁移、记录类型或管理操作。
- 新增测试文件：`evo-storage/tests/birth_row_guard_v42.rs`；`evo-engine/tests/` 下 `missing_watermark_v42.rs`、`birth_row_product_path_v42.rs`、`bare_watermark_row_v42.rs`、`package_credential_before_row_v42.rs`、`stage_current_rowless_v42.rs`。是否需要进测试清单类登记未核对。

## 9. 收紧为缺行即拒：已有实测能说明什么

`tighten.patch`：`formal_authority.rs` 两处编译输入读取改为无行一律拒绝，正式权威记录（`:5978`）改为无行即拒、不再写“无”。只用于对照，不在本任务合入范围。

### 9.1 哪些既有用例会失败

用例一行不改、跑 `evo-engine` 全部测试（慢用例跳过），只在收紧后失败的有 9 条（`tighten-full.txt`）。它们都直接调库、命名空间从不建行，二期须给夹具补行：

| 目标 | 用例 |
|---|---|
| `compiler_formal_binding_v42` | `audit_f01_production_compiler_rejects_custom_search_and_explicit_patch`、`replay_binds_all_eight_origins_strategy_hash_and_untouched_search_parent_leaves` |
| `compiler_input_binding_v42` | `full_original_inputs_are_resolved_before_all_set_and_output_reads`、`registered_content_requires_latest_actual_admin_witness`、`verified_optional_parent_strategy_assertion_persists_one_bundle_identity` |
| `compiler_preflight_atomic_v42` | `current_empty_root_required_baselines_bind_loaded_preimages`、`full_compiler_use_gate_and_effect_share_the_same_caller_transaction`、`latest_profile_update_is_seen_inside_the_callers_existing_session` |
| 库内单元测试 | `formal_authority::current_source_test_support::current_empty_root_preimages_are_reloaded_in_one_session` |

这次整跑以 root 进行，另有 73 条在基线与收紧后都失败，单看它看不出收紧是否也影响这些用例。换掉环境因素后重跑，73 条在基线与收紧后**都通过**，所以在本节范围内，因收紧而失败的就是这 9 条：

| 条数 | 整跑时失败的原因 | 补跑 |
|---|---|---|
| 62 | 15 条轨迹导出：构建的源码树被改过，导出拒绝不干净的构建。其余 47 条归因于 root：14 条的失败信息直接写明不允许 root，其余是连带失败或没有直接写明；47 条里有 28 条在 [output-contract](../output-contract/evidence/regression-nonroot.txt) 里已有 root 与非 root 对照（在那份报告的补丁树上） | 非 root 用户、干净源码树，18 个目标两边各跑一遍，这 62 条都通过（`masked.txt`）。两个条件是一起换的，没有分开验证 |
| 11 | `early_stop_certificate_binding_v42` 10 条、`replay_economics` 1 条：本机默认 `python3` 自带的 SQLite 3.55.0 把虚拟表隐藏列的类型报成 `BLOB`，存档夹具里是空串 | 换用 SQLite 3.45.1 的 `python3`，两个目标两边都全过（`masked-sqlite.txt`） |

- 已核实须非 root 才能通过的有 `exploration_recovery_counting_v42` 3 条和库内 `hosts::config_precedence_tests` 2 条，都在 62 条里。
- `masked.txt` 里两边各多 1 条失败 `trace_export_v45::trace_export_uses_compiled_exporter_identity`，断言处是读仓库 HEAD；它在 root 整跑里两边都通过，不在 73 条里。
- 整跑对照时基线树也须是改过的状态（只加一行注释），否则 15 条轨迹导出用例会被误算成收紧造成。

第 2.10 节 13 处 null 是另一回事：那是先把夹具的建行拿掉才出现的。对应的 9 条用例（目标与处数见 2.10），在“从不建行”的树上（`tighten.txt`）：2 条（`compiler_input_binding_v42`、`compiler_preflight_atomic_v42` 那两条）基线通过、收紧后失败；其余 7 条基线上本来就失败（其中 5 条直接报缺行，另 2 条的输出没有点名缺行），收紧后失败点提前。这 7 条的夹具平时自己建行，用例不改时不受收紧影响。

一条未查明的失败：收紧半段共跑过三次，其中一次多出 `formal_external_host_authority_v42` 的 `registered_external_host_complete_batch_issues_authority_and_release_view_recognizes_it`。那次运行后来被中途停止，日志没有留下。另两次写下的 `tighten-full.txt` 逐字节相同，这条用例都通过。之后在收紧版与基线上各重复 13 次（单独跑 10 次、整文件 3 次，其中 8 次在 CPU 满载下），全部通过。那次停下的运行、这些重复与逐字节比较的输出**未入库**。没有计入上面的 9 条，**原因未查明**。

只跑了 `evo-engine`，跳过了慢用例 `batch_and_read_recompute_use_same_threshold`；其他包**未实测**。

### 9.2 有没有产品入口在无行时走到这三处

| 处 | 结果 |
|---|---|
| `:3940` / `:7956` | **走到了**：真实管理受理的 `optimization.step`。授权不允许摘录时，基线返回 `forbidden`、收紧后返回 `conflict`，说明无行时先通过了宽容读取，才走到授权检查。授权允许时两边都是 `conflict`。两种情形都没有写下绑定、模型调用 0 次、仍无行。没有区分走的是两处中的哪一处 |
| `:5978` | 未发现 |

这一点与收紧方向不冲突：该入口在无行时本来就以拒绝结束，收紧只改变拒绝码。另外，`tighten.patch` 下 `scripts/smoke_cli.py` 通过（服务启动与提交、MCP、管理作业），已覆盖的这些入口不依赖宽容读取。

没有走到的入口同 2.9 末表（二期补行命令合入前补齐）。按读码，`exploration` 的逐步执行和监控归纳也会先做同一读取，未实测。

### 9.3 硬拒与放行之分，已有数据说明什么

- 放行一类（水位为 null 的记录）：有数据。2.4 与 2.9 表明补行后这类记录失效或不可重放，结果是拒绝，没有出现静默通过。
- 硬拒一类（既有撤权痕迹又缺行）：**未测**。现有库里没有“撤权痕迹在、水位行不在”的样本；J-7 只测了“有状态、行被删”，不含撤权痕迹。

