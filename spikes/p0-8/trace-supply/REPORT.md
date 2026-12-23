# P0-8 探路记录：无诊断轨迹的去向与 `parent_family` 取值（plan2:D-112 第 6 项 (g)(h)）

基线 `df5fc783d9df03d0ef5385b7b27ff0e0de2e5af6`。全部用回环夹具，没有访问任何模型 API。没有产品代码改动，因此没有“改前 / 改后”之分：`changes.patch` 只含探路测试（及测试夹具参数化）。`entry-reject.patch` 是单独的附件：用来看拒收会不会弄红现有测试的临时改动，不并入 `changes.patch`，也不是拟议的正式实现。

## 1. 结论表

| 探路点 | 结论 | 一句话依据 | 证据 |
|---|---|---|---|
| (g) 无诊断轨迹的去向 | 已查清 | 无诊断 `task_failure` 与 `incomplete` 进 `excluded`，`success` 进成功批；两批皆空时作业 `Succeeded`、`error_code` 为空、0 次模型调用 | `evidence/http.txt`、`evidence/step-source-mix.txt` |
| (g) 失败批的实际来源 | 已查清：没有生产供料方，失败批恒空；不阻断 plan2:LC-06a、plan2:LC-06c | 生产代码没有任何路径生成诊断，相关验收判据都不依赖失败批。已知限制与重开条件见 4.2 | `evidence/production-writers.txt`、`evidence/http.txt` |
| (g) 只有成功批能否出候选 | 通（夹具评测器下） | 仅成功来源的一步得到 `CurrentCandidate` | `evidence/success-only-candidate.txt` |
| (g) 单批超过 8 条 | 整步失败 | 9 条同类来源：`Blocked`、`step_error_invalid`、0 次模型调用 | `evidence/step-source-mix.txt` |
| (h) `parent_family` 取值规则 | 任意合法标识符可行；取值按裁定为固定常量（4.3，待写回审定） | 常量族、正文带头行的来源经真实 HTTP 路由提交后走完选择、分批和一次真实作业，头行标识未进模型请求 | `evidence/header-chain.txt`、`evidence/http.txt` |
| 名额占用（plan2:UV-34 补实测） | 一次首次成功提交：`Run` +1、`Event` +0 | 同 id 同载荷重放与同 id 异载荷（409）都不再占 | `evidence/http.txt` |

## 2. 实测过程

命令见 `run.sh`。新增测试：

1. `crates/evo-http/tests/p0_8_trace_supply.rs`（5 项，经 127.0.0.1 上的真实路由提交）。来源选择与分批按管理路径同样的调用顺序执行：`store_source_selection` → `load_stored_source` → `ingest_trusted_run_records` → `build_reflection_batches`（基线没有来源选择的管理操作，见第 7 节）。
2. `management_cancellation_v43.rs` 的 `p08_step_outcomes_by_source_mix`：经 `ManagementDispatcher` 提交真实 `optimization.step` 作业。原 `paid_fixture` 改为带来源列表的 `paid_fixture_with`（原函数行为不变；控制记录要求 `source_ids` 有序，因此在夹具里排序）。
3. `optimization.rs` 的 `p08_success_only_sources_reach_a_development_candidate`：沿用 G1 用例的端口夹具，只给成功来源。
4. 头行链路（两步共用一个库文件）：`p08_a_header_line_outside_the_excerpt_over_http` 经路由写入来源，`p08_a_real_job_over_http_submitted_sources` 在同一个库上跑真实作业（默认忽略，需环境变量 `P08_DB`）。

### 2.1 四类轨迹经 `/v1/host/trace` 提交后的去向（四条均 200，基线现状）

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

### 2.4 `parent_family`：语义、可取值与反例

该字段在源码里的含义是任务族（独立簇），不是技能族：它是轨迹自身的属性（`crates/evo-core/src/optimization.rs:229`），独立簇数按任务父族计（`crates/evo-engine/src/practice.rs:838-839`），探针集与选择集按它做簇隔离（`crates/evo-engine/src/probe_compose.rs:11`）。运行包与快照里没有“技能族”字段；投影出的 `Skill.id` 是候选 id（`crates/evo-engine/src/service.rs:953`），每版都变。

约束只有 `identifier()`（1～128 字节，`[A-Za-z0-9-_.:]`，`crates/evo-core/src/lib.rs:104-121`）与两处一致。128 字节、用到全部允许标点的值实测通过。

备查（未采用的取值）：零技能会话的运行快照仍带 `profile_id`（实测值 `profile-a`，`release_id`、`bundle_digest` 为 `null`），可经 `POST /v1/host/snapshot` 取得，用它作族同样走得通。它来自 prepare 配置（`crates/evo-engine/src/service.rs:205`、`:222`），与 `pointer_epoch`、`release_id` 是独立字段（`crates/evo-engine/src/release_store.rs:202-205`）。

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

### 2.6 正文带头行、常量族（实测 A，通）

`record.body` = 一行头（prepare 的 `run_id`、派生后的 `session_id`、批次、工具、项目作用域，均为可辨认的占位值）加事件行；`excerpt_start` = 头行字节数含换行（190）；两处族为 `rsia-capture-sessions`。一条 `success`、一条无诊断 `task_failure`。

| 断言 | 结果 |
|---|---|
| 两条经 HTTP 路由提交 | 200 |
| 回读的 `excerpt` 逐字节等于 `body[excerpt_start..]`，且不含任何头行标识 | 成立 |
| `source_digest` 是整个 `body` 的摘要（不等于仅后段的摘要） | 成立 |
| 同 id 原样重放 | 200 |
| 同 id 只改头行一个字节并重算摘要 | 409 `conflict` |
| 同上但沿用旧摘要 | 403 `forbidden` |
| 来源选择与分批 | `success` 进成功批，另一条排除，独立簇 1 个 |
| 真实作业 | 1 次模型调用，走到开发评测（`keep_incumbent_not_improved`） |
| 模型请求体（2330 字节）含头行任一标识值或头行 schema 名 | 否 |

来源选择在 HTTP 侧以库函数完成（该管理操作未接线）。头行随 `record.body` 落库，能读原始来源的路径看得到它。

### 2.7 入口拒收的回归（实测 B）

临时改动：在 `HostService::record_trace` 拒收带 `diagnosis`、空白或超过 16 KiB 的 `excerpt`（`entry-reject.patch`）。证据 `evidence/entry-reject.txt`。

| 目标 | 结果 |
|---|---|
| `evo-engine`：`service` 12、`candidate_review` 17、`trace_export_v45` 8、`trace_export_management_v45` 7 | 全过 |
| `evo-http`：`service` 18、`candidate_review` 9、`health_v1` 2 | 全过 |
| 生效性：本记录的两项测试在该改动下 | 自报诊断与空 `excerpt` 变为 400，按预期变红 |

两个 `trace_export` 目标须在已提交的干净树上跑：未提交时导出器拒绝（`native exporter requires a clean known build commit`），首轮 11 项失败即此原因，已保留在证据里。现有测试没有一项因该改动变红。超过 16 KiB 一支未单独实测。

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

## 4. 裁定与最小改动

本节三项裁定中，4.1、4.3 改动已写明的规则，状态为“裁定（待规范窗口写回并经审定，审定前现状不变）”；4.2 属留白处取值。

### 4.1 Host 自报诊断：拒收（裁定（待规范窗口写回并经审定，审定前现状不变））

| 层 | 改什么 |
|---|---|
| 可信轨迹入口 `HostService::record_trace`（`crates/evo-engine/src/service.rs:689-696`） | 拒收带 `diagnosis` 的提交，用既有的 400 `invalid_input`；同处拒收空白或超过 16 KiB 的 `excerpt` |
| `optimization.source_selection.grant` 接线时 | 拒绝把带诊断的已存来源纳入授权 |

存量不动、照常可读。不加在 `StoredTraceAuthority::validate`（回读存量会失败，它还被 `crates/evo-engine/src/curriculum.rs:270` 使用），不加在 `optimization.step` 消费处。涉及 plan2:AM-26、plan2:AM-42 的先例，需新增一条 AM。

理由：
- 诊断说的是技能包的应用事实，真源在服务端；
- 它使每步多一次付费反思调用、成功批建议名额由 8 降为 4、内容进入模型输入，而付费方在读取面看不到；
- 二期没有合法发送方；
- 现在拒、以后放是纯增量，反过来不是。

被否决项：“保留并写明不核对”——写明不能阻止虚构的诊断占用付费调用与成功批名额。

### 4.2 失败批二期恒空：已知限制（留白处取值）

不新增来源，也不用客户端自报或放宽分批规则代替。

- plan2:LC-06a、plan2:LC-06c、plan2:A3-09 的判据都不依赖失败批。
- 零技能这一代没有可诊断的技能，失败反思从第二代起才适用。
- 可核对的诊断来源需要三条二期没有的链：轨迹到 prepare run 的关联、真实工具的受信应用回执、规则假设的生产者。
- 重开条件（任一）：plan2:LC-06c 第一步按既有规则上报且原因不在输出契约；以开发通道候选为父包的第二代连续 3 轮【初值】没有改进；应用回执或假设生产者被接通。
- 残余风险：真实模型下仅靠成功批能否得到严格更高的候选没有验证。

### 4.3 `parent_family`：固定常量（裁定（待规范窗口写回并经审定，审定前现状不变））

会话轨迹的两处 `parent_family` 取固定常量（建议 `rsia-capture-sessions`，字面由规范窗口定）。不取 `profile_id`，不按工作区派生。

| 理由 | 说明 |
|---|---|
| 语义与不可改 | 该字段是独立任务簇，写入后不可改（同 id 异载荷 409） |
| `profile_id` 高估 | 多身份下不同宿主类会被算成独立簇 |
| 工作区派生值高估且外泄 | 多 worktree 下同样高估，并把可还原的路径哈希送进模型请求 |
| 常量只会低估 | 与引擎自有来源写法一致（`service_fact_authority` 用常量族，所属 run 写在正文里，`crates/evo-engine/src/evidence.rs:564-615`） |

日后归族所需输入（prepare 的 `run_id`、派生后的 `session_id`、批次、工具、项目作用域）写进 `record.body` 首行，用 `excerpt_start` 排除在 `excerpt` 之外（实测 2.6）。

代价：仅由会话轨迹组成的来源集恒为 1 个簇，将来接上“至少 2 个簇”的检查（`crates/evo-core/src/evidence.rs:689`）会被拒。这是有意的失败关闭。

### 4.4 改动清单

| 函数 | 改什么 | 量级 |
|---|---|---|
| `rsia capture` 的可信轨迹提交（尚未实现） | 常量族；正文首行放归族输入；截取后正文为空则不提交；不带 `diagnosis` | 十几行 |
| `HostService::record_trace` | 4.1 第一层 | 约 6 行 |
| `source_selection.grant` 接线 | 4.1 第二层 | 几行 |
| `evolve cycle` 的前置核对（尚未实现） | `success` 来源多于 8 条时拒绝 | 十几行 |

### 4.5 超过 8 条的处置（归规范重写稿）

授权处拒绝带诊断来源之后，失败批恒空，`cycle` 的前置核对只需数 `success`：多于 8 条即拒绝。读取面给出 `outcome`（`crates/evo-engine/src/service.rs:666-677`），源码允许 Admin 调用该读取（同文件 `:638-661`），但 `cycle` 以 Admin 身份经 HTTP 读取 `outcome` 这条路径**未核实**。

不选另外两种做法的理由：
- 服务端截取：要另定确定性的挑选规则，且被丢掉的来源仍在授权与依赖里，调用者看不出实际用了哪些。
- 分成多批：批数上限是常量 2（`crates/evo-core/src/optimization.rs:10`），每批建议数等于 8 除以批数（`crates/evo-engine/src/optimization.rs:3095`）；增加批数要改常量、摊薄每批建议数，并增加付费调用次数。

## 5. 与规范写法对照

| 条款号 | 一致与否 | 实测 | 建议 |
|---|---|---|---|
| plan2:A2-12（`parent_family`） | 不一致 | 代码与运行包里没有所指的字段 | 按 4.3 |
| plan2:D-97 第 6 项（失败批供料） | 部分一致 | 现状：受信 Host 身份自报诊断即可进失败批 | 按 4.1、4.2 |
| plan2:D-99（`cycle` 的来源个数） | 不一致 | 单批超过 8 条整步失败，`step_error_invalid` 看不出原因 | 按 4.5 |
| 同上（结果呈现） | 未覆盖该情形 | 两批皆空时作业 `Succeeded` 且无 `error_code` | 按可观测字段判定并打印“没有可反思的来源” |
| plan2:UV-34 | 一致 | 一次提交 `Run` 1、`Event` 0；每会话 2 个 `Run` | 无 |

## 6. 回填建议

| 位置 | 内容 | 状态 |
|---|---|---|
| plan2:A2-12 所属的可信轨迹提交条款 | `parent_family` 取固定常量 | 裁定（待规范窗口写回并经审定，审定前现状不变） |
| 同上 | 正文首行放归族输入并排除在 `excerpt` 外；截取后正文为空则不提交 | 随上一行一并写回 |
| 同上，新增一条 AM | 入口与授权两层拒收自报诊断 | 裁定（待规范窗口写回并经审定，审定前现状不变） |
| plan2:D-97 第 6 项 | 失败批二期恒空、重开条件与残余风险 | 裁定（留白处取值） |
| plan2:D-112 第 6 项 (g)(h) | (g) 已查清：失败批无生产供料方；(h) 任意合法标识符可行，取固定常量 | 探路结果 |
| plan2:D-99（`cycle`） | 按 4.5 与第 5 节第 4 行增补 | 归重写稿 |
| 勘误 | 可信轨迹提交条款里 `parent_family` 一条指向的探路点应为 (h)；plan2:UV-29 写的探路点数与 plan2:D-112 第 6 项不一致 | 勘误 |

## 7. 未覆盖与限制

- 未实测：多身份指针的真实 prepare（基线未实现 v2 多身份），以及多身份令牌调用 `/v1/host/snapshot`；同一指针两次发布前后 `profile_id` 不变的端到端对比；`capture` 本身（未实现）；超过 16 KiB 的 `excerpt`（含入口拒收的该分支）；授权处拒收带诊断来源（管理操作未接线）；超过 200 条来源；非受信 Host 身份的拒绝；Admin 经 HTTP 读取 `outcome`；备份恢复后的含诊断来源；来源被撤权后的重放占用。
- 基线没有 `optimization.source_selection.grant` 管理操作（`store_source_selection` 只有测试在调用），本记录的“来源选择”是库函数调用；规范已记为待接线。
- 只有成功批的候选结论使用夹具开发评测报告；真实评测器能否接受该类候选未验证。

**预置数据：**
- `p0_8_trace_supply.rs`：沿用 `service.rs` 的实例装配（登记一个夹具宿主表面、`HostPrepareConfig` 的 `profile_id = profile-a`、固定令牌）。轨迹全部经路由提交。不影响结论：被探的校验与分批没有被绕过。
- `management_cancellation_v43.rs`：沿用 `paid_fixture`（预装编译器输入、根预算、开发控制、编辑模板、水位行、进程内假传输）；轨迹经 `store_trace_authority` 写入（与路由同一个写入函数）；成功与无诊断来源的族取夹具指针 `management-profile`。水位行预置属探路点 (j)，与本题无关。
- `optimization.rs`：沿用 G1 用例的内存日志与端口夹具。
- 头行链路：头行里的 `run_id` 等是占位值，没有经 prepare 产生；作业一侧沿用 `paid_fixture`，来源不再由夹具写入。
- `entry-reject.txt` 的第 2 段在一次性克隆里做了临时提交，只为让导出器接受构建。

## 8. 登记增量清单

需新增一条 AM（4.1）。不新增操作、路由、错误码或登记项；代码改动限于 `HostService::record_trace` 与来源授权接线处的校验。
