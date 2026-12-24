# P0-8 探路：开发态进化链（dev-lineage）

基线 `df5fc783d9df03d0ef5385b7b27ff0e0de2e5af6`。所有结论都是在“基线＋前置补丁（`prereq-zero-skill-parent.patch`，零技能父包任务的产物）”上、用回环夹具实测的；没有调用任何模型 API。本文里的行号以基线为准。

文中“裁定（待规范窗口写回并经审定，审定前现状不变）”的各项尚未生效；本任务的原型与证据早于部分裁定，不一致处逐条写明。

术语：**包凭证**指 `formal-bundle-<摘要>`（编译结果及其原件）；**候选记录**指 `CurrentReleaseCandidateRecord`。两者不是一回事。

## 1. 结论表

`evidence/` 是 `run.sh` 从干净基线整跑一次的原始输出，与四份补丁同版。`09-readback-regression.txt` 的预期退出码就是 101（见 2.6），其余均为 0。

| 点 | 结论 | 一句依据 | 证据 |
| --- | --- | --- | --- |
| (b) 无宿主登记时解析开发态配置 | 通（须改代码） | 开发态独立 schema 名与类型可解析；两侧读取器在反序列化时互拒 | `01-before.txt`、`03-separation.txt` |
| (c) 开发候选作父包的第二代 | 部分通 | 跑通，父包 0／1000000、候选 1000000／1000000；依赖父包侧按历史读取（裁定，待规范窗口写回并经审定，审定前现状不变）；“仅限 `persistent_dev` 实例”在引擎里无法核对 | `04-generations.txt`、`05-parent-read.txt` |
| (d) `compiler` 服务端派生 | 部分通 | 10 个字段与手工构造逐字段相等；但开发控制与编辑模板不提供任何字段，另需服务端水位和两条取值规则 | `02-derive.txt` |
| (e) 编辑模板按代登记 | 通 | 跨代复用以 `edit_compile_failed` 结束（已付 2 次调用），按代登记后通过 | `04-generations.txt` |
| (i) 连续两轮 | 通 | 第二轮父包摘要等于第一轮启用候选的摘要，两轮都到终态 | `04-generations.txt` |
| 撤权后能否从零技能父包再走一步 | 通（独立补丁） | 零技能凭证只写一次、之后按历史读取后，撤权后能从零技能父包再走一步；见 2.6 的限定 | `06-revocation.txt`（改前）、`08-readback.txt`（改后） |

## 2. 实测过程

预置数据见第 7 节。二期入口（启用命令、`rsia evolve`、开发实例种类）不存在，用原型函数代替；原型在 `formal_authority/dev.rs`。原型里有四个测试开关（`SPIKE_*`），只用于在同一份构建里跑出改前与改后两侧。

### 2.1 改前（`repro.patch`，只含测试）

- 不登记宿主时 `FormalRegistry::freeze_profile` 返回 `Forbidden`。
- 正式夹具跑完第一轮后，以候选摘要作父包再提交一步：`failed`／`not_found`，0 次模型调用；没有 `formal_parent-<候选摘要>` 记录。

### 2.2 (b) 类型级分离

新 schema 名：`rsia.dev_compiler_profile.v1`、`rsia.dev_empty_root.v1`、`rsia.dev_profile_selection.v1`、`rsia.dev_parent_selection.v1`。每个类型在反序列化时要求 schema 名精确相等；同时给正式的 `EmptyRootAuthorization`、`ProfileSelection`、`ParentSelection` 加了同样的检查。

- 正式读取器拒收开发态体（含“正式形状＋开发 schema 名”），开发读取器拒收正式体（含“开发形状＋正式 schema 名”）。
- 把一侧的记录换到另一侧的 id 下：内容见证不符，拒收。
- 同一命名空间有正式宿主登记：派生与登记都返回 `dev_channel_forbidden_formal_instance`。

限定：包凭证的读取器两条通道共用（新增变体 `rsia.dev_authenticated_bundle.v1`），类型级分离做在配置、根、选择记录上。

### 2.3 (d) 派生

原型 `derive_compiler_input(profile_id, 父包摘要)`。字段表：

| 字段 | 来源 | 由（profile_id、父包、控制、模板）唯一确定 |
| --- | --- | --- |
| `profile.id` | 入参 | 是 |
| `profile.evolution_enabled` | 常量 `true`（不为 `true` 时解析拒收） | 是（没有存储记录表达它） |
| `profile.parent_digest` | 入参 | 是 |
| `profile.baseline_digest` | 档案选择记录 → 档案登记，按内容计算 | 是 |
| `search_parent` | 父记录的技能 | **需规则**：探索场景下它可以不同于父包 |
| `baseline`、`baseline_strategy`、`capabilities`、`environment_digest`、`purpose` | 档案登记 | 是 |
| `search_parent_strategy` | 父记录的策略 | **需规则**：解析同时接受父策略与默认策略 |
| `expected_parent_strategy_digest` | `optimization.step` 下必须为空 | 是（派发器与服务端自己构造的值比较） |
| `revoke_watermark` | 服务端当前水位 | **否**：是服务端状态 |

控制与模板不提供任何字段，只能用来核对环境摘要。正式通道没有“档案 → 空根”的索引（一个档案可有多个空根），零技能父摘要有歧义；开发原型把它存在开发档案选择记录里。

裁定（待规范窗口写回并经审定，审定前现状不变）：派生在受理 `optimization.step` 的同一写事务内做一次并冻结进作业私有输入；来源是档案登记、一个明确的父引用和该事务读到的水位，开发控制与编辑模板只做一致性核对；`search_parent` 与 `search_parent_strategy` 取父记录的值。

固定向量（完整值见 `02-derive.txt`）。**这四个摘要基于原型类型，只说明原型内派生是确定的，不得直接当规范向量**：

| 向量 | parent_digest（前 16 位） | 水位 | compiler 摘要（前 16 位） |
| --- | --- | --- | --- |
| 正式夹具空根 | `e053610b602aa164` | 1 | `3aeae8dd8df7a4fc` |
| 开发零技能 | `041ac53a18cf8b0c` | 1 | `c2db7b23456ff794` |
| 开发候选 | `3ed729ec4c9d308a` | 1 | `02cbed17afc9f0cb` |
| 开发候选，水位前进 | 同上 | 2 | `960a52c8866f3b80` |

### 2.4 (c)(e)(i) 多代

- 第一轮：零技能父包 → 候选 → 写候选记录 → 启用。
- 第二轮沿用第一轮模板：`blocked`／`edit_compile_failed`，内部原因 `edit_scope_mismatch:input_digest`。
- 按代登记模板后：成功；做的是一次**替换**。第三轮做一次**删除**（`keep_incumbent_not_improved`）。偏移与区间摘要由测试脚本算出——夹具不是真实模型，这只证明引擎侧在非空父包上支持替换与删除。
- 反例：父包不是当前启用的那个、通道已停用 → `conflict`，0 次调用；未被选中的候选写不出候选记录。
- 控制范围：沿用第一轮控制（只列第一轮来源）配新一轮来源选择可以成功；只列新来源的控制 → `blocked_partial_commit`（已付费）。控制的 `source_ids` 必须覆盖血缘来源。这一步现在要付过费才发现；裁定（待规范窗口写回并经审定，审定前现状不变）改为由服务端在受理时派生本步的来源清单（本步来源并上父包血缘），操作者登记的控制不再带来源；血缘另设个数与代数上限。

**父包侧读法（改前／改后）**

| 场景 | 改前（父侧做当前复核） | 改后（父侧按历史读取） |
| --- | --- | --- |
| 无撤权 | 成功 | 成功 |
| 撤一条无关来源（经 `source.revoke` 管理作业） | `blocked_partial_commit`，已付 2 次调用；内部错误 `compiled bundle record identity mismatch` | 成功 |

两点必须写进实现：
1. 先对**父候选记录**做撤权判定，再读父包凭证。父包凭证本身不连任何 run。
2. 现成的 `read_current_parent_bundle_in_session` 会拿传入水位与记录水位比较，必须传**父包记录自己的水位**，传请求的当前水位照样失败。

完全没有撤权时，启用与停用前后对上一代包凭证做当前复核，绑定摘要三次相同（水位 1、档案指针为空、闭包 4 个节点）。原型的启用不写档案指针、不动水位、不给旧闭包对象加边；二期实现若做了其中任一项，这条结论不再成立。

评测器的父包摘要在原型里取启用记录里的包摘要（在开发通道里它与 `profile.parent_digest` 相等）。

**水位与 `compiled bundle identity reused`**：水位不变时连续三轮没有碰到。水位前进后，开发候选作父包碰到的是上面的 `identity mismatch`；零技能包在新水位重编译仍报 `identity reused`（直接调用实证）。

### 2.5 候选记录与撤权

无正式宿主登记时，`stage_current_bundle_in_session` 原样走不通，逐层为：

| 改到哪一层 | 结果 |
| --- | --- |
| 原样 | `NotFound`：`resolve_current_bundle_in_session` 读 `formal-profile-<id>` |
| 解析加开发分支 | `Conflict`：`stored authority schema is unreadable; quarantine`（两个主体检查按正式档案读宿主登记 id） |
| 开发档案不走这两个主体检查 | 写出候选记录，`sources` 为本轮两个 run |

**开发分支因此少做了哪些核对**（正式路径在存在主体集合时做）：调用者角色为 Worker 且等于提案人；运维凭证的角色、命名空间、actor、宿主摘要、主体绑定摘要、操作名 `stage`、请求摘要、对端 uid、权威 uid；评分进程主体；以及写一条运维动作见证。原型仍保留：调用角色 Worker/Admin、提案人等于调用者、来源与水位校验。

裁定（待规范窗口写回并经审定，审定前现状不变）：开发态候选只由服务端在 `TerminalCandidate` 的同一写事务内暂存，不作为操作对外开放；核对调用者为 Worker 且等于提案人、提案人等于该作业开发控制登记的提案人、包摘要等于该作业所选、来源与水位、实例条件（见第 5 节）；写审计和作业到候选的依赖。对端 uid、运维凭证、评分进程主体可以省，但要如实标注：这条记录只证明归因，不证明主体隔离。不在开发根另登记一份 actor。原型没有做到其中的同事务、与控制/作业的核对。

撤掉候选来源（经管理作业）后，从**候选记录**出发的统一判定（`ensure_dependencies_live`）判为已撤。就**撤权判定**而言，只靠候选记录自己的来源边就够；**明文清除**能否到达包凭证是另一回事，还要补测，未定。

**跨代**（撤只属于第一代的 run；三组原始输出见 `06-revocation.txt` 的 `revocation_reaches` 段）：

| 启用记录 → 父候选记录的边 | 子候选记录 → 父候选记录的边 | 撤什么 | 第一代 | 第二代 |
| --- | --- | --- | --- | --- |
| 无 | 无 | 第一代来源 | 已撤 | **live** |
| 无 | 有 | 第一代来源 | 已撤 | 已撤 |
| 无 | 有 | 无关来源 | live | live |
| 有 | 无 | 第一代来源 | 已撤 | 已撤 |

最后一行成立的原因：第二代候选记录连着编译绑定，绑定闭包含父授权记录，父授权又连到父候选记录。

裁定（待规范窗口写回并经审定，审定前现状不变）：传播只靠“父授权记录 → 被授权的候选记录”这一条边，不另加代际边；父授权记录一次写入、按**候选 id** 分键；启用与停用是可反复的事件，不进编译闭包。

原型与此不一致处（原型缺陷，不可照搬）：
- 父授权记录按**包摘要**分键（`dev-parent-<摘要>`）。同一正文被撤后由新来源重新得到时，授权仍指向旧候选，血缘会永久卡死。
- 启用记录兼作父授权，因而进了编译闭包；实现时要拆成两种记录。
- 候选 id 只由包摘要派生，应含作业身份。

三代链（撤第一代来源看第三代）未做：配置评测器只有三档结果（无指令、低层优先、高层优先），两次严格改进后到顶，现成夹具产不出被选中的第三代候选。

### 2.6 撤权后的回退路（`zero-skill-readback.patch`，单独成文件）

本补丁试的改法：零技能凭证一次写入，之后步骤内只读、按历史读取，不重存、不比较水位。

改前：撤掉当前启用候选的来源后，通道仍指向它，新步骤准入被拒；改用零技能父包（全新来源与控制）则 `failed`／`conflict`、0 次调用，原因是零技能包凭证在新水位上 `identity reused`。

改后：

| 场景 | 选用函数结果 | 以零技能包为父的 `optimization.step` | 父包得分 |
| --- | --- | --- | --- |
| 撤当前启用候选的来源 | 零技能基线 | 成功 | 0 |
| 撤一条无关来源 | 当前启用候选 | 成功 | 0 |
| 撤来源后，新候选正文与第一轮完全相同 | 零技能基线 | `blocked`／`step_error_conflict`，**已付 2 次调用** | — |

第三行是另一处同类问题，这个改法覆盖不到：候选包凭证的 id 只含包摘要，同样内容的候选在新水位上报 `identity reused`。

这一点还影响前置任务自带的用例 `second_step_after_revoking_an_unrelated_run_conflicts`（撤一条无关来源后用同样的建议再走一步）：加读回补丁后它从“`failed`／`conflict`”变为“`blocked`／`step_error_conflict`”，即失败点从付费前移到了**付费之后**（`09-readback-regression.txt`）；上表第三行的失败原因由加一行诊断打印的重跑给出（`10-readback-diag.txt`）。只做零技能凭证读回而不处理候选包凭证，会让这种情形多花两次调用。

裁定（待规范窗口写回并经审定，审定前现状不变），按消费方分开：
- **送达**：所引候选已撤时自动回零技能基线，不自动启用上一代。
- **付费进化**：在任何写入与预留之前拒绝；操作者显式停用后以零技能父包重来，或显式启用一个仍有效的早代候选。
- **同内容候选**：包凭证不按内容共用，改为每个候选一份（见下）。所以本读回补丁单独合入是不够的。

**包凭证与候选身份**（同为上述裁定）：
- 包凭证每个候选一份：id 为 `formal-bundle-<bundle_digest>-<SHA-256(UTF-8(candidate_id)) 十六进制前 32 位>`；已存在须逐字节相等；写入的同一事务内对编译闭包各节点和本作业来源选择的全部 run 建依赖边；清除为 `rsia.redacted.v1` 后永不重写。
- 零技能凭证 id 不变，在开发根登记时写入一次，步骤内只读；父包一侧按父记录自己的水位历史读取。
- 候选 id 为 `cand_` 加 `SHA-256(JCS({"schema":"rsia.release_candidate_id.v1","namespace","episode_id","step","bundle_digest"}))` 十六进制前 32 位；本任务的操作里 `episode_id` 取本作业的 `management-episode-…`、`step` 为 0。加 `step` 是因为探索世界的各步共用一个 episode，见探路任务 T7（a4-parent，另一个 PR）。
- 开发态包凭证另立 schema `rsia.dev_authenticated_bundle.v1`，已登记格式的字段不变；正式与开发态互相拒收对方的凭证 schema。

同批另有三条：启用候选时产出作业不是 `succeeded` 的，复用 409 `dev_channel_subject_not_pending`，排在摘要核对与撤权判定之前；已有正式宿主登记的实例带 `--dev-bootstrap-profile` 启动时，开库后、任何业务写入与监听之前核对，以退出码 2、`dev_channel_forbidden_formal_instance` 结束，除迁移外零写入；`dev_parent_revoked` 的判定排在同键重放之后、通用撤权门禁之前。另（与本任务相邻）：账本里缺登记行时，作业以 `blocked`（`ledger_call_missing`）结束并停根预算。以上均未实测。

原型的 `select_parent` 只测了选用结果，没有接 `HostService` 的 prepare；它把**所有** `Conflict` 都当成“已撤”，会吞掉闭包超限、内容见证不符等错误，**不可照搬**：只有撤权判定结果确为已撤才算不可用。表中第一行“撤权后直接以零技能父包走一步成功”是原型行为（未要求先停用）。

### 2.7 回归

前置补丁＋主补丁，全部与本版补丁同版，原始输出在 `07-regression.txt`。除第一行外都在默认测试线程栈（2 MiB）下跑。

| 目标 | 通过 |
| --- | --- |
| `zero_skill_parent_p08`（16 MiB 栈） | 13，另有 1 个子进程用例按标注忽略 |
| `optimization` | 11 |
| `management_cancellation_v43` | 12 |
| `config_precedence_development_v45` | 10 |
| `step_terminal_classes_v42` | 20 |
| `development_receipts` | 23 |
| `compiler_input_binding_v42` | 5 |
| `compiler_formal_binding_v42` | 5 |
| `compiler_preflight_atomic_v42` | 4 |
| `formal_authority_v42` | 7 |
| `formal_candidate_dependency_binding_v42` | 27 |
| `release_store` | 14 |
| 库内单元测试 | 248 |

没有失败。没有跑整个工作区的测试。

本任务的原型曾使 `config_precedence_development_v45` 在默认测试线程栈下溢出中止（只加前置补丁时通过，2.5 MiB 时通过）。原因是开发分支把若干 future 内联进了解析链；主补丁里对解析器的开发分支、开发档案装载、父包两条读取路径做 `Box::pin` 后通过。这是行为不变的改动，但说明二期实现同样要留意这条链的栈深。

## 3. 源码证据（基线）

| 事实 | 位置 |
| --- | --- |
| 父授权的枚举只含空根（`EmptyRoot`）与已批准发布（`ApprovedRelease`）两个变体 | `crates/evo-engine/src/formal_authority.rs:3482`、`:3493-3497` |
| 冻结正式档案、授权空根 | `formal_authority.rs:3598-3612`、`:3682` |
| `CompilerInputRequest` | `formal_authority.rs:3766` |
| 当前编译输入解析 | `formal_authority.rs:7924` |
| 候选记录写入时的解析与两个主体检查 | `formal_authority.rs:8312`、`:8454`、`:8510`、`:8550` |
| 写候选记录与来源边、绑定边 | `crates/evo-engine/src/release_store.rs:3069`、`:3179`、`:3224` |
| 编译绑定身份复用与记录不符的报错 | `crates/evo-engine/src/compiler.rs:73`、`:555`、`:605`、`:656` |
| 评测器对父、候选都做当前复核 | `crates/evo-engine/src/development_projection.rs:762-796` |
| 父包摘要取自 `profile.parent_digest` | `crates/evo-engine/src/optimization.rs:2689` |
| 请求里的期望父策略摘要置空 | `optimization.rs:2782` |
| `optimization.step` 请求类型 | `crates/evo-engine/src/dispatch.rs:253` |
| 作业依赖里写死 `formal-profile-<id>` | `dispatch.rs:8480` |
| 批次范围校验 | `crates/evo-core/src/skill_edit.rs:378-443` |
| 统一撤权判定 | `crates/evo-engine/src/revocation_gate.rs:146` |

`apps/`、`crates/`、`scripts/` 里没有开发自举参数，也没有任何表示“当前启用的开发候选”的事实。

## 4. 须改的函数与最小改动

原型规模（相对前置补丁）：`formal_authority.rs` +449/−109（含缩进变化）、新文件 `formal_authority/dev.rs` 约 640 行、`compiler.rs` +53/−7、`development_projection.rs` +52/−12、`optimization.rs` +14/−1、`release_store.rs` +7；读回补丁另 +49/−9。`evo-core` 不用改。

| 函数 | 改什么 | 行数量级 |
| --- | --- | --- |
| 新类型与登记（开发档案、根、两种选择记录） | 独立 schema 名，反序列化时判别 | 200 |
| `resolve_current_compiler_inputs_inner`、`replay_current_record_material`、类型化闭包登记 | 开发分支与两种开发父授权 | 250 |
| 新增启用／停用与通道记录 | 启用对象是**候选记录**；启用记录连到候选记录 | 150 |
| `ManagementOptimizationRuntime::resolve_inputs` | 新步骤准入：必须是当前启用者且未撤权（只在准入做，重放血缘时不能做，否则第三代走不通） | 10 |
| 同上，零技能包 | 凭证已存在则按历史读取 | 35 |
| `load_bundles` | 父侧：先判父候选记录，再按父记录水位读取 | 30 |
| `resolve_current_bundle_in_session`、两个主体检查 | 开发分支与开发态自己的核对项（见 2.5） | 80 |
| `TerminalCandidate` 处 | 同事务写候选记录（原型未做） | 未估 |
| `dispatch` 的作业依赖 | 开发分支不应写 `formal-profile-<id>` | 5 |
| 派生入口 | `derive_compiler_input`，并固定两条取值规则 | 50 |

## 5. 与规范写法不一致处

| 条款 | 一致／不一致 | 实测 | 建议 |
| --- | --- | --- | --- |
| plan2:D-112 第 1 项 | 一致（有限定） | 类型级分离成立；包凭证读取器两通道共用；内存里仍借用正式的内容类型 | 写明分离的层级 |
| plan2:D-112 第 2 项 | 部分不一致 | 引擎没有实例种类的概念；原型只按本命名空间查宿主登记，换命名空间启动即可绕过 | 裁定（待规范窗口写回并经审定，审定前现状不变）：判据是全实例（不分命名空间）正式宿主登记为 0，含已清除记录的原 schema；实例种类区分不了正式与开发；反向拦在首条宿主登记 |
| 包凭证身份（plan2:D-81、D-86） | 不一致 | 原型沿用按包摘要一份（`formal-bundle-<摘要>`），开发根登记时不写零技能凭证，依赖边只连闭包节点 | 裁定（待规范窗口写回并经审定，审定前现状不变）：见 2.6“包凭证与候选身份” |
| 候选 id | 不一致 | 原型为 `dev-candidate-<包摘要前 16 位>`，不含作业身份 | 裁定（待规范窗口写回并经审定，审定前现状不变）：`cand_` 前缀的作业级 id |
| 开发态凭证格式（plan2:D-112 第 1 项） | 部分一致 | 原型有独立 schema 名，但读取器两通道共用，未做互相拒收 | 裁定（待规范窗口写回并经审定，审定前现状不变）：互相拒收 |
| plan2:D-112 第 3 项 | 不一致 | 只靠（profile_id、父包、控制、模板）推不出全部字段 | 见 2.3 字段表 |
| plan2:D-98 第 4 项 | 部分不一致 | 现行包是 `ResolvedBundleV3`；还缺父侧读法、撤权判定与回退 | 按 2.4～2.6 补写 |
| plan2:LC-06c | 部分不一致 | 第 5 步要求的链路在原型里可走通；启用命令与通道记录尚不存在 | 列为任务项 |
| plan2:RV-25 | 一致 | 缺第三种父授权属实 | — |
| plan2:RV-26 | 一致 | 模板不能跨代复用属实 | — |

## 6. 回填建议

以下涉及跨代撤权、回退路、同内容候选、暂存核对、实例限制、派生的内容均为裁定（待规范窗口写回并经审定，审定前现状不变）。

- plan2:D-112 第 2 项：启用对象是候选记录；父授权记录按候选 id 一次写入并依赖它；“当前启用”只在新步骤准入时查，血缘重放不查。元实验流程里的父包另有准入条件，见探路任务 T7（a4-parent，另一个 PR）。
- plan2:D-112 第 3 项：派生改为“档案登记、父引用、当前水位”，受理时冻结；控制与模板只核对。
- plan2:D-98 第 4 项：父包侧按父记录水位历史读取，之前先判父候选记录；包凭证每个候选一份。
- plan2:D-94：送达回零技能基线；付费进化预留前拒绝；实例限制以全实例正式宿主登记为 0 判定。
- plan2:D-71：开发态候选在 `TerminalCandidate` 同一事务内由服务端暂存，按作业事实核对。

## 7. 未覆盖与限制

- 候选记录与 `TerminalCandidate` **不在同一事务**：原型在作业结束后另开事务写。
- 水位前进之后再写候选记录：未实测。
- 前置补丁在 `resolve_inputs` 里编译并落库的写法**不可合入**，这里只是暂时依赖。
- 实例条件：原型只按本命名空间查宿主登记，未做全实例查询与反向拦截。
- 启用／停用没有做成管理操作；备份恢复后默认停用未实测。
- 正式的 `ApprovedRelease` 父包路径、模型投影评测器、真实模型：均未实测（只用配置评测器与回环夹具）。
- 选用函数未接 `HostService`。
- 第二代把正文删空：由前置补丁处理，本任务未另测。
- 开发分支的其他消费方（监控、发布、review、探索）未实测。
- debug 构建在默认 2 MiB 线程栈下新路径会栈溢出，新测试用 `RUST_MIN_STACK=16777216`；配置评测器拒绝 uid 0，用非 root 运行。

预置数据清单（都不替代正在探的检查）：

| 预置 | 为什么不影响结论 |
| --- | --- |
| 撤权水位行（序号 1） | 缺行问题是另一任务；本任务的水位变化都经真实 `source.revoke` |
| `ImproverPatch`、根预算授权 | 与血缘和撤权无关 |
| 开发控制（每轮一个）与按代的编辑模板 | 二期由登记操作产生；`optimization.step` 照常核对 |
| 来源（可信 run）与来源选择 | 用现行的存储函数写入 |
| 模型回复（进程内假传输） | 只决定建议内容；范围、偏移、摘要校验照常执行 |
| 启用／停用、候选记录写入 | 原型函数代替缺失的命令与接线；要求存在 `terminal_candidate` 事实且未撤权 |

### 二期须补的验证

- 撤来源并跑完清理后，全库是否还能搜到候选正文（按现原型读码预期：包凭证清不到；新口径的来源边要能清到）。
- 两个同摘要、不同来源的候选，撤其一，另一个仍有效、可启用、可作父包。
- 启用未成功作业的产物、正式实例带开发自举参数启动、撤后提交时的判定次序。
- 三代链撤第一代来源。
- 撤后 prepare 的返回；撤后提交一步在账本 0 行处被拒；停用后零技能重来；闭包超限时不得回退。
- 撤无关来源后同内容再走一步（两种评测器），得到独立的一份凭证；清理后由新来源得到同内容，旧凭证不被重写；篡改凭证正文仍被拒。
- 候选暂存与 `TerminalCandidate` 之间杀进程，两者同有同无；包摘要与作业所选不符时拒绝。
- 一个命名空间登记宿主、另一个命名空间启用应被拒，反向同测。
- 同一 `request_key` 在水位前后各提交一次，返回同一作业。

## 8. 登记增量清单

照此实现时，集成窗口需要处理：`management_registry.rs` 里启用与停用开发通道的两个新操作；新记录 schema 名的登记；`docs/` 下的实现账本。本任务没有改这些文件。
