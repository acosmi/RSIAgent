# P0-8 探路记录：无诊断轨迹的去向与 `parent_family` 取值（00 D-112 第 6 项 (g)(h)）

基线 `df5fc783d9df03d0ef5385b7b27ff0e0de2e5af6`。全部用回环夹具，没有访问任何模型 API。没有产品代码改动，因此没有“改前 / 改后”之分：`changes.patch` 只含探路测试（及一处测试夹具参数化）。

## 1. 结论表

| 探路点 | 结论 | 一句话依据 | 证据 |
|---|---|---|---|
| (g) 无诊断轨迹的去向 | 已查清 | 无诊断 `task_failure` 与 `incomplete` 进 `excluded`，`success` 进成功批；两批皆空时作业 `Succeeded`、`error_code` 为空、0 次模型调用 | `evidence/http.txt`、`evidence/step-source-mix.txt` |
| (g) 失败批的实际来源 | 已查清：没有生产供料方，失败批恒空；不阻断 LC-06a、LC-06c | 生产代码没有任何路径生成诊断，这两项验收也都不要求失败批。限制：二期只从成功轨迹反思，真实模型下只靠成功批能否得到严格更高的候选没有验证 | `evidence/production-writers.txt`、`evidence/http.txt` |
| (g) 只有成功批能否出候选 | 通（夹具评测器下） | 仅成功来源的一步得到 `CurrentCandidate` | `evidence/success-only-candidate.txt` |
| (g) 单批超过 8 条 | 整步失败 | 9 条同类来源：`Blocked`、`step_error_invalid`、0 次模型调用 | `evidence/step-source-mix.txt` |
| (h) `parent_family` 取值规则 | 通（取该 run 的 `profile_id`） | 零技能会话按此规则走完提交→来源选择→分批；同规则的值走完一次真实 `optimization.step` 作业 | `evidence/http.txt`、`evidence/step-source-mix.txt` |
| 名额占用（UV-34 补实测） | 一次首次成功提交：`Run` +1、`Event` +0 | 同 id 同载荷重放与同 id 异载荷（409）都不再占 | `evidence/http.txt` |

## 2. 实测过程

命令见 `run.sh`。三组新增测试：

1. `crates/evo-http/tests/p0_8_trace_supply.rs`（4 项，经 127.0.0.1 上的真实路由提交）。来源选择与分批按管理路径同样的调用顺序执行：`store_source_selection` → `load_stored_source` → `ingest_trusted_run_records` → `build_reflection_batches`（基线没有来源选择的管理操作，见第 7 节）。
2. `management_cancellation_v43.rs` 的 `p08_step_outcomes_by_source_mix`：经 `ManagementDispatcher` 提交真实 `optimization.step` 作业。原 `paid_fixture` 改为带来源列表的 `paid_fixture_with`（原函数行为不变；控制记录要求 `source_ids` 有序，因此在夹具里排序）。
3. `optimization.rs` 的 `p08_success_only_sources_reach_a_development_candidate`：沿用 G1 用例的端口夹具，只给成功来源。

### 2.1 四类轨迹经 `/v1/host/trace` 提交后的去向（四条均 200）

| 轨迹 | 去向 |
|---|---|
| `success`，无诊断 | `reflection-success` |
| `task_failure`，无诊断 | `excluded` |
| `incomplete`，无诊断 | `excluded` |
| `task_failure`，Host 自带 `skill_defect` 诊断（技能、包摘要、请求摘要、支持证据全部虚构） | `reflection-failure` |

### 2.2 一次 `optimization.step` 的返回（真实作业，`identity_only` 评测器）

| 来源组合 | 作业状态 | `error_code` | 模型调用 |
|---|---|---|---|
| 2 条无诊断 `task_failure` | `Succeeded` | 无 | 0 |
| 2 条 `incomplete` | `Succeeded` | 无 | 0 |
| 1 条 `success` | `Blocked` | `keep_incumbent_not_improved` | 1 |
| 1 `success` + 2 无诊断 | `Blocked` | `keep_incumbent_not_improved` | 1 |
| 8 条 `success` | `Blocked` | `keep_incumbent_not_improved` | 1 |
| 9 条 `success` | `Blocked` | `step_error_invalid` | 0 |
| 9 条有诊断 `task_failure` | `Blocked` | `step_error_invalid` | 0 |
| 8 `success` + 56 无诊断（64 源） | `Blocked` | `keep_incumbent_not_improved` | 1 |
| 8 `success` + 8 有诊断 | `Blocked` | `keep_incumbent_not_improved` | 2 |
| 8 `success` + 57 无诊断（65 源） | `Blocked` | `keep_incumbent_not_improved` | 1 |

- 两批皆空时的阶段记录为 `step_prepared, terminal_no_change, step_completed`；原因类 `no_eligible_reflection_batch`（`crates/evo-engine/src/optimization.rs:3082-3092`）只写在阶段事实里，作业状态不带。可观测的判定是：作业 `Succeeded`、阶段含 `terminal_no_change`、没有 `request_prepared`、没有候选。`terminal_no_change` 单独不够，因为别的“无变化”出口也用它。阶段清单经状态投影的 `optimization_stage_refs` 给出（`crates/evo-engine/src/dispatch.rs:9306-9312`）；本次在进程内读作业记录，HTTP 状态读取未实测。
- `keep_incumbent_not_improved` 是该夹具评测器的固有结果（原有用例同样如此），表示链路已走到开发评测；候选能否被接受由 2.3 另证。
- 8 条上限按“每批”计，被排除的轨迹不占该名额。来源总数在库函数层面另有 200 条上限（`crates/evo-engine/src/evidence.rs:198`、`crates/evo-core/src/evidence.rs:9`，未实测超限）；本次只测到 65 条。来源选择的管理操作尚未接线，接线后的请求层上限无从实测。

### 2.3 只有成功批

事实序列：`RequestPrepared, ResponseObserved, EditCompiled, DevelopmentRequestPrepared, DevelopmentObserved, TerminalCandidate`，结果为 `CurrentCandidate`。开发评测报告是夹具给定的，只证明“没有失败批不妨碍产出候选”，不证明效果。

### 2.4 `parent_family` 规则与反例

**规则：** `record.parent_family` = `trace.parent_family` = 本会话 prepare 所得 run 的运行快照中的 `profile_id`，原样使用，不派生、不截断。`rsia capture` 用状态文件里的 `run_id` 调 `POST /v1/host/snapshot` 取得（属它本来就允许调用的 `/v1/host/*`）。取不到快照时不提交。

**语义说明：** 该字段在源码里的含义是任务族（独立簇），不是技能族：它是轨迹自身的属性（`crates/evo-core/src/optimization.rs:229`），独立簇数按任务父族计（`crates/evo-engine/src/practice.rs:838-839`），探针集与选择集按它做簇隔离（`crates/evo-engine/src/probe_compose.rs:11`）。取 `profile_id` 是在现有可取得的值里选一个稳定的代表，不是找到了“技能族”字段。

- 零技能：`release_id`、`bundle_digest` 均为 `null`，`profile_id` 仍在（实测值 `profile-a`）。
- 换版本：运行快照的 `profile_id` 来自 prepare 配置（`crates/evo-engine/src/service.rs:205`、`:222`），在快照里与 `pointer_epoch`、`release_id` 是独立字段（`crates/evo-engine/src/release_store.rs:202-205`），发布新版本改变后两者而不改前者。未做两次发布的实测。
- 成本：capture 要多调一次 `/v1/host/snapshot`，须计入它的总时限。多身份模式下该调用所用令牌能否通过，未测。
- 长度与字符：`profile_id` 本身经 `identifier()` 校验（1～128 字节，`[A-Za-z0-9-_.:]`，`crates/evo-core/src/lib.rs:104-121`、`crates/evo-core/src/prepare_contract.rs:21`），因此按构造恒合法。128 字节、用到全部允许标点的值实测通过（该值直接提交，不是由 prepare 产生的）。
- 不能用作来源字段：投影出的 `Skill.id` 是候选 id（`crates/evo-engine/src/service.rs:953`），每版都变；运行包里没有任何“技能族”字段。

反例（全部实测）：

| 取值 | 结果 |
|---|---|
| 空串 | 400 `invalid_input` |
| `skills/review`、`skill family`、中文 | 400 `invalid_input` |
| 129 字节 | 400 `invalid_input` |
| `record` 与 `trace` 两处不一致 | 403 `forbidden` |

另有一个“提交能过、整步失败”的陷阱：`excerpt` 为空时提交 200，分批时报 `trace excerpt: expected nonempty text`，同一选择里的正常来源一起作废。

### 2.5 名额

空库 `(Run, Event) = (0, 0)`；一次 v1 prepare 后 `(1, 0)`；首次提交轨迹 `(2, 0)`；同 id 同载荷重放 200，`(2, 0)`；同 id 异载荷 409，`(2, 0)`；第二条来源 `(3, 0)`。即一个会话（一次 prepare + 一次提交）占 `Run` 2、`Event` 0。

## 3. 源码证据

(g)
- 分批与排除：`crates/evo-core/src/optimization.rs:319-333`；每批上限 `:11`、`:334-338`。
- 诊断函数 `diagnose_application`（同文件 `:90`）在 `src` 里没有调用方。
- 生产代码里的写入方只有两处函数：`HostService::record_trace`（`crates/evo-engine/src/service.rs:689-696`，原样落库）与 `record_service_facts`（`:704`，固定 `diagnosis: None`、`outcome: Incomplete`、族 `rsia-service-facts`，见 `crates/evo-engine/src/evidence.rs:592-609`，因此恒被排除）。其余 `store_trace_authority` 调用（`broker.rs`、`development.rs`、`import.rs`、`evidence.rs` 内，以及 `dispatch_late_cancel_tests.rs`）都在测试代码里。`record_service_facts` 在 `src` 里也没有调用方。
- `StoredTraceAuthority::validate`（`crates/evo-engine/src/evidence.rs:416-447`）不看 `diagnosis`：`skill_id`、`bundle_digest`、`support` 一概不核对。调用者必须是实例配置的受信 Host 身份（角色、命名空间、actor 三项相符，`crates/evo-engine/src/service.rs:111-118`），别的身份即使角色为 Host 也被拒（依据源码；实测的拒绝用例是 Agent 令牌，403）。`outcome`、`excerpt`、`body` 本来也由同一身份自报，所以诊断不核对是**证据边界缺口**，不是越权。
- 已存来源不会因入口改动而消失：存储层对轨迹权威的两处校验都不看 `diagnosis`（撤权清理路径 `crates/evo-storage/src/lifecycle.rs:919-945`，重放来源校验 `crates/evo-storage/src/replay.rs:621-627`），备份是库的副本，含诊断的已存来源恢复后仍原样可读（备份恢复未实测）。
- HTTP：路由 `crates/evo-http/src/lib.rs:244`、处理函数 `:498-507`、请求体上限 64 KiB `:38`。

(h) `parent_family` 受到的全部检查与用途
- 提交：`evidence.rs:425`（两处相等）、`:432`（`identifier`）。
- 来源选择后：`evidence.rs:214`（`identifier`）、`:250`（并入 `independent_clusters`）。
- 分批：`optimization.rs`（evo-core）`:298`（`identifier`）、`:314-317`（与 binding 相等且在 `independent_clusters` 中）、`:370-373`（记入 `independent_parent_families`，`optimization.step` 对它没有数量门槛）。
- 引擎复核：`crates/evo-engine/src/optimization.rs:3653`、`:3672`；进入请求摘要 `:4503`；整批轨迹（含该字段）序列化进模型请求 `:3107`。
- 评审回读：`crates/evo-engine/src/review.rs:2126`、`:2154`。
- 存储层：`crates/evo-storage/src/lifecycle.rs:936`、`:943`；`crates/evo-storage/src/replay.rs:627`、`:1786-1794`、`:2027-2039`。
- 下游统计：`crates/evo-engine/src/curriculum.rs:220-283` 把发布来源的族汇总为资产绑定族，`:1794` 按族消费复测标记（写入端 `record_applied_learning_asset` 在 `src` 里没有调用方）；`crates/evo-core/src/evidence.rs:689` 要求至少 2 个族（唯一调用方 `closed_loop` 模块在 `src` 里没有被引用）。
- 没有任何一处把 `parent_family` 与 `compiler.profile.id` 或技能包做交叉核对。

## 4. 须改的函数与最小改动

| 函数 | 改什么 | 量级 |
|---|---|---|
| `rsia capture` 的可信轨迹提交（尚未实现） | 调 `/v1/host/snapshot` 取 `profile_id` 填两处 `parent_family`；截取后正文为空则不提交；不带 `diagnosis` | 十几行 |
| `evolve cycle` 的前置核对（尚未实现） | 来源中 `success` 多于 8 条，或 `task_failure` 多于 8 条时拒绝 | 十几行 |
| `HostService::record_trace` | 仅当裁决取 4.1 的（乙）时：拒收带 `diagnosis` 的提交 | 约 3 行 |
| 同上（可选加固） | 入口拒收空白或超过 16 KiB 的 `excerpt` | 约 3 行 |

`parent_family` 规则本身不需要改服务端代码。

### 4.1 Host 自报诊断的处置（须 owner 裁决）

- **（甲，建议）保留现状**，写明服务端不核对诊断，RSIA 自带的客户端恒不带诊断。失败批在二期恒空。
- **（乙）拒收**，只能加在 `HostService::record_trace` 入口。不能放进 `StoredTraceAuthority::validate`：它同时用于回读（`load_stored_source`，以及 `crates/evo-engine/src/curriculum.rs:270`），改在那里会让已存的含诊断来源读不出来。备份恢复与重放会原样带回已存的含诊断来源，（乙）拦不住它们。

### 4.2 超过 8 条的处置（归规范重写稿）

建议 `cycle` 在前置核对时拒绝：`success` 数大于 8，或 `task_failure` 数大于 8。读取面只给 `outcome`、不暴露有无诊断（`crates/evo-engine/src/service.rs:666-677`），只能保守计数，因此会拒掉一部分引擎本可接受的组合（例如本次实测走通的 8 成功加 56 无诊断失败）。源码允许 Admin 调用该读取（同文件 `:638-661`），但 `cycle` 以 Admin 身份经 HTTP 读取 `outcome` 这条路径**未核实**。

不选另外两种做法的理由：
- 服务端截取：要另定确定性的挑选规则，且被丢掉的来源仍在授权与依赖里，调用者看不出实际用了哪些。
- 分成多批：批数上限是常量 2（`crates/evo-core/src/optimization.rs:10`），每批建议数等于 8 除以批数（`crates/evo-engine/src/optimization.rs:3095`）；增加批数要改常量、摊薄每批建议数，并增加付费调用次数。

## 5. 与规范写法对照

| 条款号 | 一致与否 | 实测 | 建议 |
|---|---|---|---|
| 01 §3.7.4（`parent_family`） | 不一致 | 代码与运行包里没有所指的字段；零技能会话没有技能包内容 | 写为运行快照的 `profile_id` |
| 01 §3.7.4（失败批供料）、00 D-97 第 6 项 | 部分一致 | 自带客户端如此；受信 Host 身份自报诊断即可进失败批 | 按 4.1 裁决 |
| 01 §3.9.5、00 D-99（`cycle` 的来源个数） | 不一致 | 单批超过 8 条整步失败，`step_error_invalid` 看不出原因 | 按 4.2 |
| 同上（结果呈现） | 未覆盖该情形 | 两批皆空时作业 `Succeeded` 且无 `error_code` | 按可观测字段判定并打印“没有可反思的来源” |
| UV-34、01 §3.6 | 一致 | 一次提交 `Run` 1、`Event` 0；每会话 2 个 `Run` | 无 |

## 6. 回填建议

- **01 §3.7.4**：`parent_family` 取本会话 run 运行快照的 `profile_id`，零技能会话同样适用，取不到则不提交；capture 的总时限计入这次读取。
- **01 §3.7.4**：客户端规则补“截取后正文为空则不提交”。
- **01 §3.7.4**：写明失败批没有生产供料方；Host 自报诊断的处置按 4.1（须 owner 裁决）。
- **00 D-112 第 6 项 (g)(h)**：记为“(g) 已查清：失败批无生产供料方，不阻断 LC-06a、LC-06c；(h) 通”。
- **01 §3.9.5（`cycle`）**：按 4.2 与第 5 节第 4 行增补。
- **勘误**：01 §3.7.4 里指向的探路点应为 (h)；01 §六 UV-29 行写的探路点数与 D-112 第 6 项不一致。
- **须裁决的取舍**（本规则的代价）：
  - 同一指针下的全部会话属同一个族，独立簇数恒为 1。`optimization.step` 不受影响；“至少 2 个族”的检查与按任务族的课程复测目前没有生产调用方，一旦接上会不适配。
  - 来源写入后不可改（同 id 异载荷返 409），将来换规则时存量轨迹无法回填。
  - 多身份下不同宿主类的 `profile_id` 不同，同一工作区会被记成多个独立簇（未实测）。

## 7. 未覆盖与限制

- 未实测：多身份指针的真实 prepare（基线未实现 v2 多身份），以及多身份令牌调用 `/v1/host/snapshot`；同一指针两次发布前后 `profile_id` 不变的端到端对比；`capture` 本身（未实现）；超过 16 KiB 的 `excerpt`；超过 200 条来源；非受信 Host 身份的拒绝；Admin 经 HTTP 读取 `outcome`；备份恢复后的含诊断来源；来源被撤权后的重放占用。
- 基线没有 `optimization.source_selection.grant` 管理操作（`store_source_selection` 只有测试在调用），本记录的“来源选择”是库函数调用；01 已记为待接线。
- 只有成功批的候选结论使用夹具开发评测报告；真实评测器能否接受该类候选未验证。

**预置数据：**
- `p0_8_trace_supply.rs`：沿用 `service.rs` 的实例装配（登记一个夹具宿主表面、`HostPrepareConfig` 的 `profile_id = profile-a`、固定令牌）。轨迹全部经路由提交。不影响结论：被探的校验与分批没有被绕过。
- `management_cancellation_v43.rs`：沿用 `paid_fixture`（预装编译器输入、根预算、开发控制、编辑模板、水位行、进程内假传输）；轨迹经 `store_trace_authority` 写入（与路由同一个写入函数）；成功与无诊断来源的族取夹具指针 `management-profile`。水位行预置属探路点 (j)，与本题无关。
- `optimization.rs`：沿用 G1 用例的内存日志与端口夹具。

## 8. 登记增量清单

无。`parent_family` 规则只在客户端；若拒收诊断或 `excerpt` 加固被采纳，是 `HostService::record_trace` 内的校验改动，不新增操作、路由或登记项。
