# Mimir 知识库发布清单

依据 [知识库 PRD](knowledge-base-prd.md) 和 [开发计划](knowledge-base-plan.md)。以下未勾项是验收条件，不是已实现功能或工期承诺。只适用于官方 Hosted；自托管不提供此功能。勾选时在条目后补提交号、复现命令和脱敏证据。「已合并」「模拟器通过」「已部署」分开记录，不能代替真机通过。

## 阶段 0：设计与契约

- [x] D1–D12 已写入 ADR 或契约文档并经用户确认。（提交 64c3429、88adff8；用户于 2026-12-09 逐项确认，Git 端口 2222；D5 只依据 `git grep` 实测，未运行 PostgreSQL 对比，用户确认足够）
- [ ] 能力默认关闭；关闭时 Status 不宣告知识库能力，Git 入口不监听，adapter 不注册工具。（未验证：开关、Git 入口和工具都还不存在；提交 da3e639 中没有任何代码宣告 `knowledge_base_v1`。阶段 A 加入开关后补测）
- [x] 自托管 Status 的能力列表不变，`/adapter/*` 契约不变，SQLite 仍为 v8。（提交 da3e639；`script/test-noise` 退出码 0，其中 `normal_binary_serves_typed_noise_and_keeps_only_adapter_http` 断言自托管 Status 的能力列表为空；`git diff 8fafdab -- server/src/store* server/src/noise.rs hermes-adapter tests/hermes` 无改动。每个阶段须复测）
- [x] Noise 知识库类型和 `host-knowledge-v1.json` 向量已提交，`host_v1.rs` 通过。（提交 da3e639；`cargo test --locked --manifest-path server/Cargo.toml -p rothcold-noise-protocol`：host_v1 10 项通过；`script/test-noise` 退出码 0；`cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` 无警告；`cargo test --locked --bin rothcold-agent` 39 项通过。`SCREENSHOTS=1 script/test` 未运行：本机没有固定 Hermes 的 venv，且 `cargo fmt --check` 在 `server/src/main.rs`、`server/src/host_onboarding/providers.rs` 有改动前已存在的差异）
- [x] `/integration/v1/knowledge` 契约已写入 Hosted Hermes 契约文档。（提交 1346851；[Hosted Hermes 契约](host-hermes-integration.md#knowledge-base)）
- [x] `web.pen` 和 `mobile.pen` 已有知识库、待处理、配对选库、换钥状态和公钥分区的设计。（提交 7e6be6d；Web 新增 `S.K1`–`S.K10` 共 14 块画板，iPhone 新增 `I.K1`–`I.K10` 共 15 块；`python3 -B tests/ios/ios_design.py` 输出十个 Settings 分区一致；`script/ui-theme --check` 退出码 0；原有画板节点无丢失，文本、填充、变量和主题不变。已知问题：Pencil 工具把 6 个原有 Settings 索引框的宽度从 `$settings-index-max` 改成数值 210，显示不变，但不再引用该变量；没有 390 px 的 Web 窄屏画板）

## 阶段 A：私库与用户编辑

- [ ] PG 迁移 009 可从 v8 升级，重复启动不重复执行；未知版本组合拒绝启动。
- [ ] 首次升级第 1 步：每个已有工作区恰有一座空全局库，包括无 Agent 的工作区；中断重跑不增库、不清空。
- [ ] Web 和 iPhone 均有知识库入口，分开展示全局库、当前 Agent 库和未绑定的库；空库可新建文本、导入和复制 clone 地址。
- [ ] 浏览、全文检索、打开、创建、修改、移动、删除、查看差异和最近提交在两端可用；结果标明库、路径和版本。
- [ ] 显式保存一次产生一次提交；基线已变时不覆盖。三种发布状态在两端可区分。
- [ ] Settings 10 在 Web 和 iPhone 的编号与 ID 一致；只接受公钥，拒绝私钥文件；不出现 Agent 公钥管理。
- [ ] 用户个人公钥可 clone 和 push；push 后两端看到同一提交，无须手动导入。
- [ ] 推送钩子拒绝二进制、可执行模式、符号链接、子模块、越界路径和超限内容，检查推送中的全部新对象；非法推送整批拒绝，正式分支不变。
- [ ] 索引滞后时标明版本并可刷新；不显示为「没有这份资料」。
- [ ] KB-01 导入：预览准确，同名文件保留，二进制不入 Git，取消无写入，确认只产生一次提交。
- [ ] KB-02 用户 Git 往返：Web、iPhone 和本地三端一致；未授权用户不能 clone 或检索。
- [ ] KB-11 绕过 UI 的非法推送和索引延迟恢复。
- [ ] KB-17 用户公钥：个人身份可 clone 和 push；两端 Settings 无 Agent 公钥入口；误选私钥被拒。
- [ ] KB-18 用户侧：同一公钥重复新增被拒且不披露归属；并发最多一个成功；同一请求重试不新增登记。

## 阶段 B：绑定与发现

- [ ] 配对确认页提供「新建空 Agent 库」和「链接已有 Agent 库」；替换已绑定的库须显式确认；不按机器名、昵称或路径自动继承。
- [ ] 取消、超时或激活失败不改变旧绑定；激活与换绑在同一事务中完成；任一时刻至多一个有效绑定。
- [ ] 首次升级第 2 步：只为有效授权（含离线）新建并绑定空 Agent 库；断开的工作区不建；不动未绑定的旧库；可重跑。
- [ ] 用户可单独收回和恢复 Agent 的知识库访问，聊天连接保持。
- [ ] `/integration/v1/knowledge` 按 integration 令牌和当前授权代次鉴权，不要求连接或 claim；外部 cron 工作进程可读；结果带库、路径和提交号；四种空结果状态可区分；换绑或撤销后旧游标失效。
- [ ] 附件只能经正式版本中的有效引用读取；暂存、旧提交、提议分支和裸 ID 不产生读取权；移除引用后该处立即不可用。
- [ ] 新工具只在 Hosted 且服务端宣告能力时注册；旧 adapter 聊天照常。
- [ ] KB-03 重连、取消、新建和选旧库。
- [ ] KB-04 每次交付仅一份使用提示，无资料正文；原话原样保存；无任务重放；旧版 adapter 聊天正常。
- [ ] KB-05 读部分：创建者和触发来源不同的后台任务，无活跃聊天，均可读两库和有效附件；撤权后全部拒绝。
- [ ] KB-10 第二个账号、旧 Agent 和纯推送连接在 Git、adapter 和客户端三条入口均被拒绝。

## 阶段 C：可审计写入

- [ ] 只有激活、绑定和公钥登记都成功后才开放 Agent 的 Git 访问；普通重连复用已登记的密钥。
- [ ] Agent 直推全局库正式分支、标签、其他 ref、强推和删受保护 ref 均被拒绝。
- [ ] 全局提议在原对话结束或用户离线后仍保留；批准绑定所见提交和基线；合入至多一次。
- [ ] 冲突暂存由服务端确认保留后才提示用户；Agent 离线不丢稿。
- [ ] 首次升级第 3 步：库先于广播存在；离线补收；绑定失效不授权；重复投递和回执丢失不重复生成密钥或开库。
- [ ] 私钥不出现在 Mimir 服务端、Web、iPhone、协议记录、模型上下文、消息或日志中。
- [ ] KB-05 写部分：后台任务可直写自己的库；全局库未经批准不变。
- [ ] KB-06 Agent 前后台直写；push 成功但回执丢失时不虚报、不重复发布。
- [ ] KB-07 直推被拒；拒绝和批准各验一次；异步提议不依赖原聊天在线。
- [ ] KB-08 Web 和 iPhone 各独立解决一次冲突并发布；高级分支流程在用户合入前不改正式分支。
- [ ] KB-09 审批或解冲突期间再推送；并发激活和并发合入。
- [ ] KB-13 轮换后旧公钥、旧 adapter 凭据和运行中的后台任务均被拒绝；用户 Git、仓库和历史不变。
- [ ] KB-14 新配对上报公钥；取消不授权；重连公钥不变。
- [ ] KB-15 四类工作区首次升级的顺序、补收、重跑和回执丢失。
- [ ] KB-16 Web 和 iPhone 的 Connect panel 换钥；离线丢钥恢复；库 ID 不变；重复命令和迟到回报无效。
- [ ] KB-18 全部：用户和 Agent 两种入口双向查重；Agent 不能因此获得用户对全局库的直写权。

## 阶段 R：发布门

- [ ] 配额数值已定，压测记录已提交；超限时用户看到明确结果。
- [ ] 删号在同一事务中删除库记录、提议、冲突、关联、索引和公钥登记，仓库目录一并删除；已连接的 Git 会话和 adapter 立即失效。
- [ ] KB-12 一致备份恢复：文本和合法引用恢复；已删账号、仓库访问和已撤销公钥不复活；无法证明撤销记录较新时全部 Agent 公钥失效。
- [ ] 日志审查：无正文、文件内容或私钥。
- [ ] Linux：`SCREENSHOTS=1 script/test`、`script/test-gateway`、`script/test-host-store`、`script/test-host-bridge`、`script/test-host-runtime`、`script/test-host-e2e` 及新增的 `script/test-host-knowledge` 在同一候选提交上通过。
- [ ] Mac：`script/test-ios`、`script/ios-build`，`python3 -B tests/ios/ios_design.py` 通过。
- [ ] 人工：Web 和 iPhone 真机、两个真实 Git 工作副本、真实 Gateway，按 KB-01 至 KB-18 复测并记录。
