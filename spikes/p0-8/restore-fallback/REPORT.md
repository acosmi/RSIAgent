# P0-8 (c)：`plan2:D-82` 第 2 项退回步骤与 `plan2:D-104` 第 1 项改法

基线 `df5fc783d9df03d0ef5385b7b27ff0e0de2e5af6`。“旧程序、旧脚本”指基线的 `rsia` 与 `scripts/restore_backup.py`（内核标签尚未建立）。全程零付费，只用本机回环。行号均指基线。

## 1. 结论表

“通”均**仅对合成升级成立**（新版迁移用一行合成校验和的迁移账加空表或草案 DDL 代替）；真实迁移、回填与新版启动由 `plan2:LC-07` 验证。

| 探路点 | 结论 | 依据 | 证据 |
|---|---|---|---|
| 改前复现：可信撤权来源库含第 9 号迁移 | 已查清（能复现） | 退出码 1，`database migration checksums differ from current code` | 01、03 |
| 脚本的可信库只读放宽 | 通 | 同一输入改后 `RESTORE_OK` | 05、06 |
| 只改脚本，能否完成退回 | **不通** | 旧程序启动门禁对同一可信库仍要求严格相等，隔离 | 04 |
| 脚本、存储层、门禁三处放宽 | 通 | 旧程序以 `restored_verified` 启动，健康检查 200 | 05、07 |
| 存储层直接备份接口（带 blob）走完恢复、首次启动、首次撤权 | 通 | 撤权后水位序号 1 | 05 的 F、07 |
| 无水位行的命名空间补 0 级水位（写入现役库） | 通 | 补行前备份失败，补行后成功 | 05 的 F |
| 套草案 0009 DDL 的可信库经门禁首次启动 | 通（改后）；只改脚本时不通 | `restored_verified` | 04、05 的 H |
| 用 `backup.create` 的备份退回 | **不通** | 不升级、以现役库作可信库也被拒 | 03、05 的 B1 |
| 没有水位行的命名空间里的受保护对象，门禁是否漏比 | **会漏比**（现行限制） | 两边都无行时放行；事实收集按水位行过滤 | §9；07、08 |
| 带撤权事件的增量经产品入口可否重放 | **不通** | 恢复被拒；删掉撤权作业的对照库则通过 | 05 的 R |
| 回归 | 通 | Python 55 个；`startup_gate_v42` 29 过 1 忽略（探路辅助）；`control_plane_facts` 18；备份作业用例 1 | 06、07 |

## 2. 裁定

以下各项改动规范已写明的规则或补其空白：**裁定（待规范窗口写回并经审定，审定前现状不变）**。

1. **落点（`plan2:A0A-15`、`plan2:D-104` 第 1 项）**：扩到启动门禁与存储层的可信库读取，早于签名。放宽只对可信库生效，被验证目录仍严格相等；水位、墓碑、受保护对象、预算各表的比较都不动。
2. **多出的迁移**：须排在自带集合之后、全部 `success=1`、编号只能是 9 或 9、10 的顺序前缀；夹号、小号、失败行、超上限一律拒。上限属改规则，其余是留白取值。上限的理由：内核签名后不能改，也无从知道以后迁移的内容。代价：以后若带 0011，又要直退旧内核则做不到。
3. **备份途径**：升级前备份不用 `backup.create`，改为停机、不经管理作业的离线快照，由新版侧工具在装迁移之前生成。受保护事实比较一行不改；一期内核不为此加代码（未改动的旧脚本加旧程序本就接受这种备份：03 的 C3、D0；存储层直接备份接口 `crates/evo-storage/src/lifecycle.rs:183-208`，门禁测试夹具 `startup_gate_v42.rs:144-151` 一直在用）。
4. **水位**：水位 0 只有一种表示，即水位表里的一行，**序号 0、摘要 64 个 0**；不再把“无行”读作 0。二期由存储层在命名空间首次写入时写这一行；已有实例由新版离线子命令在升级前补。一期内核产品代码的水位语义不改；一期 `backup.create` 照旧失败。
   - **顺序**：停服 → 判据检查 → 补行 → 检查点 → 快照。
   - **写入位置**：补进现役库，不得只写备份副本（§9 的 T3-3）。
   - **执行者**：新版离线子命令经存储层函数；原型与探路里的裸 SQL 只是替身。
   - **补行前的判据**（任一不满足即不补、报错、交人工）：该命名空间无墓碑；`revoke_cleanup_jobs`、`revoke_cleanup_frontier`、`revoke_cleanup_events` 无该命名空间的行；无 `rsia.redacted.v1` 对象；无成功的 `source.revoke` 作业；无水位为 null 的正式权威记录；审计链自检通过。这些判据本探路未实现、未实测。

未采用：

| 方案 | 不采用的原因 |
|---|---|
| 豁免“产生备份的那个作业” | 须在签名前改两处守账本的比较，风险不对称；二期可作窄豁免再议 |
| 按操作名豁免全部备份作业 | 放宽面过大 |
| 放弃退回 | 目标不变 |
| 拿备份副本当可信库 | 防回退检查失去意义 |
| 导出删掉新迁移行的“派生可信库” | 同样绕开对现役账本的核对 |

## 3. 实测过程

真实二进制端到端（03～05）：启动建库 → 备份 → 复制数据目录并升级（合成第 9 号迁移，H 臂用草案 DDL）→ 恢复脚本 → `rsia serve`。

| 步骤 | 旧脚本+旧程序 | 新脚本+旧程序 | 新脚本+新门禁 |
|---|---|---|---|
| B1 `backup.create` 备份，可信库=现役库 | 拒 | 拒 | 拒 |
| C1 旧程序打开升级后的目录 | 退出码 1，目录不变 | 同左 | 同左 |
| C2 自写备份，可信库=升级后目录 | 拒 | 接受 | 接受 |
| C3 / D0 对照：可信库=未升级目录 | 接受 / 启动 | 同左 | 同左 |
| E1 可信库多一个真实管理作业（实际顺序是先跑作业，再补迁移行） | 拒（迁移） | 拒（受保护事实） | 拒（受保护事实） |
| D1 首次启动不给可信库 | — | 隔离 | 隔离 |
| D2 首次启动，可信库=升级后目录 | — | 隔离 | 启动 |
| F 直接备份+blob，恢复并首次启动 | 恢复被拒 | 隔离 | 启动，撤权后序号 1 |
| H 草案 0009 DDL 可信库，恢复并首次启动 | 恢复被拒 | 隔离 | 启动 |

C、D、E、H 步的**自写备份**缺两点：不拷贝 blobs；不执行“每个命名空间都有水位”的守卫。F 臂用存储层接口补上了这两点。

反例（两侧同口径，门禁侧对部分情形抽样；另有一致性守卫，13 组迁移账样例在脚本与门禁读取上判定相同）：

| 超集可信库的情形 | 脚本 | 门禁 |
|---|---|---|
| 只有 9；9 和 10 | 接受 | 接受 |
| 只有 10；11；9、10、11；0 或 3 | 拒 | 拒 |
| `success=0` 或 2 | 拒 | 拒 |
| 自带任一条校验和不同、缺 1/5/8 | 拒 | 拒 |
| `integrity_check` 不过 | 拒 | 未单测（读取路径同样执行） |
| 多一个管理作业 / 一笔支出 / 一个墓碑 | 作业、支出拒 | 三者均隔离 |

**WAL 观察（W 臂，已复现）**：升级后的目录留有未合并的 WAL 时，旧程序以退出码 1 退出，但主库字节改变、`-wal`/`-shm` 消失；迁移账内容前后相同。做过检查点的目录（C1）逐字节不变。

**后续迁移的读取面（08）**：套草案 0009 DDL 后，既有表的行与结构不变、仅加索引、恢复成功。给 `root_budget%` 表加列或新建同前缀空表会使恢复被拒，错误文本与实际原因不符；给 `objects`、`revoke_watermark` 加列不受影响。

后续迁移须守四条：
1. 0009、0010 不新增或改动 `root_budget%` 的表与列。
2. 新版消耗一律进这组表，管理作业沿用旧清单内的格式。
3. 迁移在事务内执行。
4. DDL 与迁移账须能被内核所带 SQLite 与 Python `sqlite3` 读取。

## 4. 须改的函数与最小改动

原型在 `changes.patch`。行数为增/删。

### 4.1 `plan2:A0A-15` 现在要做的（不含编号上限）

| 文件、函数 | 改什么 | 量级 | 测试 |
|---|---|---|---|
| `scripts/restore_backup.py` 新增 `verify_anchor_schema`（`verify_db_schema` 在 `:527`，保持不变） | 按版本号排序的前 N 行等于自带集合，其余行任意更大版本；全部 `success=1`；完整性检查照做 | +11 | `test_restore_backup.py` `AnchorSupersetTests` |
| 同文件 `verify_delta`（`:681`）可信库那一处调用 | 改调 `verify_anchor_schema` | 1/1 | 同上 |
| `crates/evo-storage/src/lifecycle.rs` `load_backup_migrations`（`:1842`） | 拆出 `load_migration_ledger(conn, LedgerRole)`；`TrustedAnchor` 允许 `len >= 自带`，另查 `success IS NOT 1` 为 0 | 约 +35 | `startup_gate_v42.rs`：`a_newer_migration_is_tolerated_in_the_anchor_only`、`the_script_and_the_gate_agree_on_migration_ledgers` |
| 同文件 `read_control_plane_facts`（`:4998`）、`read_facts_from`（`:5037`） | 角色参数下传；新增公开的 `read_anchor_control_plane_facts` | 约 +20 | `the_relaxed_anchor_reader_has_a_single_caller`（非测试代码只有一个调用点） |
| `crates/evo-engine/src/startup_gate.rs` `verify_restored`（可信库读取 `:314`） | 只这一处改用新函数 | 7/4 | `a_newer_anchor_is_still_compared_and_bounded` |

随 `plan2:A0A-15` 一起合入、用来固定内核对 0 级行现有行为的用例（均在 `startup_gate_v42.rs`）：

| 用例 | 固定的行为 |
|---|---|
| `a_direct_backup_with_level_zero_watermark_restores_against_a_newer_anchor` | 0 级行端到端；其后一次撤权，增量从 0 重放到 1（撤权经库函数，不经管理作业，见 §6 (c)） |
| `a_new_level_zero_namespace_in_the_anchor_passes_the_script_but_not_the_gate` | 可信库多一个 0 级命名空间 |
| `a_level_zero_row_only_in_the_backup_copy_is_refused_by_script_and_gate` | 只在备份副本补行 |
| `current_limitation_a_job_in_a_namespace_without_any_watermark_row_is_admitted` | **现行限制，不是期望行为** |

### 4.2 编号上限（单独取用；**待审定，未定前可不加**）

| 位置 | 改什么 | 量级 | 只随上限成立的用例 |
|---|---|---|---|
| `lifecycle.rs` 常量 `TRUSTED_ANCHOR_NEWER_MIGRATIONS = [9, 10]` | `TrustedAnchor` 的长度条件改为“多出部分是该常量的顺序前缀” | 约 +8 | 样例 `11`、`9,10,11`、`10 only`；账 `over-the-limit`、`ten-without-nine` |
| `restore_backup.py` 常量 `ANCHOR_NEWER_MIGRATIONS = [9, 10]` | `verify_anchor_schema` 多一个条件 | +3 | Python 子用例 `(10,)`、`(11,)`、`(9,11)`、`(9,10,11)` |

两处常量须同时改。新版程序一旦自带 0009，这两个常量要随之删去已自带的号。

### 4.3 是否必须动 Rust

必须。链路：恢复出的目录首次启动须指定可信库 → `verify_restored` → `read_control_plane_facts` → `load_backup_migrations` 要求与编译集合逐条相等。只改脚本实测为 `recovery_quarantine: trusted anchor database: migration set is not the compiled-in set`（04 的 D2）。逼出改动的是运行时检查，不是同步断言（`protected_fact_selectors_match_restore_backup_py` 改前改后都过）。已知旁路均不采用。

## 5. 给集成窗口

- **现在做**：§4.1（脚本、存储层、门禁三处，角色化参数与单调用点守卫），带上门禁侧反例矩阵；端到端夹具用存储层直接备份。`probe_helper` 是探路辅助，不要带走。
- **不要做**：不改受保护事实比较；不改 `backup.create`；不动撤权水位；不在内核加离线工具。
- **待审定**：§2 第 2 项的上限、第 3、4 项。审定前不宜签内核标签：若改选别的方案，就要在签名前再改内核。

## 6. 供 A0A-15 验收的三项记录

### (a) 升级后的库（含第 9 号迁移）作恢复目标

改前与改后脚本结果相同（09）。三种情形退出码均为 1，标准输出为空，目标目录不存在。

| 情形 | 完整标准错误 |
|---|---|
| ① 命令行，由该库做出的备份 | `ISOLATE unsupported manifest migrations: not a prefix of the current migration set; not mounting` |
| ① 命令行，清单隐去第 9 条 | `ISOLATE backup database migrations differ from its manifest; not mounting` |
| ② 直接调用 `verify_db_schema` | 抛 `IsolationError: database migration checksums differ from current code`（函数调用，无退出码与目标目录） |

即：该验收若要求看到“迁移校验和不同”的文本，只有直接调用函数才能得到，命令行走不到。

### (b) 升级是否动预算表

结论：**没有**新增 `root_budget` 开头的表，也没有给现有预算表加列。方法：在自带迁移建出的库上依次套用草案 0009、0010 DDL（两者都已实际套用），每步后对全部 `root_budget%` 表名及其 `pragma_table_info` 前后比对（09）。限制：DDL 是草案，以后定稿须重跑。

### (c) 不经管理作业、且 `source_kind` 不是 run 或 artifact 的撤权入口

**没有。**

| 依据 | 内容 |
|---|---|
| `crates/evo-engine/src/dispatch.rs:4395-4404` | 产品代码唯一入口 `source.revoke`，在管理作业内调用 `begin_revoke_in_session` |
| `crates/evo-storage/src/lib.rs:619-622` | `ManagementRevocationSourceKind` 只有 `Run`、`Artifact` |
| `crates/evo-storage/src/lifecycle.rs:4839` | `validate_source` 拒绝其他 kind |
| `crates/evo-engine/src/lifecycle.rs:10` | `LifecycleCoordinator::revoke_source` 是公开库函数，固定 run，无产品调用方（只有测试调用） |
| 其余 `begin_revoke` 调用 | 除存储层自身的 `begin_revoke` 外全部在测试代码内 |
| `scripts/restore_backup.py:726` | 恢复脚本也拒绝其他 `source_kind` |

**推论成立**：产品里的撤权都经管理作业，备份之后撤权必多出一个受保护对象，带事件的增量恢复在现行比较下总被拒。实测（05 的 R）：现役库原样作可信库 → 退出码 1，`consumed query/alpha/dispatch/accounting facts changed`；仅删掉作业对象的对照 → `RESTORE_OK events=1`。范围限于备份清单里有水位的命名空间。增量重放路径在产品中不可达，只有直接调库函数或手工构造数据的测试走得到。

## 7. 与规范写法不一致及限制

| 条款 | 是否一致 | 实测 | 建议 |
|---|---|---|---|
| `plan2:D-82` 第 1、2 项；`plan2:D-114` 第 2 项 | 不一致 | `backup.create` 的快照里该作业仍在运行，现役库里已成功，恢复恒被拒 | §2 第 3 项 |
| `plan2:D-104` 第 1 项；`plan2:A0A-15` | 不一致 | 只改脚本，恢复成功但启动被隔离 | §2 第 1 项 |
| `plan2:D-114` 第 2 项 | 部分一致 | 备份清单里有水位的命名空间中新增管理作业会被拒；没有水位行的命名空间中不会，脚本与门禁同样（§9；金额仍被预算全表比较覆盖） | 退回窗口的关闭条件增加“备份清单之外的命名空间出现首次写入” |
| `plan2:A0A-15` 验收文本 | 不一致 | §6 (a) | 改验收文本 |
| `plan2:D-82` 第 1 项 | 不一致 | 从未撤权的命名空间没有水位行，`backup.create` 以 `failed`、`conflict` 结束 | §2 第 4 项 |
| `plan2:LC-07` | 部分一致 | 未合并 WAL 时主库字节改变；只读打开 WAL 库还会新建或改写 `-shm`、`-wal` | 先正常停服并做检查点，判据限定主库文件 |
| 撤权增量重放 | 限制 | §6 (c) 推论 | 裁决是否需要可达 |

另外的发现：

| 发现 | 依据 | 性质 |
|---|---|---|
| 升级流程的影子比对一步同样要恢复该备份，同样受阻 | 条款与读码 | 推断，未实测 |
| `--revoke-delta` 文件没有任何产品代码生成，只有测试与冒烟脚本手写 | 全仓搜索 | 已查清 |
| 门禁拒绝目录锁被占用的可信库（`startup_gate.rs:669-695`），所以要先停服务再验证 | 读码；现有用例 `an_anchor_directory_locked_by_a_running_rsia_process_is_refused` | 已查清 |
| 升级前若有未终态管理作业，新版首次启动会回收它并改写受保护事实，窗口当场关闭（`apps/rsia/src/main.rs:303`） | 读码 | 推断，未实测 |
| 旧程序打开升级后目录只报 `internal storage or transport failure`，看不出原因 | 03 | 实测 |
| Rust 严格路径把任何非零 `success` 当成功，脚本只认 1；可信库路径已按脚本口径 | 07 的一致性守卫 | 实测，本项不改严格路径 |

严重程度：一期“`backup.create` → 以现役库恢复”从未成立过；表现是安全侧的一律拒绝，不是二期引入。现有测试只在拿备份副本当可信库时成功；冒烟脚本用手写备份。

## 8. 回填建议

- `plan2:D-104` 第 1 项、`plan2:A0A-15`：落点含启动门禁可信库读取；定清多出迁移的编号与成败要求；修正验收文本。
- `plan2:D-82`、`plan2:D-114` 第 2 项：升级前备份改为停机离线快照，写明 §2 第 4 项的顺序与判据、“先停服、无未终态作业”两个前提；退回窗口的关闭条件增加“备份清单之外的命名空间出现首次写入”。
- `plan2:LC-07`：主库判据与 WAL 前提；带撤权事件的恢复按现行比较预计被拒。
- 0009 之后的迁移条款：写入 §3 的四条约束。

## 9. 未覆盖与限制

预置数据（都只为越过前置，不绕过被测检查）：

1. B 步前为 `default` 命名空间手插一行水位（序号 1），否则 `backup.create` 无法成功。
2. F 步在停机库上插 0 级水位行（即 §2 第 4 项的步骤本身）；run 与 blob 由存储层接口写入。
3. “升级后的目录”是基线目录副本加迁移账一行和空表或草案 DDL；没有真正的新版程序。
4. Python 与门禁反例用现有夹具；支出以直接改账本行模拟，没有真实付费派发。

**水位行与门禁**（`startup_gate_v42.rs` 实测，改前改后行为相同；证据 02、07）：

| 场景 | 脚本 | 门禁 |
|---|---|---|
| T3-1 某命名空间两边都没有水位行，可信库多一个管理作业 | 不比较（08） | **放行**（现行限制） |
| T3-2 可信库多一个带 0 级行的命名空间 | `RESTORE_OK` | 隔离：`trusted anchor advanced since restore (new namespace(s): …)` |
| T3-3 只在备份副本补行，现役库不补 | `ISOLATE missing or stale trusted revocation anchor` | 隔离：`data directory has namespace(s) the trusted anchor does not know: …`（目录须借另一个带行的库恢复出来才能构造） |
| 恢复出的库一个水位行都没有（读码，未实测） | — | 隔离：`data directory database has no revoke watermark` |

原因：没有水位行的命名空间里，受保护对象两边都不收集（`lifecycle.rs:5115-5116`，脚本的 `protected_facts` 同样）。墓碑不按水位行过滤；`root_budget%` 表整表比较，支出不会漏。0 级水位补行只覆盖备份时已存在的命名空间；备份之后才首次出现、又没有撤权过的命名空间仍然比不到。二期该行恒存在后，可信库一侧有行，门禁即隔离（T3-2）；一期单机运行维持现状。

未实测：真实迁移器与投影回填；新版备份的恢复；离线备份工具本身（原型用现有接口代替）；故障注入；`smoke_cli.py`；上述之外的 Rust 测试目标；macOS；完整 CI。

登记类文件：无须改动（`test_gen_ledger`、`test_check_build_inputs`、`test_check_production_store_open`、`test_non_rust_delivery` 改后通过）。

## 10. 复跑

```
bash spikes/p0-8/restore-fallback/run.sh <仓库根> [0009 DDL 文件] [0010 DDL 文件]
```

自建临时工作树与独立构建目录；设 `EVIDENCE_OUT=<目录>` 时写出全部证据文件（仓库内 `evidence/` 即由此生成）。预期：末行 `ALL EXPECTED RESULTS REPRODUCED`，退出码 0。过程中应见：

| 阶段 | 预期 |
|---|---|
| 改前 | Python 13 个中 8 个失败；`startup_gate_v42` 28 个用例 3 个失败（T3-1～T3-3 在改前即通过） |
| 只改脚本 | C2 接受；D2、F 首次启动隔离 |
| 改后 | D2、F、H 首次启动成功；Python 55 过；`startup_gate_v42` 29 过 1 忽略；18 过；1 过 |

不给 DDL 文件时跳过 H 臂与 DDL 两个探针。
