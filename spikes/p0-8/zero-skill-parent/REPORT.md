# P0-8 探路：零技能父包到候选（plan2:D-112 第 6 项 (a)(f)，plan2:D-103 第 1 项 (a)）

基线 `df5fc783d9df03d0ef5385b7b27ff0e0de2e5af6`。零付费：模型传输为进程内回环夹具。全部证据由 `run.sh <仓库根> <输出目录>` 生成（`P08_RELEASE=1` 另测 release 栈）。`evidence/01`～`12` 出自同一次整跑；`evidence/13` 是事后用 `P08_ONLY=13` 单独跑出的，只叠加了 `steps/predispatch-cancel.patch`。标“独立复核实测”的几处由集成窗口在合并前另行实测，原始输出没有收进本目录。

探路工作在 `spike/*` 上做、代码不合入 `main`（plan2:D-103 第 1 项）；合入的只有本记录目录，补丁都是附件，不含任何产品代码改动。

## 1. 结论表

表中“通”只在下列条件内成立：V3 包；开发题 1 道（记账另以 3 道测过一例，三道都是同一模板的生成题）；回环模型按手写内容给出建议；空根为正式记录类型、内容由夹具登记；`search_parent` 为空技能；撤权水位不变；非 root；主链路在单线程运行时上跑（中途插入动作的三项用 4 线程运行时）；debug 构建需要 2.5 MiB 以上线程栈；开发控制经库函数登记；回归只跑了 4 个既有目标。**不可外推到装配后的 `rsia serve` 与默认单用户部署档。**

| 探路点 | 结论 | 依据 | 证据 |
|---|---|---|---|
| (a) 改前 | 不通 | 经真实 `ManagementDispatcher` 依次撞出 5 处：评测器硬绑定、父包摘要、空正文、目标无指令行、开发执行调用不入作业账 | `evidence/01`～`05` |
| (a) 改后（本补丁） | 通（限上述条件） | 作业 `succeeded`，有 TerminalCandidate 事实；父包 0 分，候选 1,000,000 分 | `evidence/06` |
| (f) 三个 actor 互异 | 通（限上述条件） | 三者各不相同时全链路成功；任意两者相同在注册时被拒 | `evidence/06` |
| 第 ④ 处断点（plan2:D-97 未列） | 不通 → 本补丁改通 | 候选已产出，作业停在 `draining`、`pending_terminal_state=succeeded`，账本 4 行、作业登记 2 行 | `evidence/05` |
| 取消、撤销、进程被杀后的终态 | 到达终态（限所测 3 个时点）；进程被杀一例没有观察到预期中的 `draining` | 均为 `blocked` / `blocked_partial_commit`，账本行等于登记行，未重跑 | `evidence/06`、`09` |
| 作业外的同 id 预留（内容不同） | 拒绝、不收编；但作业永远到不了终态 | 见 2.13 | `evidence/06` |
| debug 构建默认线程栈 | 不通（仅 debug） | 2 MiB 栈溢出，2.5 MiB 通过；release 在 1 MiB 仍通过 | `evidence/08` |
| uid 0 下运行配置评测器 | 不通 | 目标拒绝 uid 0；模型调用已付费之后才失败 | `evidence/10` |
| 现有四个测试目标（默认栈、非 root） | 通 | 11、12、10、20 项全过 | `evidence/07` |
| 参考评测器的三处认领检查 | **未纳入本补丁** | 加上其中两处（直接写或在 `execute_side` 之外装箱）既有目标即在 debug 默认栈下中止；第三处（派发事务内）未加、未测栈。二期须补三处，且与装箱同做 | `evidence/11`、`12` |
| 预留提交后、派发前经管理操作取消 | 未派发、未结算 | 取消自身释放了仍为 `reserved` 的行；作业 `blocked` / `blocked_partial_commit` | `evidence/13` |
| 预留提交后、派发前作业租约失效（未取消） | **仍派发并结算** | 只有派发前的第三处认领检查能挡住；二期须补 | 独立复核实测，见 2.9 |

## 2. 实测过程

### 2.1 前置

空根（夹具登记 host、provider、冻结 profile、`EmptyRootAuthorization`，基线技能为空）；两条可信轨迹（一失败一成功）与来源选择；根预算；`ConfigProjectionControlV1`（executor=`rsia-dev-executor`、grader=`rsia-dev-grader`、proposer=`rsia-engine-worker`，1 道开发题）；编辑模板与改进器补丁。回环模型对失败批返回一条向空正文插入 `config_precedence.v1: highest_layer_first` 的 `EditSuggestion`，对成功批返回 `[]`。提交者是 Admin。

### 2.2 改前：按执行次序

每一步在上一步基础上只加一处修改（`steps/*.patch`，内含只用于取证的 `eprintln`）。

| 步 | 已加的修改 | 撞到的错误 | 模型调用数 | 作业状态 |
|---|---|---|---|---|
| 1 基线 | 无（运行时只能接 `RegisteredDevelopmentRunner`，指向配置控制） | `Conflict("development artifact envelope mismatch or redacted")` | 0 | `failed` / `conflict` |
| 2 | 评测器可接、按记录类型解码控制 | 读父包记录 `NotFound`（键是空根父包对象的摘要），转为 `development_projection_mismatch` | 2 | `blocked` / `blocked_partial_commit` |
| 3 | 父包摘要改为零技能包 | 父包正文为空 → `development_projection_mismatch` | 2 | 同上 |
| 4 | 空正文放行零技能基线 | `config projection requires exactly one layer-order instruction` | 2 | `draining` / `blocked_partial_commit`，`pending=blocked`；账本 3 行、作业登记 2 行，90 s 未进终态（第 ④ 处在出错路径上的同一表现） |
| 5 | 零技能父包侧记 0 分 | 无运行错误；作业到不了终态 | 2 | `draining`，`pending=succeeded` |

plan2:D-97 第 1 项的三处断点都存在，次序为 ①→②→③。此前还有一处（plan2:D-97 第 2 项所指的硬绑定），此后还有一处（第 ④ 处）。

### 2.3 第 ④ 处断点

`ConfigProjectionDevelopmentRunner` 没有接收作业认领，开发执行的两条预算行不写入作业的 `optimization.calls`。作业结束前要求账本中同一分组的调用集合与作业登记集合相等，不等则无法给出账目，作业停在 `draining`。改前实测（`evidence/05`）：账本 4 行（2 开发执行、2 反思，均已结算）、作业登记 2 行（仅模型）、`step=optimization_completed`、`pending_terminal_state=succeeded`，观察 90 s 未进终态。候选包与 TerminalCandidate 事实此时已经落库。改后同一命令：4 行对 4 行，`succeeded`。

### 2.4 改后

- 父包摘要 `aaac0fba…4de6a4`，取自空根授权的全 Keep 编译结果；不是空根父包对象摘要 `e053610b…`。
- 落库：记录 id `formal-bundle-<摘要>`，由服务端在 `resolve_inputs` 中以提交者（Admin）身份调用 `compile_current_in_session` 写入；`bundle.skill.content` 为空，`original_parent` 为空根。
- 候选摘要 `53951212…`，正文 `config_precedence.v1: highest_layer_first`。
- 得分：父包 0，候选 1,000,000。

### 2.5 零技能父包侧：不执行目标

本补丁让父包侧直接得到输出 `null`，评分器按六字段比对得 0。

- 与“执行目标、找不到指令行时记 0”结果相同：零技能包正文与适用范围都为空，投影的指令表恒为空，执行目标必然得到第 4 步的那个错误，两种写法都是 0 分。
- 选不执行的理由：另一种写法要靠匹配错误文字来识别“找不到行”，会把同一调用里的其他失败（不支持的指令、工作区或 uid 错误）一并记成 0。
- 差别：父包侧不建立配置工作区，也不做冻结快照比对。
- 记录照常存在（`evidence/06`）：父包侧有执行收据、输出记录（`output_utf8="null"`）、预算行（结算 0），每题有评分收据（`parent_score=0 passed=false`）；候选侧输出是真实 JSON。
- 非空父包仍真实执行：直接调用评测器，`nonempty-low` 父包输出 JSON、得 0；`nonempty-high` 父包输出 JSON、得 1,000,000。

### 2.6 零技能基线的判据

`is_zero_skill_baseline(父包, 候选)`：父包记录的 `original_parent` 是 `EmptyRoot`；父包与候选的 `profile_id`、`parent_digest`、`baseline_digest` 相同；父包技能五个字段全空。两条记录此前都已经过 `verify_current_bundle_in_session`（按 Admin 登记的授权重放并比对绑定）。

- 最小：不新增记录类型或登记操作。
- 不由请求指定：父包摘要由服务端在 `optimization.step` 内派生，请求里没有这个字段；判据只读经重放的记录。
- “登记”在此指空根授权这条登记本身；代码里没有单独的“零技能基线摘要登记表”。
- **残余**：判据不要求摘要等于该根的全 Keep 编译结果。包摘要还含改进器来源标记（读码），因此同一空根下可以有技能全空、仅改进器来源标记不同而摘要不同的包（本次未构造实测），它们也会按零基线记 0 分。技能五个字段全空时投影必为空、得分必为 0，改进器来源标记不影响得分。二期由“根授权登记时写入唯一零技能凭证、步骤内只读”收口。
- 摘要是 V3 包的摘要；基线上没有 `ResolvedBundleV4`，V4 落地后该值会变。
- 父包与候选分属不同档案或不同根的情形未实测（本夹具只有一个根）。

### 2.7 反例

| 反例 | 结果 | 证据 |
|---|---|---|
| 同一空根、正文空但适用范围非空的包作父包（直接调用评测器） | `development_projection_mismatch` | `06` |
| 正文为空的候选（直接调用评测器） | `development_projection_mismatch` | `06` |
| 零技能包同时作父包与候选（直接调用评测器） | `development_projection_mismatch` | `06` |
| 经 `optimization.step`，建议只改适用范围（候选正文空） | `blocked` / `edit_compile_failed`；模型调用 2 次（**已付费之后才失败**）；账本只有 2 条模型行；无 `EditCompiled` 事实；**无候选包记录**。库里有 1 条包记录，是 `resolve_inputs` 落库的零技能父包（本报告标为不可合入的写法） | `06` |
| `identity_only` 控制 | `keep_incumbent_not_improved`，不产出候选 | `06` |
| 父包授权不是空根（已批准发布）且正文空 | **未实测**：开发实例造不出已批准发布 | — |

### 2.8 三个 actor（点 (f)）

| 身份 | 值 | 出现在 |
|---|---|---|
| 提案人 | `rsia-engine-worker` | 运行时 `journal_context`、作业 `journal_actor`、模型调用的 `producer_actor`、阶段事实属主 |
| 执行者 | `rsia-dev-executor` | 开发调用的 `producer_actor`、执行收据 `executor_actor` |
| 评分者 | `rsia-dev-grader` | 评分收据 `grader_actor` |

任意两者相同的拒收处（实测）：

- `ConfigControl::decode`（注册控制时）：三种两两相同均 `Invalid("executor, grader, and proposer must be distinct actors")`。
- `ConfigProjectionDevelopmentRunner::with_result_clock`：执行者 = 评分者 → `Forbidden`。
- 运行时接线与控制记录不符（提案人 = 执行者或评分者）：作业 `failed` / `conflict`，零模型调用。

链路上要求相等的只有：`journal_context` 的 actor 等于控制的 `proposer_actor`（`resolve_inputs`、`initialize_progress`）。broker 的 actor 设成另一个值时作业仍然成功。没有发现要求执行者、评分者与提案人相等的地方。

### 2.9 线程栈

- debug 构建、默认 2 MiB：新路径栈溢出（进程中止）；2.5 MiB 通过；`identity_only` 路径默认栈通过。溢出时的调用链在作业任务内：`run_job → … → run_optimization_step → DevRunner::run → execute_side → load_bundles → verify_current_bundle_in_session_inner`。
- release 构建：默认、1 MiB 均通过。
- 生产影响：`rsia` 用默认参数的 `#[tokio::main]`，工作线程栈为 2 MiB，作业在工作线程上轮询。按本测量，release 产物在此路径不受影响；debug 产物一旦装配优化运行时，会在此路径中止进程。今天 serve 传 `None`，不可达。栈测量用的是 current-thread 运行时；多线程运行时的栈需求未测。
- 对合入的影响：本补丁新增的测试目标在默认栈下中止，若合入 CI 需设 `RUST_MIN_STACK` 或先把深层 future 装箱（本次未做，未实测装箱效果）。

**三处认领检查与栈余量**：参考评测器 `RegisteredDevelopmentRunner` 另有三处认领检查（`require_call` / `admit_new`）：

1. 采用已有回执时（`development.rs:2753`）；
2. 预留前（`development.rs:2833`、`:2839`）；
3. 派发事务内（`development.rs:3106`～`:3140`，检查在 `:3113`、`:3116`）：不通过就在同一事务里释放尚未派发的预留。

配置评测器的派发事务（`development_projection.rs:1536`～`:1564`）没有第 3 处，本补丁也没有加。把第 1、2 处补进 `execute_side` 后，新路径与反例都通过，但一个既有目标在 debug 默认栈下中止。

| 项 | 值 |
|---|---|
| 目标与用例 | `config_precedence_development_v45`：`forged_output_or_projection_does_not_verify_even_with_recomputed_outer_digests` |
| 栈大小 | 测试线程默认 2 MiB，debug 构建 |
| 现象 | `has overflowed its stack`，进程中止，`exit=134`（`evidence/11`） |
| 该用例所需的栈（`evidence/12`，每档 256 KiB） | 基线：1792 KiB 溢出，2048 KiB 通过；本补丁：同基线；本补丁加检查：2048 KiB 溢出，2304 KiB 通过 |
| 含义 | **未改动的基线在默认栈下的余量就不足 256 KiB**，与本补丁无关；之后在这条路径上加代码都可能触顶 |

最小复现（非 root 用户；在基线的临时 worktree 里）：

```
git apply spikes/p0-8/zero-skill-parent/changes.patch
git apply spikes/p0-8/zero-skill-parent/steps/overflow-claim-checks.patch
env -u RUST_MIN_STACK cargo test --locked -p evo-engine \
  --test config_precedence_development_v45 -- --test-threads=1 forged_output_or_projection
```

不套第二个补丁时同一命令通过。那条路径不经作业认领（`management` 为空），新增代码并不执行，只是加大了 `execute_side` 的栈占用。试过两种装箱：在调用处 `Box::pin`；按仓库既有写法由非 `async` 函数返回装箱 future（`steps/overflow-claim-checks-boxed.patch`）。两种都仍然中止，前一种只有当时的实测、没有收进 `run.sh`。本补丁因此不含任何一处认领检查（第 3 处同样未加）。

二期必须补第 1、2 处的理由：

1. 没有“预留前”检查，作业外若已有一行内容完全相同、仍为 `reserved` 的预留，评测器会沿用它并记入作业账，等于收编了不属于本作业的调用。内容不同的由账本拒绝，已离开 `reserved` 的由本补丁保留的 `require_call` 拒绝。补上检查后，内容相同的外来行会从“收编”变为“拒绝”，这一行仍留在账本里，作业反而落入 2.13 的情形，所以 2.13 的收尾必须与这里同批做。
2. 没有“已有回执”检查，作业外产出的回执会被当作本作业的执行结果使用，不再核对它的调用是否登记在本作业名下。后果不止于此：这条调用不在作业的登记集合里，账目永远对不上，作业同样到不了终态（2.13）。
3. 参考评测器各处都有，两个评测器接入同一条作业链路，守卫不应有强弱之分。

第 1、2 条已由独立复核实测（用公开的 `issue_config_projection_execution_receipt` 在作业外造行）：

- 作业外建立的同一 `reserved` 行被直接采用并记到本作业名下，作业 `succeeded`，账本 4 行、登记 4 行。
- 作业外的父包侧回执被直接采用，不按作业认领复核；候选与 `terminal_candidate` 事实都已写入、`pending_terminal_state=succeeded`，作业却一直停在 `draining`，账本 4 行、登记 3 行。

**第 3 处缺口的范围。** 取消与租约失效被登记调用时的复查挡住，只对预留提交**之前**成立（`record_call` 与预留同一事务；2.12 实测候选侧不留预算行）。预留提交之后还要执行目标才进派发事务，而配置评测器的派发事务不查认领。对取消这一途径做了实测（`steps/predispatch-cancel.patch` 在这个位置加一个只用于取证的回调点，因为这段时间内没有时钟读取；`evidence/13`）：**没有派发**。管理取消受理后会顺带释放本作业仍为 `reserved` 的行（`dispatch.rs:1073`～`:1084`），取消返回时开发行已是 `cancelled`、无派发号，作业 `blocked` / `blocked_partial_commit`，账本 3 行、登记 3 行。随后对这一行的派发以 `Internal` 错误返回而不是带类型的拒绝（实测）；原因是派发函数对已不是 `reserved` 的行按设计返回原行、不给新派发号，而评测器直接取派发号，取不到就报 `Internal`（读码，`budget.rs:4276`、`development_projection.rs:1608`）。终态与账目不受影响。

没有这层释放时会照常派发：

- **租约失效而作业没有被取消（独立复核实测）**：在预留提交与派发之间停 4 秒，把作业的 `lease_until` 改为 1。此时单独调用 `admit_new` 返回 `Conflict("management job lease fence changed")`，评测器却照样派发并结算（`dispatched_at` 有值），作业终态 `blocked`。所以租约失效**在**缺口之内。
- **取消已提交而释放尚未执行，以及工作线程停止落在同一窗口（读码，未实测）**：派发事务只看预算行、租约、根与分组是否停止、来源和并发数，不读作业，按读码会照常派发。若随后才轮到释放，已派发的行会被改成 `uncertain`，要人工对账，零费用的评测器也一样。

每个作业至多多出一次调用，因为下一次预留会被拒。配置评测器费用为 0；模型投影评测器若照此写法，这些情形下会在作业已停之后真实付费。

只补检查不装箱，既有目标就在默认栈下中止；只在 CI 里调大 `RUST_MIN_STACK` 只能让测试通过，部署时没有设这个变量的 debug 产物，工作线程仍是 2 MiB。它支持“装配前必须给深层 future 装箱并加默认栈回归，不能只靠环境变量”的裁定：**三处认领检查二期必须补（第 3 处与派发写入同一事务；失败时在同一事务内释放未派发的预留，已释放或已取消的视为已释放，并返回带类型的拒绝），且须与装箱同做；真实付费的评测器接线之前必须齐备。** 要装箱的是整条深层调用链，不只新增的几处；`evidence/11`、`12` 只测了两处检查，三处齐备时须重测默认栈。

### 2.10 uid 0

`OwnedConfigWorkspace::create`（`crates/evo-storage/src/lib.rs:8847`）要求真实与有效 uid 相同且非 0，并限定 macOS 与 Linux、固定使用系统临时目录。实测（`evidence/10`）：以 root 运行同一测试，**两次模型调用已经付费**，父包侧（不建工作区）结算，候选侧被拒、预留释放，作业 `blocked` / `blocked_partial_commit`。以 root 运行引擎的部署无法用配置评测器产出候选。仓库里现在没有服务单元或容器定义可供核对默认运行用户。

### 2.11 水位前进后的第二步

| 情形 | 结果 | 证据 |
|---|---|---|
| 同一水位、不同 `request_key` 的第二步 | `succeeded`，不冲突；账本 4 行、作业登记 4 行 | `06` |
| 经真实管理作业 `source.revoke` 撤销一条与选择、控制、包都无关的 run（`watermark_seq=2`），再跑一步 | `failed` / `conflict`，不增加模型调用；同一水位下直接编译零技能包得 `Conflict("compiled bundle identity reused")` | `06`、`09` |

原因（读码）：包记录 id 只由包摘要决定，记录内容含撤权水位（`compiler.rs:73`、`:555` 两处同样的比较），所以**受影响的是所有包，不只零技能包**；本次实测到的是零技能包。处理见第 6 节。

### 2.12 取消、撤销、进程被杀、作业外预留、3 道题

以下均是不含上述三处认领检查的本补丁的实测。

动作插入点用公开构造器 `ConfigProjectionDevelopmentRunner::with_clock` 实现，没有为测试改产品代码。

| 情形 | 结果 | 证据 |
|---|---|---|
| 预留已提交、尚未派发时杀掉进程，新 `ManagementDispatcher` 执行 `recover_pending` | 杀掉时开发行为 `reserved`；重启后 `blocked` / `blocked_partial_commit`，模型调用 0 次，开发行变为 `cancelled`（未重跑），账本 3 行、作业登记 3 行。事先预期会先进 `draining`：**没有观察到**（20 ms 轮询可能错过），这一点不能记为相符 | `06` |
| 父侧结算后、候选侧预留前取消 | 取消受理时 `Draining`，随后 `blocked` / `blocked_partial_commit`；候选侧没有预算行，开发行只有 1 条 `finalized`（runner 报 `management job lease fence changed`）；账本 3 行、登记 3 行 | `06`、`09` |
| 两侧执行结算后、评分前撤销来源 `run-failure`（真实管理作业，成功） | `blocked` / `blocked_partial_commit`；账本 4 行、登记 4 行。没有停在 `draining` | `06`、`09` |
| 作业外用公开的 `Store::reserve_budget_call` 预先建同 id、**内容不同**的 `reserved` 行 | 预留以 `call_id_reused_with_different_content` 被拒，不收编、不执行；账本 3 行、登记 2 行；作业停在 `draining`，见 2.13 | `06`、`09` |
| 3 道开发题 | `succeeded`；账本 8 行 = 2×3 开发行 + 2 模型行 = 作业登记 8 行 | `06` |

缺少认领检查时，内容完全相同的作业外预留会被记入作业账而不是拒绝；作业外已产出的回执不按作业认领复核，作业随后停在 `draining`。两项均由独立复核实测，见 2.9。

### 2.13 发现：分组内一行外来记录使作业永远到不了终态

- 现象（实测，外来行与评测器用同一调用 id）：作业停在 `draining`（`pending_terminal_state=blocked`），观察 90 s；经那一行自己的 fence 取消它之后再观察 90 s，仍是 `draining`。
- 原因：作业账目要求账本同一分组的调用集合与作业登记集合**完全相等**（`dispatch.rs:5666`、`:6148`）。多出一行外来记录，无论它是否已结算，账目都给不出来。
- 触发条件（读码）：**同一命名空间、同一分组**内的任何调用 id、任何计费范围都算（`budget.rs:4213` 按命名空间与分组取全部计费范围）；`Admin`、`Host`、`Evaluator`、`Worker` 四种角色都能写账本（`budget.rs:6001`）。进程内新增的付费点漏记作业账，也是同一结果（第 ④ 处即一例）。出厂 `serve` 不装配优化运行时，本情形不可达。
- 后果（读码，未实测）：`draining` 作业占住全实例唯一的管理派发槽（`capacity.rs:166`；计数含 `draining`）。除 `budget.call.reconcile`、`budget.calls.list_open`、`source.revoke`、`cleanup.continue`、`export.abort`、`asset.abort` 外的管理作业都会排队（`dispatch.rs:1405`～`:1415`），备份与升级前排空都会被挡住。
- 这是基线既有逻辑，不是本补丁引入的。
- **裁定（待规范窗口写回并经审定，审定前现状不变）**：不加强制置终态的操作；作业分组的预留只接受带作业认领的入口，漏登记在付费前就报错；万一仍出现，当作业登记集合是账本集合的子集、且全部行都已关闭时，以 `blocked` 结束并逐行列出外来行。登记的行在账本中缺失时（预留与登记同一事务写入，正常路径不会出现；只可能来自手工改库、存储损坏或代码缺陷），同样以 `blocked` 结束，用另一个错误码逐行列出缺失的行，并在同一事务内停止该根预算。

## 3. 源码证据（基线行号）

| 位置 | 内容 |
|---|---|
| `crates/evo-engine/src/optimization.rs:2506`、`:2538` | 运行时只接受 `RegisteredDevelopmentRunner` |
| `crates/evo-engine/src/optimization.rs:2689` | `parent_bundle_digest` 取 `profile.parent_digest` |
| `crates/evo-engine/src/optimization.rs:174`～`:212` | 选优：候选总分须严格高于父包，且父包通过的题候选也要通过 |
| `crates/evo-engine/src/development.rs:2753`、`:2833`、`:2839`、`:3106`～`:3140` | 参考评测器的三处认领检查（已有回执、预留前、派发前） |
| `crates/evo-engine/src/development_projection.rs:1536`～`:1564` | 配置评测器的派发事务，不查认领 |
| `crates/evo-engine/src/dispatch.rs:1073`～`:1084` | 管理取消受理后释放本作业仍为 `reserved` 的行 |
| `crates/evo-engine/src/dispatch.rs:1405`～`:1415`、`crates/evo-core/src/capacity.rs:166` | 唯一管理派发槽及不受它限制的操作 |
| `crates/evo-storage/src/budget.rs:4213`、`:6001` | 分组的计费范围查询；可写账本的角色 |
| `crates/evo-engine/src/development_projection.rs:350` | `ConfigControl::decode`，含三 actor 互异检查 |
| `crates/evo-engine/src/development_projection.rs:788` | 空正文一律拒绝 |
| `crates/evo-engine/src/development_projection.rs:862` | `execute_frozen` |
| `crates/evo-engine/src/development_projection.rs:1876` | 公开的 `with_clock` 构造器 |
| `crates/evo-engine/src/compiler.rs:73`、`:555` | 同 id 记录内容不同即 `compiled bundle identity reused` |
| `crates/evo-engine/src/dispatch.rs:5666`、`:6148` | 账本调用集合与作业登记集合不等即无账目 |
| `crates/evo-storage/src/lib.rs:8847` | uid 检查 |
| `apps/rsia/src/main.rs:220`、`:298` | 默认 tokio 运行时；优化运行时传 `None` |

## 4. 改动函数（`changes.patch`，产品部分新增约 270 行）

| 文件 / 函数 | 改什么 |
|---|---|
| `optimization.rs`：`ManagementConfigProjectionBackends`、`with_config_projection`、`with_backend` | 运行时可接配置评测器 |
| `optimization.rs`：`resolve_inputs` | 空根时编译并落库零技能包，用其摘要作父包。**不可合入的写法**：这是作业日志之外的写入，只用于让探路走通 |
| `optimization.rs`：合并编译之后、`EditCompiled` 之前 | 候选正文为空即以 `edit_compile_failed` 结束 |
| `development.rs`：`ManagementControl`、`management_control_in_session` | 按记录类型解码控制 |
| `development_projection.rs`：`management_control_in_session`、`management_control` | 配置控制的同一视图 |
| `formal_authority.rs`：`parent_is_empty_root` | 新增只读判断 |
| `development_projection.rs`：`is_zero_skill_baseline`、`load_bundles` | 只对父包侧的零技能基线放行空正文 |
| `development_projection.rs`：`execute_frozen` | 零技能父包侧输出 `null` |
| `development_projection.rs`：`execute_side`、`for_management`、`verify_management_budget_call`；`development.rs`：`verify_management_budget_call` | 开发调用记入作业账并可复核（`record_call` / 非 `reserved` 时 `require_call`）。参考评测器的三处认领检查未纳入，见 2.9 |

新增测试 `crates/evo-engine/tests/zero_skill_parent_p08.rs`：13 项加 1 项只由被杀子进程使用的 `#[ignore]` 项。`repro.patch` 为只用基线公开接口的改前复现。`steps/predispatch-cancel.patch`（不属于 `changes.patch`）另加一个回调点、一处取证打印和一项测试。

## 5. 与规范写法对照

| 条款 | 一致与否 | 实测 | 建议 |
|---|---|---|---|
| plan2:D-97 第 1 项 ① | 一致 | 断点存在 | 零技能凭证在根授权登记时一次写入，步骤内只读 |
| plan2:D-97 第 1 项 ② | 一致 | 断点存在 | 写明基线判据 |
| plan2:D-97 第 1 项 ③ | 结果一致，实现不同 | 断点存在；本补丁不执行目标 | 仅配置投影评测器允许“不执行、记 0” |
| plan2:D-97 第 1 项（断点清单） | 不一致 | 另有第 ④ 处 | 补列 |
| plan2:D-97 第 2 项（按类型选评测器） | 部分一致 | 控制按记录类型解码；评测器仍由进程接线时选定 | 装配项中实现按类型构造 |
| plan2:D-97 第 2 项（`identity_only` 不得用于选择） | 部分一致 | 恒得不出候选，但没有显式拒绝 | 保留并实现 |
| plan2:D-112 第 4 项（三 actor 互异） | 一致 | 通过 | 无 |

## 6. 回填建议

以下凡改动已写明规则的，均为**裁定（待规范窗口写回并经审定，审定前现状不变）**。

- **撤权水位与包记录**（影响所有包）：一期登记为已知限制，不改；经 `serve` 不可达（不装配优化运行时）；`formal_local_host` 暂存候选时也写包记录，是否受影响未测。二期改为：候选的包记录每个候选一份，id 除包摘要外再带候选身份，写入一次、清除后不再重写，已存在时须逐字节相等；父包按它自己记录的水位做历史读取；零技能包记录不属于任何候选，id 不变，在根授权登记时写入一次，步骤内只读。本补丁在 `resolve_inputs` 里编译落库是日志外写入，**不可合入**。
- **第 ④ 处**：开发执行调用记入作业账（本补丁已做）。plan2:D-97 第 1 项补列。
- **认领检查**：须与参考评测器一致的三处——已有回执时、预留前、派发前；派发前核对失败的，在同一事务内释放未派发的预留，并返回带类型的拒绝而不是 `Internal`。**二期必须补、须与装箱同做**（本补丁未含）。
- **不执行、记 0 分**：只适用于配置投影评测器。模型投影评测器对零技能父包必须真实执行，否则得分差虚增，“父包通过的题候选也要通过”恒成立。
- **零技能基线判据**：同档案、同根、同安全基线且技能全空，不单独登记；将来的开发态根类型须有同一判据。残余见 2.6。
- **`identity_only`**：照规范在预留前显式拒绝、零模型调用，随装配任务做，付费夹具改用配置评测器。本补丁未做。
- **候选正文为空**：在合并编译之后、`EditCompiled` 之前以 `edit_compile_failed` 结束（本补丁已做）。
- **线程栈**：装配前须把深层 future 装箱并加默认栈回归，不能只靠环境变量。本补丁未做。
- **uid 0**：不放宽检查；在预留前以 `optimization_backend_unconfigured` 阻塞。本补丁未做。
- plan2:D-103 第 1 项：探路记录登记非 root uid 与 debug 栈两项前置。
- **外来账本行**（2.13）：裁定（待规范窗口写回并经审定，审定前现状不变）：不加强制置终态的操作；作业分组的预留只接受带作业认领的入口；登记集合是账本集合的子集且全部行已关闭时以 `blocked` 结束并逐行列出外来行；登记的行在账本中缺失时也以 `blocked` 结束，另用一个错误码，并停止该根预算。须与上面的认领检查同批做。

## 7. 未覆盖与限制；预置数据

预置（都不在本任务探查的检查之内）：

1. host、provider、冻结 profile、空根授权：用现有测试夹具登记，其中宿主 uid、工作区、端点均为占位值。
2. 轨迹与来源选择：以 Host 身份经库函数写入；撤权用的无关 run 同样写入。
3. 撤权水位行：夹具手工推进到 1（缺行行为由另一项探路负责）；第二步的水位 2 由真实 `source.revoke` 作业产生。
4. 编辑模板、改进器补丁：直接写对象，未经生产登记操作。
5. 根预算、开发控制：经库函数登记。`development.control.register` 这一管理操作在基线上没有接线，本次未经它。
6. 直接调用评测器的反例：手工写入所需的 `DevelopmentRequestPrepared` 事实。
7. 取消与撤销的插入点：评测器时钟回调里调用第二个 `ManagementDispatcher`。
8. 进程被杀：子进程跑作业，父进程在看到开发预留后持有 SQLite 写锁、确认仍为 `reserved`、再杀子进程。
9. 作业外预留：经公开库函数写一行，摘要与租约为测试值。

未覆盖：真实模型；`rsia serve` 装配；已批准发布作父包；派发之后被杀（`dispatched` / `uncertain`）与调用自身的租约过期；取消已提交而释放尚未执行的间隙、工作线程停止落在预留与派发之间；外来行对派发槽、备份的影响；阶段预算计划绑定；macOS；多线程运行时的栈需求；撤权之后对已产出候选的复核。

## 8. 登记增量清单

无。未改 `Cargo.toml`、`Cargo.lock`、管理操作表、迁移或任何登记 JSON。新增测试目标若要进入 CI，须由集成窗口决定线程栈与非 root 运行。
