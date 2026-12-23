# plan2:P0-8 探路：候选生成的输出契约

基线 `df5fc783d9df03d0ef5385b7b27ff0e0de2e5af6`。条款范围：plan2:D-97 第 4 项、plan2:D-103 第 1 项 (b)、plan2:H2-13、plan2:A3-09、plan2:RV-36。全部用回环夹具，零付费，没有访问任何模型 API。

标“裁定（待写回）”的条目含义一律是：裁定（待规范窗口写回并经审定，审定前现状不变）。本补丁只实现了第五段的现稿，没有实现任何裁定的改动。

## 1. 结论

| 探路点 | 结论 | 依据 | 证据 |
|---|---|---|---|
| 1 改前形状 | 已查清 | 请求恰为 4 段；解析目标是裸数组 `Vec<EditSuggestion>` | `evidence/resume.txt` |
| 2 第五段、摘要进 StageFact | 通 | 5 段；经 `input_digest` 与载荷摘要进入 `RequestPrepared` 事实 | `evidence/cases.txt`（`PARTS`） |
| 3a 合规输出得到 ≥1 条 | 通（仅限空父技能） | 两批分写不同字段、各在偏移 0 插入，解析各 1 条并编译通过 | `cases.txt`（`compliant`） |
| 3b 缺字段、非 JSON | 通 | `suggestion_shape_invalid`，只派发 1 次，费用结算 | 同上 |
| 3c 单条文本字段超长 | 不通 | `step_error_invalid` 或 `edit_compile_failed`，没有一种是 `suggestion_shape_invalid` | 同上 |
| 3d 费用照常结算 | 通 | 模型调用全部 `Finalized`、金额等于夹具报价；同一请求重放不再派发 | 同上 |
| 3e 作业对象体不含原文 | 通 | 原文标记 0 次 | 同上 |
| 3f 输出摘要可从作业对象体取得 | 通（经引用） | 对象体本身没有摘要与字节数字段；`calls[].call_id` 指向账本行，账本行带输出摘要；通过端口层的回答，阶段事实另存摘要与原文 | 同上（`output_digest_in_*`） |
| 4 常见模型偏差 | 已查清 | 见 2.3 | 同上 |
| 5 现有测试 | 通 | 35 个相关目标与库测试（248 条）通过；库测试与 8 个目标在 root 下失败、非 root 下通过 | `regression.txt`、`regression-nonroot.txt` |
| 6 升级前写下的 4 段事实在 5 段代码下恢复 | 不通 | 未结束的步骤一律 `step_error_conflict`；已结束的步骤照常返回 | `resume.txt` |
| 7 语言模型能否按现结构表达编辑 | 不通 | 要求字节偏移与区间 SHA-256；错位的插入会静默编译通过 | `evidence/edits.txt` |

## 2. 实测过程

### 2.1 做法

- 产品改动：`crates/evo-engine/src/optimization.rs` 增常量 `OUTPUT_CONTRACT_V1`（2061 字节，SHA-256 `34f8a863…2409e3`），在候选生成请求末尾加第五段。解析器、终态映射、验收条件没有改。
- 回答用例（`cases.txt`）：`tests/support/output_contract_probe.rs`，走 `optimization.step` 管理作业、`PersistentModelBroker` 与回环传输。
- 编辑用例（`edits.txt`）：`tests/support/output_contract_edits.rs`，走库接口与软件夹具，可换成非空父技能；没有账本，报告的是派发次数。
- 跨版本恢复（`resume.txt`）：`repro.patch`（只含测试）。一个构建在五个时间点中断并留下数据库，另一个构建打开同一数据库重跑同一请求。
- 复现：`run.sh <仓库根> [证据目录] [all|core|regression]`。

### 2.2 改前与改后

改前请求的段（角色:标签）：`system:generation-strategy`、`evidence:<批 id>`、`user:parent-skill`、`system:fixed-controls`。改后末尾多 `system:output-contract`。送到供应方的只有角色与内容，标签不发出（`model_protocol.rs:155-182`）。

`EditSuggestion` 的解析结构（全部拒绝多余字段），终态码为现行代码：

| 字段 | 类型 | 必填 | 约束 | 违反时的现行终态码 |
|---|---|---|---|---|
| `id` | 字符串 | 是 | 1～128 字节，字母、数字及 `-` `_` `.` `:`；批内与批间唯一 | `step_error_invalid` |
| `hypothesis` | 字符串 | 是 | 去空白后非空，≤4096 字节，无 NUL | `step_error_invalid` |
| `batch_ids` | 字符串数组 | 是 | 非空，取本次请求的批 id | `step_error_invalid` |
| `support` | `{id,digest}` 数组 | 是 | 非空，取自本批 `source_closure` | `step_error_forbidden` |
| `counterexamples` | 同上 | 是 | 可空，取自本批 | `step_error_forbidden` |
| `dependencies` | 同上 | 是 | 包含前两者全部引用 | `step_error_invalid` / `forbidden` |
| `edit.field` | 枚举 | 是 | `content`、`applicability`、`counterexample` | `suggestion_shape_invalid` |
| `edit.start`、`edit.end` | 非负整数 | 是 | UTF-8 字节偏移，落在字符边界 | `edit_compile_failed` |
| `edit.expected_text_digest` | 字符串 | 是 | 区间的小写 SHA-256 | `edit_compile_failed` |
| `edit.exact_anchor` | `null` 或 `{text}` | 否 | 文本在字段内唯一并包住区间 | `edit_compile_failed` |
| `edit.operation` | `insert`/`replace` 带 `text`，或 `delete` | 是 | `replace`、`delete` 区间非空；同字段两个同位置插入互斥 | `edit_compile_failed` |

类型错误（非整数、未知枚举值等）使整个回答解析失败。编译时还检查：选中编辑的插入加删除合计 ≤4096 字节；编辑后 `content` ≤16384 字节、另两字段各 ≤4096 字节。未在 2.3、2.4 出现的取值按源码推断。

每批条数上限为 8 除以批数（单批实测写 8，两批写 4）。配置项 `max_suggestions` 设 4 或 1 不改变这一行。

### 2.3 各种回答的结果（空父技能，管理作业）

| 用例 | 终态码 | 传输次数 |
|---|---|---|
| 合规；省略 `exact_anchor` 键 | 进入开发评测（本夹具结果 `keep_incumbent_not_improved`） | 2 |
| `[]` | `no_edit_suggestions`（作业 `succeeded`） | 2 |
| 缺 `batch_ids`；非 JSON | `suggestion_shape_invalid` | 1 |
| 代码围栏；数组前后有说明；外层对象 | `suggestion_shape_invalid` | 1 |
| 建议对象或 `edit` 内多一个字段 | `suggestion_shape_invalid` | 1 |
| `delete` 操作对象内多一个字段 | 解析接受；随后 `edit_compile_failed`，原因是空字段上区间为空，未走到摘要校验 | 2 |
| 空字段上的 `replace`（给了错摘要） | `edit_compile_failed`，同样止于空区间规则 | 2 |
| 单批 5 条（两批请求） | `suggestion_shape_invalid` | 1 |
| 每批 4 条、未放行排序 | `suggestion_pool_unranked` | 2 |
| `hypothesis` 4097 字节；`id` 129 字节；`dependencies` 漏引用 | `step_error_invalid` | 1 |
| `support` 为空 | `step_error_forbidden` | 1 |
| 两批用了同一个 `id` | `step_error_invalid` | 2 |
| 两批都往 `content` 偏移 0 插入 | `edit_compile_failed` | 2 |
| 编辑文字 5000 字节 | `edit_compile_failed` | 2 |
| 整个回答超过 256 KiB；全空白 | `model_rejected_provider_rejected`（已计费） | 1 |

除 `[]` 外，非合规结局的作业状态都是 `blocked`，`error_code` 等于终态码。

### 2.4 非空、含中文的父技能（库接口，单批）

字段内容 12 个汉字、36 字节（另一例 10 个汉字、30 字节）。

| 用例 | 终态 | 编译后的 `content` |
|---|---|---|
| `replace` 区间 0～15，摘要格式合法但错 | `edit_compile_failed` | 无 |
| 10 字内容，用字符数 10 当字节偏移追加 | `edit_compile_failed`（落在字符中间） | 无 |
| 12 字内容，用字符数 12 当字节偏移追加 | 成为候选 | `先核对输【追加】入再执行保存结果` |
| 偏移数错但落在边界（3）的插入 | 成为候选 | `先【插入】核对输入再执行保存结果` |
| 同一引用 id 带两个摘要 | `step_error_conflict` | 无 |
| 排序阶段回答非 JSON | `step_error_invalid`，派发 3 次 | 无 |

插入的摘要是空串常量、不绑定位置，所以偏移错而落在边界上时没有任何检查会发现。

### 2.5 恢复

| 旧版本中断处 | 旧版本自己恢复 | 加第五段后恢复 |
|---|---|---|
| 请求事实已写、未派发 | 正常完成 | `step_error_conflict` |
| 已派发、回答丢失 | `uncertain` / `model_dispatch_unrecorded` | `rejected` / `step_error_conflict` |
| 第一批回答已落盘 | 正常完成，不重复派发 | `step_error_conflict`，已付费回答作废 |
| 第一批完成、第二批之前 | 正常完成 | `step_error_conflict` |
| 步骤已结束 | 返回原结果 | 返回原结果 |

原因：恢复时先按同一工件 id 重写 `RequestPrepared`，载荷多一段，与旧事实冲突，早于读取已保存的回答。

## 3. 源码证据（基线行号）

| 位置 | 内容 |
|---|---|
| `crates/evo-engine/src/optimization.rs:3095` | 每批上限 `MAX_SUGGESTIONS / 批数` |
| `crates/evo-engine/src/optimization.rs:3105-3137` | 四段请求与控制行 |
| `crates/evo-engine/src/optimization.rs:3138-3146` | 派发前写 `RequestPrepared` |
| `crates/evo-engine/src/optimization.rs:3157-3161` | 解析不出数组时返回 `SuggestionShapeInvalid` |
| `crates/evo-engine/src/optimization.rs:423-437` | 解析、条数检查、建议池检查（其错误走错误分支） |
| `crates/evo-engine/src/optimization.rs:2679, 3592` | 配置的 `max_suggestions` 被每批上限覆盖 |
| `crates/evo-engine/src/optimization.rs:4235, 4868` | 阶段事实保存回答；其余错误记 `step_error_*` |
| `crates/evo-engine/src/optimization.rs:3755, 3809` | 排序请求控制行与回答解析 |
| `crates/evo-core/src/optimization.rs:10-13, 392, 566-625, 703-750` | 上限常量、`EditSuggestion`、建议池检查、请求构造（单段 ≤128 KiB，不限段数） |
| `crates/evo-core/src/skill_edit.rs:565, 571, 578, 678-679` | 空区间规则、摘要比对、同位置与贴边冲突 |
| `crates/evo-core/src/contract.rs:212-222` | 编辑后字段上限 |
| `crates/evo-core/src/model_protocol.rs:155-182` | 生产投影只发角色与内容；金样见 `crates/evo-core/tests/model_protocol_projection_v1.rs` |
| `crates/evo-engine/src/formal_authority.rs:4572` | 生产传输调用上述投影 |
| `apps/rsia/src/main.rs:294-302` | serve 以 `None` 构造优化运行时；产品代码没有 `ManagementOptimizationRuntime::new` 调用方 |
| `crates/evo-engine/tests/support/trusted_compiler_inputs.rs:142`、`tests/management_cancellation_v43.rs:1051` | 管理夹具的父技能是空技能 |

## 4. 裁定与须改处

| 项 | 内容 | 状态 |
|---|---|---|
| 超长与不合契约的归类 | 凭单次请求与该次回答即可判定的（JSON、键、类型、条数、id 字符与长度与批内重复、`hypothesis`、`batch_ids`、`support` 为空、依赖漏引用、引用格式、同 id 两摘要、引用不在本批、单条编辑自身不成立）一律 `suggestion_shape_invalid`，在该批解析时结束；须看另一批或选中结果的留在 `edit_compile_failed`；授权、来源、预算、存储留在 `step_error_*`。不变量：模型回答内容不得使作业落入 `step_error_*`。整体空白或超 256 KiB 维持端口层的码 | 裁定（待写回）。在建议池检查的调用处（`optimization.rs:437`）逐项映射，不按错误种类一并处理；排序阶段的现行行为也违反该不变量 |
| 作业对象体 | 不加字段；原文 0 次保留；摘要经已有的阶段与调用引用取得 | 裁定（待写回）。否决加字段：同一事实的第二份副本、一个作业至多 3 次派发指代不明、属存储合同变更 |
| 跨版本恢复 | 升级前排空管理作业（plan2:D-82 第 1 项、plan2:LC-07）；不沿用已写下的请求（回答须按产生它的合同解释） | 裁定（待写回）。本次 4 段改 5 段没有生产存量（serve 未装配运行时）；次序约束：定稿契约不得晚于运行时装配合入 |
| 编辑定位 | 模型侧改用新的严格结构，按原文定位（在该字段内恰好出现一次，不归一、不取第一个），引擎在解析时转换成现行 v1 `SkillTextEdit`；v1 结构与编译器不改；仍拒绝多余字段且检查更早。备选：引擎预切段并列出偏移与摘要供照抄 | 裁定（待写回）。否决：只附字段长度；忽略模型偏移；按模型偏移由引擎算摘要 |
| plan2:A3-09 | 到达 `EditCompiled` 且有已应用的编辑才算通过；空父技能与含多字节字符的非空父技能各验一次，后者至少 1 条靠原文定位；按“完成候选生成派发而未到达 `EditCompiled`”的作业计数，不论终态码 | 裁定（待写回） |
| 条数上限配置 | 每批上限取 min(配置, 8/批数) | 裁定（待写回）。现状：单批请求写 8，而不排序时只能用 4 |
| 契约现稿 | 不得照此合入，编辑定位裁定落实后整体重写 | 裁定 |
| 排序阶段 | 补上同类契约之前须保持不可达 | 裁定 |

契约现稿的问题（逐句）：

1. “N is max_suggestions in the part fixed-controls”“in the part parent-skill”：按标签指代，标签不发给模型。应让文字自明地指代内容。
2. “from A-Z a-z 0-9 - _ . : ; unique”：会被读成允许分号。
3. “unique”：没有写范围（批内与批间）。
4. “To append to a field, use insert with start and end equal to the byte length”：请求不给字节长度，照做会失败或插错位置；唯一恒安全的是偏移 0。
5. “Removed plus inserted bytes of all edits together must not exceed 4096”：实际约束的是选中集合。
6. “Edits must not overlap each other”：没说同位置的两条插入互斥、插入贴着替换区间边缘也冲突。空父技能上每个字段至多一条编辑。
7. 没有写编辑后字段上限。

落实时须改的函数（均未实现、未实测；行数是按源码估的量级）：

| 位置 | 改什么 | 量级 |
|---|---|---|
| `suggestion_outcome`（`crates/evo-engine/src/optimization.rs:376-445`） | 建议池检查的错误按裁定逐项映射为 `suggestion_shape_invalid` | 数十行 |
| 同上，配合 `validate_edit`（`crates/evo-core/src/skill_edit.rs:547`） | 单条编辑在解析时预检 | 数十行 |
| `suggestion_outcome` 与 `crates/evo-core/src/optimization.rs` 的建议类型 | 新增模型侧严格结构及到 v1 的转换 | 百行上下 |
| `run_optimization_step_inner`（`optimization.rs:3095`） | 每批上限取 min | 个位数行 |
| `OUTPUT_CONTRACT_V1` | 整体重写 | 数十行 |
| `run_optimization_step_inner` 的排序请求（`optimization.rs:3755` 附近） | 放行排序前补契约 | 数十行 |

本探路已做的改动：上述常量与第五段的追加，约 30 行。

插入另有一种定位方式：指明“字段开头”或“字段结尾”，不需要原文。空字段没有可匹配的原文，只能用这种方式；空父技能上每个字段仍至多一条编辑。这一点须随编辑定位的裁定一起写明。

## 5. 与规范写法不一致之处

| 条款 | 一致性 | 实测 | 建议 |
|---|---|---|---|
| plan2:D-97 第 4 项与 plan2:RV-36 的终态码 | 规范内部不一致 | 实测与 RV 行一致 | 订正前者 |
| plan2:D-97 第 4 项，现行段数 | 一致 | 4 段 | 无 |
| plan2:H2-13 (1) 的段数措辞 | 不一致 | 5 段输入，System 角色 3 段 | 订正措辞 |
| plan2:H2-13 (3) 超长一项 | 不一致 | 见 2.3 | 按裁定改解析归类，验收口径不变 |
| 解析失败时作业对象体记摘要与字节数 | 不一致 | 只经引用可达 | 按裁定订正文字 |
| plan2:A3-09 与 plan2:D-97 第 4 项的“连续 3 个作业”计数写法 | 不一致 | 一处按终态码计，一处按未得到通过解析的结果计 | 按裁定统一 |
| plan2:D-97 第 4 项：契约按段标签指代内容 | 与生产投影不符 | 标签不发出 | 文字自明地指代 |
| plan2:D-97 第 4 项：`max_suggestions` 配置 | 缺陷 | 配置不进入请求 | 按裁定取 min |
| plan2:D-82 第 1 项、plan2:LC-07：升级时未结束步骤 | 未见规定 | 以冲突结束 | 按裁定要求排空 |

## 6. 回填建议

- plan2:D-97 第 4 项：终态码、超长与不合契约的归类、不变量、作业对象体、编辑定位结构、条数上限。
- plan2:H2-13：段数措辞；第 (3) 项口径保留。
- plan2:A3-09：通过与计数口径按第 4 节。
- plan2:D-82 第 1 项、plan2:LC-07：升级前排空管理作业。

## 7. 未覆盖与限制

- 没有真实模型调用，plan2:A3-09 未实测；“模型能否照做”没有任何证据。
- 管理作业的全部用例都建立在空父技能上：合规一例只证明偏移 0 插入、两批分写不同字段可行，不能推及在已有正文上追加或改写。非空父技能只在库接口、单批、软件夹具下测过。
- 库测试与 8 个目标在 root 下的失败归因于 UID 要求，依据是失败信息与非 root 重跑通过；**基线没有做 root 下的对照运行**。
- 原文保留在事实与账本里，没有测撤权后的清除。
- 只运行了 `evo-engine` 中驱动优化步骤的 35 个目标与库测试（`targets.txt`）；其余目标与其他 crate 未运行。
- 第 4 节所列改动全部未实现、未实测。
- 预置数据：可信轨迹与来源选择、编译器输入、撤权水位、编辑模板与改进补丁、根预算授权、开发控制记录（与现有 `management_cancellation_v43`、`optimization` 测试相同）。编辑用例另外：经现有测试适配器换入非空父技能；把一条轨迹标为不完整以得到单批。来源与授权检查照常执行。开发评测用夹具运行器，只影响编译之后的选择结果。

## 8. 登记增量清单

无。按裁定不给作业对象加字段。新的模型侧结构若需要机器可读定义入库，由集成窗口处理。
