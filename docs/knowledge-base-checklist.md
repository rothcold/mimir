# Mimir 知识库发布清单

依据 [知识库 PRD](knowledge-base-prd.md) 和 [开发计划](knowledge-base-plan.md)。以下未勾项是验收条件，不是已实现功能或工期承诺。只适用于官方 Hosted；自托管不提供此功能。勾选时在条目后补提交号、复现命令和脱敏证据。「已合并」「模拟器通过」「已部署」分开记录，不能代替真机通过。

2026-12-10 的外部评审（范围 db300a0...4404ac5）发现冲突解决丢修改、预览不完整、审批竞争、暂存未接通、附件缺入口、撤权后旧游标可续用和 Git 容器默认启动等问题。修复记录在各条目内；评审时三个阶段都不应标完成，现在仍未完成。

## 阶段 0：设计与契约

- [x] D1–D12 已写入 ADR 或契约文档并经用户确认。（提交 64c3429、88adff8；用户于 2026-12-09 逐项确认，Git 端口 2222；D5 只依据 `git grep` 实测，未运行 PostgreSQL 对比，用户确认足够）
- [ ] 能力默认关闭；关闭时 Status 不宣告知识库能力，Git 入口不监听，adapter 不注册工具。（已实现，部分验证：提交 dc41fe9 加入 `ROTHCOLD_HOST_KNOWLEDGE`，未设置或为 0 时不装 schema、不宣告、不建 socket；`cargo test --locked --manifest-path server/Cargo.toml --bin rothcold-agent knowledge` 通过，覆盖默认关闭和不完整配置拒绝启动。未验证：实际关闭配置下的二进制运行时测试 `host_runtime::knowledge::normal_binary_keeps_knowledge_off_by_default_and_serves_one_formal_commit` 已写入 `script/test-host-runtime`，需 Linux 和 PostgreSQL 17；adapter 工具的 `check_fn` 需固定 Hermes venv 的 `SCREENSHOTS=1 script/test`；Git 容器：评审指出默认安装会复制 Git 单元并由 systemd 启动，提交 c62e0a7 把 Git 入口单元和卷移到 `host-podman/knowledge/`，README 第 10 节写明开启步骤。未验证：需 Debian 13 和 rootless Podman 主机按 README 第 4 节安装后确认 `systemctl --user status rothcold-git` 不存在该单元）
- [x] 自托管 Status 的能力列表不变，`/adapter/*` 契约不变，SQLite 仍为 v8。（提交 da3e639；`script/test-noise` 退出码 0，其中 `normal_binary_serves_typed_noise_and_keeps_only_adapter_http` 断言自托管 Status 的能力列表为空；`git diff 8fafdab -- server/src/store* server/src/noise.rs hermes-adapter tests/hermes` 无改动。每个阶段须复测）
- [x] Noise 知识库类型和 `host-knowledge-v1.json` 向量已提交，`host_v1.rs` 通过。（提交 da3e639；`cargo test --locked --manifest-path server/Cargo.toml -p rothcold-noise-protocol`：host_v1 10 项通过；`script/test-noise` 退出码 0；`cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` 无警告；`cargo test --locked --bin rothcold-agent` 39 项通过。`SCREENSHOTS=1 script/test` 未运行：本机没有固定 Hermes 的 venv，且 `cargo fmt --check` 在 `server/src/main.rs`、`server/src/host_onboarding/providers.rs` 有改动前已存在的差异）
- [x] `/integration/v1/knowledge` 契约已写入 Hosted Hermes 契约文档。（提交 1346851；[Hosted Hermes 契约](host-hermes-integration.md#knowledge-base)）
- [x] `web.pen` 和 `mobile.pen` 已有知识库、待处理、配对选库、换钥状态和公钥分区的设计。（提交 7e6be6d；Web 新增 `S.K1`–`S.K10` 共 14 块画板，iPhone 新增 `I.K1`–`I.K10` 共 15 块；`python3 -B tests/ios/ios_design.py` 输出十个 Settings 分区一致；`script/ui-theme --check` 退出码 0；原有画板节点无丢失，文本、填充、变量和主题不变。已知问题：Pencil 工具把 6 个原有 Settings 索引框的宽度从 `$settings-index-max` 改成数值 210，显示不变，但不再引用该变量；没有 390 px 的 Web 窄屏画板）

## 阶段 A：私库与用户编辑

- [ ] PG 迁移 009 可从 v8 升级，重复启动不重复执行；未知版本组合拒绝启动。（已实现：提交 346752e。未验证：`migration_009_adds_knowledge_tables_to_every_workspace_once` 需 Linux：`script/test-host-knowledge`（PostgreSQL 17 和网络命名空间部分）；本机无 PostgreSQL，Homebrew 安装被本机执行策略拦截）
- [ ] 首次升级第 1 步：每个已有工作区恰有一座空全局库，包括无 Agent 的工作区；中断重跑不增库、不清空。（已实现：提交 346752e、dc41fe9。未验证：需 Linux：`script/test-host-knowledge`（PostgreSQL 17 和网络命名空间部分））
- [ ] Web 和 iPhone 均有知识库入口，分开展示全局库、当前 Agent 库和未绑定的库；空库可新建文本、导入和复制 clone 地址。（未验证：客户端已合入（Web 592b539，iPhone 0293cbf）：Web 在模拟服务端的 Chromium 检查 `tests/browser/browser-knowledge.cjs` 6 项通过，`script/pnpm test` 61 项通过；iPhone 的 `script/test-ios` 退出码 0（含知识库单元和合成 Noise 夹具检查），模拟器浅色和深色截图检查无裁切；均未连接真实 PostgreSQL 服务端，不是真机验收）
- [ ] 浏览、全文检索、打开、创建、修改、移动、删除、查看差异和最近提交在两端可用；结果标明库、路径和版本。（服务端已实现：提交 dc41fe9。未验证：客户端已合入（Web 592b539，iPhone 0293cbf）：Web 在模拟服务端的 Chromium 检查 `tests/browser/browser-knowledge.cjs` 6 项通过，`script/pnpm test` 61 项通过；iPhone 的 `script/test-ios` 退出码 0（含知识库单元和合成 Noise 夹具检查），模拟器浅色和深色截图检查无裁切；均未连接真实 PostgreSQL 服务端，不是真机验收；运行时 需 Linux：`script/test-host-knowledge`（PostgreSQL 17 和网络命名空间部分））
- [ ] 显式保存一次产生一次提交；基线已变时不覆盖。三种发布状态在两端可区分。（服务端已实现：提交 dc41fe9，过期基线在 `knowledge::tests::stale_base_cannot_overwrite_a_newer_commit` 中验证不覆盖。未验证：客户端已合入（Web 592b539，iPhone 0293cbf）：Web 在模拟服务端的 Chromium 检查 `tests/browser/browser-knowledge.cjs` 6 项通过，`script/pnpm test` 61 项通过；iPhone 的 `script/test-ios` 退出码 0（含知识库单元和合成 Noise 夹具检查），模拟器浅色和深色截图检查无裁切；均未连接真实 PostgreSQL 服务端，不是真机验收；运行时测试 需 Linux：`script/test-host-knowledge`（PostgreSQL 17 和网络命名空间部分））
- [ ] Settings 10 在 Web 和 iPhone 的编号与 ID 一致；只接受公钥，拒绝私钥文件；不出现 Agent 公钥管理。（服务端公钥解析和拒绝私钥已实现：提交 346752e，`cargo test -p rothcold-host-store --lib knowledge` 通过。未验证：客户端已合入（Web 592b539，iPhone 0293cbf）：Web 在模拟服务端的 Chromium 检查 `tests/browser/browser-knowledge.cjs` 6 项通过，`script/pnpm test` 61 项通过；iPhone 的 `script/test-ios` 退出码 0（含知识库单元和合成 Noise 夹具检查），模拟器浅色和深色截图检查无裁切；均未连接真实 PostgreSQL 服务端，不是真机验收；`python3 -B tests/ios/ios_design.py` 十个分区一致）
- [ ] 用户个人公钥可 clone 和 push；push 后两端看到同一提交，无须手动导入。（已实现：提交 dc41fe9。未验证：运行时测试经 `git-auth` 和强制命令做真实 clone/push，需 Linux：`script/test-host-knowledge`（PostgreSQL 17 和网络命名空间部分）；客户端已合入（Web 592b539，iPhone 0293cbf）：Web 在模拟服务端的 Chromium 检查 `tests/browser/browser-knowledge.cjs` 6 项通过，`script/pnpm test` 61 项通过；iPhone 的 `script/test-ios` 退出码 0（含知识库单元和合成 Noise 夹具检查），模拟器浅色和深色截图检查无裁切；均未连接真实 PostgreSQL 服务端，不是真机验收）
- [x] 推送钩子拒绝二进制、可执行模式、符号链接、子模块、越界路径和超限内容，检查推送中的全部新对象；非法推送整批拒绝，正式分支不变。（提交 26b30e8、4cb75fb；`MIMIR_TEST_SSHD=/usr/sbin/sshd cargo test --locked --manifest-path server/Cargo.toml --test knowledge-git` 7 项通过，真实 git 客户端经 `git-serve` 推送：历史中已删除的二进制、100755、120000、160000、`CON.md`、大小写碰撞、超过 512 KiB、标签、其他 ref、删除 main 和强推均被拒，`--atomic` 中同批合法 ref 也未落地，main 不变；另用本机 OpenSSH 10.5 的非特权 sshd 和随附 `sshd_config` 走完真实公钥鉴权。环境：macOS、Apple Git 2.54。未在 Debian trixie 的 git 2.47.3 上复测）
- [ ] 索引滞后时标明版本并可刷新；不显示为「没有这份资料」。（D5 不建全文索引，检索总对应正式提交；附件关联重建期间返回 `not_ready`/`references` 缺省：提交 6d209ed。未验证：需 Linux：`script/test-host-knowledge`（PostgreSQL 17 和网络命名空间部分））
- [ ] KB-01 导入：预览准确，同名文件保留，二进制不入 Git，取消无写入，确认只产生一次提交。（服务端已实现：提交 dc41fe9，`knowledge::import::tests` 3 项通过（同名保留、二进制跳过、限额）。未验证：确认只产生一次提交的运行时和两端界面）
- [ ] KB-02 用户 Git 往返：Web、iPhone 和本地三端一致；未授权用户不能 clone 或检索。（未验证：客户端已合入（Web 592b539，iPhone 0293cbf）：Web 在模拟服务端的 Chromium 检查 `tests/browser/browser-knowledge.cjs` 6 项通过，`script/pnpm test` 61 项通过；iPhone 的 `script/test-ios` 退出码 0（含知识库单元和合成 Noise 夹具检查），模拟器浅色和深色截图检查无裁切；均未连接真实 PostgreSQL 服务端，不是真机验收；三端一致需 需 Linux：`script/test-host-knowledge`（PostgreSQL 17 和网络命名空间部分））
- [ ] KB-11 绕过 UI 的非法推送和索引延迟恢复。（非法推送部分已验证，见上方推送钩子条目；附件关联重建恢复未验证：需 Linux：`script/test-host-knowledge`（PostgreSQL 17 和网络命名空间部分））
- [ ] KB-17 用户公钥：个人身份可 clone 和 push；两端 Settings 无 Agent 公钥入口；误选私钥被拒。（未验证：客户端已合入（Web 592b539，iPhone 0293cbf）：Web 在模拟服务端的 Chromium 检查 `tests/browser/browser-knowledge.cjs` 6 项通过，`script/pnpm test` 61 项通过；iPhone 的 `script/test-ios` 退出码 0（含知识库单元和合成 Noise 夹具检查），模拟器浅色和深色截图检查无裁切；均未连接真实 PostgreSQL 服务端，不是真机验收）
- [ ] KB-18 用户侧：同一公钥重复新增被拒且不披露归属；并发最多一个成功；同一请求重试不新增登记。（已实现：提交 346752e；`user_keys_are_unique_site_wide_idempotent_and_never_disclose_their_owner` 未运行，需 Linux：`script/test-host-knowledge`（PostgreSQL 17 和网络命名空间部分））

## 阶段 B：绑定与发现

- [ ] 配对确认页提供「新建空 Agent 库」和「链接已有 Agent 库」；替换已绑定的库须显式确认；不按机器名、昵称或路径自动继承。（服务端已实现：提交 5299f71。未验证：客户端已合入（Web 592b539，iPhone 0293cbf）：Web 在模拟服务端的 Chromium 检查 `tests/browser/browser-knowledge.cjs` 6 项通过，`script/pnpm test` 61 项通过；iPhone 的 `script/test-ios` 退出码 0（含知识库单元和合成 Noise 夹具检查），模拟器浅色和深色截图检查无裁切；均未连接真实 PostgreSQL 服务端，不是真机验收；`pairing_binds_a_library_only_on_activation_and_rotation_revokes_agent_keys` 需 Linux：`script/test-host-knowledge`（PostgreSQL 17 和网络命名空间部分））
- [ ] 取消、超时或激活失败不改变旧绑定；激活与换绑在同一事务中完成；任一时刻至多一个有效绑定。（已实现：提交 5299f71，绑定只在激活事务中变更。未验证：需 Linux：`script/test-host-knowledge`（PostgreSQL 17 和网络命名空间部分））
- [ ] 首次升级第 2 步：只为有效授权（含离线）新建并绑定空 Agent 库；断开的工作区不建；不动未绑定的旧库；可重跑。
- [ ] 用户可单独收回和恢复 Agent 的知识库访问，聊天连接保持。（服务端已实现：提交 5299f71。未验证：需 Linux：`script/test-host-knowledge`（PostgreSQL 17 和网络命名空间部分）；客户端已合入（Web 592b539，iPhone 0293cbf）：Web 在模拟服务端的 Chromium 检查 `tests/browser/browser-knowledge.cjs` 6 项通过，`script/pnpm test` 61 项通过；iPhone 的 `script/test-ios` 退出码 0（含知识库单元和合成 Noise 夹具检查），模拟器浅色和深色截图检查无裁切；均未连接真实 PostgreSQL 服务端，不是真机验收）
- [ ] `/integration/v1/knowledge` 按 integration 令牌和当前授权代次鉴权，不要求连接或 claim；外部 cron 工作进程可读；结果带库、路径和提交号；四种空结果状态可区分；换绑或撤销后旧游标失效。（已实现：提交 5299f71。未验证：外部 cron 进程读取需 `script/test-host-e2e` 的真实 Gateway（Linux）；PG 部分 需 Linux：`script/test-host-knowledge`（PostgreSQL 17 和网络命名空间部分）；评审修复：撤权再恢复后旧游标仍可续用，提交 26a6560 把 `access_epoch` 并入游标上下文；PG 断言已加入 `pairing_binds_a_library_only_on_activation_and_rotation_revokes_agent_keys`，未运行）
- [ ] 附件只能经正式版本中的有效引用读取；暂存、旧提交、提议分支和裸 ID 不产生读取权；移除引用后该处立即不可用。（已实现：提交 6d209ed。未验证：`attachments_are_readable_only_through_links_in_the_current_formal_commit` 需 Linux：`script/test-host-knowledge`（PostgreSQL 17 和网络命名空间部分）；评审指出两端缺少从知识条目上传并插入附件的入口：Web（合入 3d6fac6，提交 bcf9c3c）和 iPhone（合入 2105ca1，提交 75d9b37）编辑器增加附件按钮，以 `knowledge` 用途上传后在光标处插入 `mimir://attachment/<id>` 链接；Web 模拟服务端 Chromium 检查通过，iPhone 未连接真实服务端，不是真机验收）
- [ ] 新工具只在 Hosted 且服务端宣告能力时注册；旧 adapter 聊天照常。（已实现：提交 e5c0081。未验证：需固定 Hermes venv 的 `SCREENSHOTS=1 script/test` 和 `script/test-gateway`）
- [ ] KB-03 重连、取消、新建和选旧库。（未验证：客户端已合入（Web 592b539，iPhone 0293cbf）：Web 在模拟服务端的 Chromium 检查 `tests/browser/browser-knowledge.cjs` 6 项通过，`script/pnpm test` 61 项通过；iPhone 的 `script/test-ios` 退出码 0（含知识库单元和合成 Noise 夹具检查），模拟器浅色和深色截图检查无裁切；均未连接真实 PostgreSQL 服务端，不是真机验收；需 Linux 上的 `script/test-host-e2e`）
- [ ] KB-04 每次交付仅一份使用提示，无资料正文；原话原样保存；无任务重放；旧版 adapter 聊天正常。（已实现：提交 e5c0081（`channel_prompt`）。未验证：需 Linux 上的真实 Gateway，`script/test-host-e2e`；评审指出：`script/test-host-e2e` 的默认夹具只启用 `mimir_workspace`，驱动 `tests/host/host_e2e.py` 没有知识库提示、后台读取、提议或暂存的场景；在 Linux 上全绿也不能据此勾选，须先补写场景）
- [ ] KB-05 读部分：创建者和触发来源不同的后台任务，无活跃聊天，均可读两库和有效附件；撤权后全部拒绝。（未验证：需 Linux 上的真实 Gateway，`script/test-host-e2e`；评审指出：`script/test-host-e2e` 的默认夹具只启用 `mimir_workspace`，驱动 `tests/host/host_e2e.py` 没有知识库提示、后台读取、提议或暂存的场景；在 Linux 上全绿也不能据此勾选，须先补写场景）
- [ ] KB-10 第二个账号、旧 Agent 和纯推送连接在 Git、adapter 和客户端三条入口均被拒绝。（Git 入口部分已由 `knowledge-git` 的跨账号测试覆盖；adapter 和客户端未验证：需 Linux：`script/test-host-knowledge`（PostgreSQL 17 和网络命名空间部分））

## 阶段 C：可审计写入

- [ ] 只有激活、绑定和公钥登记都成功后才开放 Agent 的 Git 访问；普通重连复用已登记的密钥。（已实现：提交 5299f71。未验证：需 Linux：`script/test-host-knowledge`（PostgreSQL 17 和网络命名空间部分））
- [x] Agent 直推全局库正式分支、标签、其他 ref、强推和删受保护 ref 均被拒绝。（提交 26b30e8；`cargo test --locked --manifest-path server/Cargo.toml --test knowledge-git` 中 `agent_can_only_propose_in_the_global_library_and_sees_only_its_refs` 和 `knowledge::hook::tests::ref_rules_follow_adr_0003_d3` 通过：Agent 推全局 main、他人提议前缀、work 前缀均被拒，只能推自己的提议分支；隐藏 ref 在协议 v0 和 v2 下都不能按对象 ID 取。身份由测试 Authority 提供；经 PostgreSQL 的真实 Agent 公钥路径未验证，需 Linux：`script/test-host-knowledge`（PostgreSQL 17 和网络命名空间部分））
- [ ] 全局提议在原对话结束或用户离线后仍保留；批准绑定所见提交和基线；合入至多一次。（已实现：提交 5299f71、224d09c。未验证：需 Linux：`script/test-host-knowledge`（PostgreSQL 17 和网络命名空间部分）；评审修复：批准、拒绝、忽略和发布原先在取得库锁前读取状态，另一端先拒绝时批准方仍可能移动正式分支；提交 9df05de 改为在库锁内重读状态后再移动正式分支。全局库尚无正式提交时提议被跳过：提交 26a6560 照常登记，提交 9df05de 对空树评审，批准即创建正式分支（`empty_tree_diffs_against_a_first_proposal` 通过）。发布与忽略并发的运行时用例 `resolve_publish_and_race` 已写入，未运行，需 Linux 和 PostgreSQL 17；批准与拒绝并发的用例尚未编写）
- [ ] 冲突暂存由服务端确认保留后才提示用户；Agent 离线不丢稿。（已实现：提交 5299f71（`stage_conflict` 先写 `refs/mimir/pending/<id>` 再登记）。未验证：需 Linux：`script/test-host-knowledge`（PostgreSQL 17 和网络命名空间部分）；评审修复：adapter 原先没有调用暂存的路径；提交 26a6560 为 `mimir_knowledge` 增加 `stage_conflict`；全局库中同一提议分支的冲突项不再撞唯一索引，而是取代待批准提议，重复调用返回同一待处理 ID，已关闭的项不再阻止重新暂存。PG 用例 `global_proposals_and_staged_conflicts_coexist_and_reach_the_owner` 已写入，未运行；adapter 用例 `test_stage_conflict_sends_the_branch_and_base_with_a_request_id` 需固定 Hermes venv，本机只用桩模块核对了请求体）
- [ ] 首次升级第 3 步：库先于广播存在；离线补收；绑定失效不授权；重复投递和回执丢失不重复生成密钥或开库。（已实现：提交 5299f71。未验证：需 Linux：`script/test-host-knowledge`（PostgreSQL 17 和网络命名空间部分））
- [ ] 私钥不出现在 Mimir 服务端、Web、iPhone、协议记录、模型上下文、消息或日志中。（设计上服务端只收公钥，adapter 只把路径交给模型：提交 e5c0081。未验证：日志与协议审查属阶段 R）
- [ ] KB-05 写部分：后台任务可直写自己的库；全局库未经批准不变。（未验证：需 Linux 上的真实 Gateway）
- [ ] KB-06 Agent 前后台直写；push 成功但回执丢失时不虚报、不重复发布。（未验证：需 Linux 上的真实 Gateway）
- [ ] KB-07 直推被拒；拒绝和批准各验一次；异步提议不依赖原聊天在线。（直推被拒已由 `knowledge-git` 验证；审批流程未验证：需 Linux：`script/test-host-knowledge`（PostgreSQL 17 和网络命名空间部分））
- [ ] KB-08 Web 和 iPhone 各独立解决一次冲突并发布；高级分支流程在用户合入前不改正式分支。（服务端已实现：提交 224d09c，冲突区间映射单元测试通过。未验证：客户端已合入（Web 592b539，iPhone 0293cbf）：Web 在模拟服务端的 Chromium 检查 `tests/browser/browser-knowledge.cjs` 6 项通过，`script/pnpm test` 61 项通过；iPhone 的 `script/test-ios` 退出码 0（含知识库单元和合成 Noise 夹具检查），模拟器浅色和深色截图检查无裁切；均未连接真实 PostgreSQL 服务端，不是真机验收。评审修复（契约 D11 于 2026-12-10 修订）：冲突区原先由三行上下文的展示差异推算，两端再以当前版加区间拼全文，会丢掉区间附近 Agent 的无冲突修改；最终差异也只含冲突文件，发布却含整棵合并树，且发布不绑定草稿。现由服务端做行级三方合并、逐区应用选择，`knowledge_conflict_preview` 生成待发布的合并提交，发布只接受所见预览（提交 9df05de；`cargo test --locked --manifest-path server/Cargo.toml --lib knowledge::` 31 项通过，其中 `region_resolution_keeps_other_changes_and_binds_the_preview` 用真实 git 覆盖第 5 行冲突、第 10 行 Agent 修改保留、无冲突的 b.md 进入预览、另一设备改草稿后预览失效）。Web（合入 3d6fac6）和 iPhone（合入 2105ca1）改为发送逐区选择、显示服务端结果和完整预览；Web 模拟服务端 Chromium 检查 9 项通过，`script/pnpm test` 62 项通过；iPhone 在合并后的分支上 `script/test-ios` 退出码 0（合成夹具覆盖服务端冲突区、合并预览和空库提议），`script/ios-build --self-hosted` 通过，不是真机验收。双设备运行时用例 `resolve_publish_and_race` 未运行，需 Linux 和 PostgreSQL 17）
- [ ] KB-09 审批或解冲突期间再推送；并发激活和并发合入。（未验证：需 Linux：`script/test-host-knowledge`（PostgreSQL 17 和网络命名空间部分））
- [ ] KB-13 轮换后旧公钥、旧 adapter 凭据和运行中的后台任务均被拒绝；用户 Git、仓库和历史不变。（已实现：提交 5299f71，`change_grant` 同事务吊销 Agent 公钥。未验证：需 Linux：`script/test-host-knowledge`（PostgreSQL 17 和网络命名空间部分））
- [ ] KB-14 新配对上报公钥；取消不授权；重连公钥不变。（未验证：需 Linux 上的真实 Gateway）
- [ ] KB-15 四类工作区首次升级的顺序、补收、重跑和回执丢失。（未验证：需 Linux：`script/test-host-knowledge`（PostgreSQL 17 和网络命名空间部分））
- [ ] KB-16 Web 和 iPhone 的 Connect panel 换钥；离线丢钥恢复；库 ID 不变；重复命令和迟到回报无效。（服务端已实现：提交 5299f71。未验证：客户端已合入（Web 592b539，iPhone 0293cbf）：Web 在模拟服务端的 Chromium 检查 `tests/browser/browser-knowledge.cjs` 6 项通过，`script/pnpm test` 61 项通过；iPhone 的 `script/test-ios` 退出码 0（含知识库单元和合成 Noise 夹具检查），模拟器浅色和深色截图检查无裁切；均未连接真实 PostgreSQL 服务端，不是真机验收）
- [ ] KB-18 全部：用户和 Agent 两种入口双向查重；Agent 不能因此获得用户对全局库的直写权。（未验证：需 Linux：`script/test-host-knowledge`（PostgreSQL 17 和网络命名空间部分））

## 阶段 R：发布门

- [ ] 配额数值已定，压测记录已提交；超限时用户看到明确结果。
- [ ] 删号在同一事务中删除库记录、提议、冲突、关联、索引和公钥登记，仓库目录一并删除；已连接的 Git 会话和 adapter 立即失效。
- [ ] KB-12 一致备份恢复：文本和合法引用恢复；已删账号、仓库访问和已撤销公钥不复活；无法证明撤销记录较新时全部 Agent 公钥失效。
- [ ] 日志审查：无正文、文件内容或私钥。
- [ ] Linux：`SCREENSHOTS=1 script/test`、`script/test-gateway`、`script/test-host-store`、`script/test-host-bridge`、`script/test-host-runtime`、`script/test-host-e2e` 及新增的 `script/test-host-knowledge` 在同一候选提交上通过。
- [ ] Mac：`script/test-ios`、`script/ios-build`，`python3 -B tests/ios/ios_design.py` 通过。
- [ ] 人工：Web 和 iPhone 真机、两个真实 Git 工作副本、真实 Gateway，按 KB-01 至 KB-18 复测并记录。
