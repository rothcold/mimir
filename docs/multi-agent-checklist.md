# Mimir v0.6.0 开发与验收清单

依据 [PRD](multi-agent-prd.md)、[技术设计](multi-agent-design.md)、[Web](../designs/web.pen) 和 [iPhone](../designs/mobile.pen) 设计稿。开发验证记录见[运行手册](multi-agent-runbook.md)。未勾选表示该项尚未完成全部验收。设计文件、协议草案和示例数据不算功能通过。每项勾选时附提交、平台与版本、复现步骤、预期和实测结果、脱敏证据路径。失败写明阻塞项和复测结果。未覆盖与通过分开记录。

## Linux 验证记录，2026-12-26

代码：[4c2a4cb](https://github.com/rothcold/mimir/commit/4c2a4cb10732de46c3c855dcc46dc2d7e5f3b140)，从 `c26e1e5` 接手。Linux x86_64，PostgreSQL 17.11，Node 26.14.0，pnpm 10.33.0，Chromium 159.0.8154.112，Hermes Python 3.14.9，Connector Python 3.14.10，uv 0.13.9。仅合成数据，未用个人配置或生产账号。下面的勾选只表示列出的验证通过，不代替后面的整项签收。命令环境和平台要求见[联调手册](multi-agent-runbook.md#联调与证据)。

- [x] 存储和协议：`script/test-noise`、`script/test-host-store`、`script/test-host-bridge`、`script/test-host-runtime`。预期独立队列、原轮迟到回复、撤权与激活互斥、DM 只共享确认摘要。正常二进制和 PG 17 用例通过，详见 [Noise](../tests/noise/multi_agent.rs)、[PG](../tests/host/host_store_multi_runtime.rs) 和[配对竞态](../server/host-store/src/multi/pairing/tests.rs)。高负载下的 Hosted 超时已在独立复跑中通过。
- [x] 构建与浏览器：`script/ui-theme --check`、`python3 -B tests/ios/ios_design.py`、`SCREENSHOTS=1 script/test`、`SCREENSHOTS=1 script/test-web-host`、`HOSTED_WEB_CHECKPOINT=multi-agent SCREENSHOTS=1 script/test-web-host`。86 项 Web 单测、9 项多成员界面用例通过。默认模式的迟到回复用例先让作者离开原消息，避免作者的可见回执抢先清空读者的未读。正常构建在自托管和 Hosted 均确认私聊原文未出现在新 Thread，刷新后不重派。[浏览器流程](../tests/browser/noise-multi-agent.cjs)还验证了两个库的独立授权、取消换钥和实际换钥。明暗截图可在本机重生成：`.screenshots/web-noise/theme-*-multi-agent-*.png` 和 `.screenshots/web-hosted/theme-*-multi-agent-*.png`，后者包含 320、390、768、1240 px。
- [x] Hermes `caafe5389ae585ef77387a962aee05b1bcf17029`：`script/test-hermes-multi`、`script/test-gateway`、`script/test-gateway --multi-agent`、`script/test-hermes-connect --native-package`、`script/test-hermes-connect --handtest-package`、`script/test-hermes-compose-install`、`script/test-host-e2e`。离线安装种子的包索引过期，按脚本头部刷新固定构建依赖的元数据后两种安装均通过。[两个真实 Gateway](../tests/hermes/real_gateway_multi.py) 使用独立资料目录，在 CLI 配对后同名成员各答一次，单独撤权后另一位继续回复。模型是回环测试服务。Hosted 端到端旧路径未冒充双绑定验证。
- [x] Knowledge：`script/test-host-knowledge`、`script/test-host-e2e --knowledge` 和[多绑定 PG 测试](../server/host-store/src/knowledge/multi_tests.rs)。验证独立库、别名、提议原署名、撤权和换钥，旧请求、旧游标与旧 SSH 权限失效。原有离线恢复和删除账本用例通过。未用这些结果替代完整的多人停写回滚演练。
- [x] OpenClaw 2026.12.21：`script/test-openclaw` 通过 7 项，覆盖[原生安装、配对和故障恢复](../tests/openclaw/gateway.test.mjs)。另按[操作步骤](../openclaw-adapter/README.md#operator-flow)在隔离网络内连接正常 Mimir 服务与 Ollama `qwen3-coder:latest`，确认指定成员收到一次文字任务、Noise 返回一条匹配的正式回复、一条通知，撤权后原生插件删除失效凭据。普通脚本仍使用合成服务。
- [x] Connector：`script/test-connector` 通过 32 项。另按[本机检查](../connector/README.md#local-model-check-on-linux)分别跑 `--local-model acp` 与 `--local-model open_ai_compatible`。在独立网络内启动 Ollama 0.40.25，使用本机只读模型。ACP 使用上述 Hermes 的 `hermes acp` 和 `qwen3-coder:latest`（`06c1097efce0`），直连 Chat Completions 使用 `qwen3:8b`（`500a1f067a9f`）。两次均完成探针、配对、发送、重启、历史问答和撤权。ACP 不用 40,960 上下文的 8B 模型；本次给 Coder 配置 65,536。Gateway 使用独立资料目录，避免退出时与临时 HOME 清理竞争。真实模型未启用工具，不能据此签收审批。

仍待核验：双物理主机、真实 ACP 工具审批和拒绝、模型可选协作能力、多人完整离线恢复与逐屏验收。原生 iOS 研发和真机验证移交 Mac。保持默认关闭，不发布或迁移生产数据。

## Mac / iOS 验证记录，2026-12-26

代码：[1a3ee0b](https://github.com/rothcold/mimir/commit/1a3ee0b5ea9b39283a315bf9948ded10cbc1dbd6) 与 UI 重构 [44ce041](https://github.com/rothcold/mimir/commit/44ce041696c64dd0714328b5c9d1142e2d7e9485)，接手自 `66434d2`。Apple silicon macOS，Xcode 27.2（`27B52`），iOS 27.2 模拟器（`iPhone-17e`），Rust 1.100.1，Python 3.15.3，Web 校验使用本机 Node 26.15.1 + pnpm 10.33.0。仅合成数据，未使用个人配置、本地 `Local.xcconfig` 或生产账号。下面的勾选只表示列出的验证通过，不代替后面的整项签收。

- [x] 设计与核心协议：`script/ui-theme --check`、`python3 -B tests/ios/ios_design.py`、`cargo test --locked --manifest-path mobile/core/Cargo.toml`（15 项通过，覆盖全部 42 项请求向量、22 项响应向量、21 项非法请求向量与 8 项错误码向量）。`ios-native-tests` 以 Swift 6 `-warnings-as-errors` 编译通过，单测覆盖协议解码校验、原轮迟到回复插回、路由与附件能力检查、配对码规范化及 Inbox 分组标题。
- [x] iOS 多 Agent 联调与 UI 重构明暗模拟器：`script/test-ios-multi` 在新建的专用 `iPhone-17e`（`iOS-27-2`）模拟器上复测通过。覆盖 A2 导航（顶栏收敛为 `Inbox` + `Settings`，`Agents` 与 `Knowledge` 进根目录 push 导航）、无触屏游标条的独立 `@`/`/` 浮层、DM Handoff 摘要卡 + 独立编辑 Sheet、紧凑 68pt 非空航图、16pt 左对齐基线、语义色状态胶囊与审批主次配色。`ios-native-tests --multi-agent-live` 对接真实 `ROTHCOLD_MULTI_AGENT=1` 服务通过；Light 8 张与 Dark 9 张共 17 张截图均已核查边距、溢出、裁剪与对比度。
- [x] iOS 既有回归与 Release 构包：`SCREENSHOTS=1 script/test-ios "$simulator_id"` 在专用 `Rothcold Noise Disposable 27.2` 模拟器全量复测通过（单人 Noise、文件传输、撤销重连、时间线、分类输入框、Hosted 账号与改密、Knowledge 明暗 60 张截图与 OCR 隐私检查）。`script/ios-build --self-hosted` 通过，生成无签名 arm64 真机 Release 包与本地模拟器 Release 包并校验 `Info.plist`。
- [x] Web UI 改动复验：对审批按钮语义配色、状态指示点/胶囊与 [multi-agent.css](../web/src/assets/multi-agent.css) 4pt 间距收敛运行 `typecheck`、`lint`、`format:check`、`vite build` 与全部 86 项单测/边缘测试均通过（本机为 Node 26.15.1，固定 Node 26.14.0 下的浏览器对比度截图回归待 Linux 环境补充复跑）。

仍待核验：真机蜂窝/锁屏/通知回跳、手工 Dynamic Type 与 VoiceOver、双物理主机、真实 ACP 工具审批、模型可选协作能力与完整多人停写回滚演练。保持默认关闭，不发布或迁移生产数据。

## 0. 先冻结契约

- [x] 0.1 本次 [Linux 接入矩阵](multi-agent-runbook.md#接入矩阵)与上方验证记录。按 PRD MA-6 的四条接入路径冻结目标部署、支持矩阵、协作上限和超时阈值。每个 Backend 记录版本、认证、普通对话、会话恢复、显式沉默、点名、主动邀请、DM 交接提案、审批、附件、推送、历史来源、Knowledge 与命令能力。不能用一个实现的结果代表同协议的其他产品。
- [ ] 0.2 在共享协议和客户端解码器加入向量：旧端无能力、缺字段、所有意图、分页、重复提交、非法目标与错误。单人旧会话不得因未知字段无法读取。旧端不能误领任务或误清隐藏回复。
- [ ] 0.3 准备两个独立合成账号、两台设备、两台运行主机。A、B 为不同实例的同种 Backend，C 使用 ACP，D 使用 OpenAI Compatible API。再准备重复显示名、离线 Agent、空分类、长历史、已存档 Thread 和旧数据库。禁用生产账号、真实个人资料和私有仓库。

## 1. 成员、连接和迁移（MA-1、MA-6）

- [ ] 1.1 新库、SQLite v2/v8/v9 和 Hosted 单账号及 PG 007–011 分别升级。比较升级前后 ID、绑定、旧 Thread 归属、原始分类、时间未知值、顺序、附件、通知与读标志。无凭据用户不变成已连接。中断回滚和重跑不重复创建。无简介的旧库不从昵称回填；已手改或来源不明的非空简介在升级后首次定时刷新及手动刷新时都不被覆盖。
- [ ] 1.2 同一工作区绑定 A、B，再在另一账号复用相同名称。检查连接、`@`、推送、审批、更新、命令、头像与历史不串号。重连或撤销 A 时 B 的任务继续。伪造 Agent ID、旧代际和已撤销设备都无法读取或提交。
- [ ] 1.3 新增成员与替换成员走不同确认。取消、过期和首次激活前失败不影响旧绑定。丢批准响应查进度，丢一次性 poll 凭据重新配对，丢 connect 回执用已存凭据重连；每次核对活动代际与库。两个替换并发最多一个生效；不同目标可各自成功。只在新绑定完成正常连接并近期轮询成功时显示在线。
- [ ] 1.4 修改 Username、重名 Display Name、头像和简介；检验历史署名、旧 Mention、链接及 DM 身份。周期更新与手动编辑竞态不得丢用户修改。切换默认成员后只有新建选择变化。
- [ ] 1.4a 用户手改简介后触发自动更新。核对只有用户能看见候选，其他 Agent 仍读原文。分别验证关闭、保留原文、选择建议后不保存、保存建议。模拟两端同时编辑、旧候选迟到和换绑。过期结果不能覆盖新正文，采用建议后下一次更新仍须用户决定。
- [ ] 1.4b 在可控时钟下验证首次生成、未满 7 天、到期刷新、离线跨周期和重连。Web 与 iPhone 的 `Refresh bio` 都可主动刷新；同时触发只生成一次。手改后两条路径都只能提供候选，失败保留原文，不产生聊天消息。
- [ ] 1.5 切换 A 的 Backend。保留 A 的资料、默认选择、Thread、DM、Library 和历史。激活后旧密钥、旧连接和旧审批不得生效。已完成任务的回复、Activity 和读状态不变；旧任务不转交、不重跑。不得迁移本地凭据、记忆或 Skills。
- [ ] 1.5a 在 A 的不同 Thread 和 DM 分别建立 `queued`、`reserved`、`accepted`（含待审批）和 `unknown` 投递。逐项验证任一未处理时均不能激活。未领取项只在用户确认后取消；已领取项等待完成或手动停止等待；结果仍未知时须显式释放。取消与领取竞争时只允许一个成功，不能凭过期确认释放已领取项。B 的任务照常进行，也不阻止 A 换绑。
- [ ] 1.5b 批准后、首次正常连接前向 A 发送新任务。入队先提交时激活被拦截，旧连接和库授权不变，处理完再激活；激活先提交时新任务只进入新代际。验证旧代际迟到 final 在激活前只补已释放项，激活后被拒绝。
- [ ] 1.6 Disconnect 后旧连接和凭据失效，B 不受影响。重新授权 A 后核对原 ID、资料、DM、成员关系、历史和专属库均保留，没有第二个 A 或第二个 DM。
- [ ] 1.7 Archive 后 A 从日常目录和选人入口隐藏。用普通消息、`@all`、旧草稿点名和其他 Agent 邀请验证 A 不接收新任务。原 Thread 和分类不被归档。恢复后 ID、历史和库不变，不补发归档期间的工作。核对只有一名有效成员时按单人路由，无有效成员时保留草稿并拒绝发送。
- [ ] 1.8 分别删除默认和非默认 Agent，核对只清空匹配的默认项。旧 ID 不能恢复、重连或接收任务。Web 与 iPhone 的历史保留原头像、名称、署名和 `Deleted agent` 标记，DM 只读，专属库未绑定且用户可管理。新建同名成员不继承历史身份或访问权。
- [ ] 1.9 删除同时参与多人和单人 Thread 的 A。多人会话其余成员可继续工作；零成员会话在目录和原链接仍可读，旧设备发送也被拒绝。添加 B 后恢复发送，历史和已读状态不变，不自动补入默认 Agent。
- [ ] 1.9a 从成员列表移除最后一位 Agent。先核对本 Thread 的未完成任务，确认后只读，保留原分类、链接、署名和 Activity，DM 和其他会话不变。另一端的旧草稿不能越过只读限制。手动添加有效成员后才可恢复发送，不能重派旧任务。
- [ ] 1.10 在 A 的两个 Thread 和 DM 同时留有排队、执行中和结果未知的任务，分别测试 Disconnect、Archive、Delete。任一未处理时阻止操作。取消、等待完成或明确释放后重新核对；若确认期间新增投递或领取成功，旧确认不能越过检查。B 不受影响。
- [ ] 1.11 只从 T 移除 A：仅 T 内 A 的未完成项阻止移除。处理后，即使 A 在另一会话或 B 在 T 仍有任务也可移除。重新加入时验证原已释放投递不重跑、不阻塞新任务。
- [ ] 1.12 在主机离线且任务未完成时紧急撤销 A 的凭据。旧代际和候选不能重连、读取、审批、推送或补交 final，B 的连接正常。用户可独立取消残留排队项、释放未知项。重新授权被未处理任务拦截、失败或取消时，旧连接、凭据和库访问仍失效；新授权不能领取旧任务。重复撤权请求不得影响后续新代际。

## 2. 消息、并发和工作栏（MA-2、MA-3、MA-5）

- [ ] 2.1 验证单人普通发言直接回复；多人未点名且 A/B/C 均支持自主判断时，各判断一次。用投递记录和运行器计数核对，不能只数页面上的气泡。切换默认 Agent 不改变任何一次触发集合。
- [ ] 2.1a 仅 A 支持判断，B/C 为 `Mention only`。普通群聊仅 A 判断，B/C 无投递、无模型调用。A 主动沉默时只提示一次。用户 `@B`、用户 `@all`、A 明确点名 B 分别只触发 B、全体、B 直接回应。B 在 DM 和单成员 Thread 中无需点名。Web 和 iPhone 展示一致的能力与离线标识。
- [ ] 2.1b B/C 均为 `Mention only`。在新建多人 Thread 和已有多人 Thread 中未点名就发送，自动展开 `@` 选择器并提示 `Mention an agent or use @all to send.`。关闭选择器后草稿和附件仍在。客户端与服务端均不得创建空 Thread、写入消息、分派任务、调用模型或显示 `No agents responded`。选择 B 或 `@all` 后须再次明确发送，分别只触发 B 或触发 B/C。
- [ ] 2.2 用户 `@B` 时 A/C 调用数为零；`@B @B @C` 只触发 B/C 各一次；用户 `@all` 只要求当前成员回复。取消、粘贴、引用、代码块、输入法确认和同名文本均不触发。成员变化后重试同一消息不扩散到新成员。
- [ ] 2.2a 在 Web 和 iPhone 输入 `/`，仅列出当前参与者的有效命令。Atlas 和 Engineer 各有 `/model` 时分组保留两项。选 Atlas 只补全 `@atlas /model`，不发送；填写参数并发送后仅 Atlas 收到命令与参数，Engineer 无判断或执行调用。覆盖 `Mention only` 成员、键盘、触控、中文输入法和 Escape。
- [ ] 2.2b 手输或粘贴 `/model` 且没有唯一的结构化命令目标时保留草稿并要求重选，不广播。选择命令后移除目标成员、更换其 Backend、使目录过期或改为多目标，分别验证发送被拦截，草稿和附件保留，不改投同名命令，不广播。重新选择有效命令后只投递一次。
- [ ] 2.3 A 正常回复不触发任何其他人。A 明确邀请并点名 D 时只触发 D，无用户确认；D 可读加入前的完整分页历史。重复委派不重复入队。提交前目标归档或邀请权失效时保留合法正文，拒绝整项委派并提示，不能只邀请部分成员。A/B 循环点名在上限停止，自我点名、Agent 广播和过期能力被拒绝。
- [ ] 2.3a 用户邀请和 Agent 自主邀请分别走一遍。任务结束、两端重开、主机重连和换绑后，受邀者仍可参与后续轮次。拒绝 Agent 移除他人。用户移除后原有消息、署名、Activity 和其他 Thread 的参与关系不变；旧历史游标及附件读取不能继续，后续普通提问和 `@all` 不再触发被移除者。
- [ ] 2.4 三位并行工作，其中一位先完成。输入框上方的折叠状态仍展示另两位和待审批数；展开可核对各自步骤。已完成的正式回复立即显示，Activity 默认折叠。时间线无生成中占位，最后一项结束后工作栏消失。
- [ ] 2.5 两个 Agent 使用相同的步骤 ID 和不同选项请求审批。错配、重复、过期、断线后重放、来自 Agent 的代答都无效；用户选择只作用于原请求。恢复历史不能恢复可点击的旧决定。
- [ ] 2.6 全部显式沉默时只出现一次 `No agents responded`，无通知或未读。部分沉默、离线、超时、错误和执行未知均不触发全员沉默提示。场景覆盖重启、后台切前台及两端同时打开。
- [ ] 2.7 同一 `(chat_id, agent_id)` 两个消费者竞争，只能有一个领取队首，不能并行领取下一项。模拟领取后断线、重连和重启，`unknown` 只阻塞该队列；同一 Agent 在另一会话、同一会话的其他 Agent 均可继续。原授权 final 直接解阻；按 ID 显式释放后再收迟到 final 只补原轮，不覆盖新回复，不触发后续委派。相同回执幂等，冲突内容被拒绝。
- [ ] 2.7a 在 SQLite 和 Hosted PG 重放同一场景：第 1 轮 A 长任务或待审批、B 已答、C 离线。第 2 轮用户点名 A/B，B 可以立即领取并完成，A 必须等待自己的第 1 轮。C 恢复后只领取第 1 轮。工作栏保留各自的来源与排队状态，跨轮完成不串回复、审批、未读或沉默提示。
- [ ] 2.7b 用户对 D 的消息已经排队，随后 B 的 final 点名 D。D 先处理已入队的用户消息，再处理委派，不等待其他成员。重复提交 B 的 final 不新增投递。
- [ ] 2.8 同轮多条回复和 push 跨页，改变旧轮后按修订增量刷新。比较用户消息、正式回复与 Inbox 顺序，验证活动排序、前台逐条回执、First unread、显式全读、已存档链接、初次提醒不重放。沉默、工具更新与元事件不抬升会话。
- [ ] 2.9 只有获选的首轮收件人可取标题任务。未点名、移除、旧代际均不能取。普通会话内工具创建具名空 Thread 只加入已鉴权创建者；首发前无轮次、通知或标题任务。普通和 push-only 连接对自己会话的有效推送成功，对他人 DM、未加入或被移除的 Thread 均失败。

## 3. DM 与摘要交接（MA-2、MA-4）

- [ ] 3.1 两台设备同时点同一 Agent 的 Message，只出现一个永久 DM。无 Category，不进入分类和 Agent 的分类列表。置顶、折叠、隐藏再打开、重命名与换绑不丢历史。未置顶按最近消息倒序，DM 未读计入 Inbox。
- [ ] 3.2 用户点名第三人、Agent 主动邀请各做一次。确认前第三方调用为零、无新 Thread；卡片展示推荐分类和摘要。取消、失效、失败或退出后原 DM 保持一对一。无有效分类时给出可操作提示。用 DM 上下文请求 `mimir_workspace.create_thread` 及直接委派均被拒绝。
- [ ] 3.2a 关闭 A 的交接提案能力，在 DM 点名 B。显示手填卡片，不调用模型或转发原文。标题、摘要为空或仅含空白、分类未选或失效时不能创建。取消后仍是原 DM，B 无调用。临时离线不改写已声明能力。
- [ ] 3.2b 手填标题、摘要并选择分类，确认后核对用户署名、无摘要未读、无 DM 原文或回读入口。仅受邀者各收到一次 `direct`，原 DM 对象留在 Thread 但不被触发。手填和自动提案都须通过 3.3–3.4 的并发、恢复和权限用例。
- [ ] 3.3 在 A 的 DM 修改分类、参与者、标题和摘要。点一次 `Create thread`，确认成功后发起端立即进入新 Thread，无需等回复或再点链接；其他设备不跳转。只在最终分类出现一个新 Thread，标题不被自动覆盖。DM 保留入口。用仅在 DM 出现的标记检查新会话、历史查询、模型输入、附件和日志，不得夹带原文或反向读取授权。
- [ ] 3.3a 尝试移除 A、只保留 A 或重复选择 A。界面阻止提交，服务端也拒绝无效请求。分别邀请 B 和邀请 B/C 两组，确认每位受邀者各收到一次 `direct`，A 没有首轮投递，无人收到 `decide`。摘要中出现的 `@D` 不触发 D。让 C 为 `Mention only`，核对它仍收到首轮直接请求，后续无点名时仅支持自主判断的成员（含具备该能力的 A）参与判断。
- [ ] 3.3b 在首个回复到达前检查摘要署名和确认标记。摘要不生成 Inbox 条目、未读、系统提醒或已读回执。第一条真实回复成为首个未读；打开创建记录不重复投递。
- [ ] 3.3c 自动和手填卡片都可切到 `New category`。填写新名称再取消，验证没有空分类；提交重名或无效名称保留草稿，不自动合并。成功时仅新增一个分类和一个 Thread，自动进入正确分类下的新会话。模拟写入失败、跨端同时确认、回执丢失后查状态和重复提交，核对无孤立分类或重复首轮，返回原 DM 后仍可打开创建记录。
- [ ] 3.4 Web 和 iPhone 同时确认同一版本：内容相同返回同一 Thread；标题、分类、成员或摘要不同则只有一方成功，另一方收到冲突。交叉测试跨端竞争和丢回执：本端查到另一端以不同内容成功时应提示冲突，不跳转。再测主动离开后迟到的成功回执不抢走当前页面、取消与确认竞争、分类存档、目标移除和候选过期。核对唯一创建结果或明确冲突，无孤立 placement、成员、通知或重复投递。

## 4. Connector、原生 Adapter 和知识库（MA-6、MA-7）

- [ ] 4.1 无桌面服务器全程仅用 CLI 安装、配对、配置、运行、看状态、重启、撤销。两台机器同账号，其中一台运行多个成员。断网重连不重发不确定任务。进程参数、一般配置导出、消息、日志和截图不含凭据。不能以 Desktop 作为前提。
- [ ] 4.2 固定一款真实 ACP Agent 和一个 OpenAI Compatible API 服务分别验收。前者验证会话边界和权限交互，后者在未安装第三方 Agent 时完成模型调用与历史读取。按各自声明验证拒绝审批、明确沉默或 `Mention only`、工具失败、取消与无恢复能力。仅模拟响应不足以宣称支持。
- [ ] 4.2a 缺普通对话能力时拒绝接入。逐项关闭可选能力：无邀请能力仍能被邀请但不能拉人；无历史接口时由 Connector 提供已授权的跨页上下文；无审批能力不执行需审批操作；无 Knowledge 权限不能访问库但用户数据保留；无命令能力不展示该成员的命令。
- [ ] 4.2b 重连时失去判断能力、换绑时能力变化、设备使用旧能力列表各测一次。已入队的判断任务不能变成直接回复或沉默，重试不重新选人。新消息按当前有效能力路由，不复用旧连接的审批、知识权限和命令目录。
- [ ] 4.3 保留原 Hermes 的新装配对、任务提交、推送、未知恢复、审批和标题回归。独立验收 OpenClaw 原生 Adapter 的安装、配对、收发、恢复和撤销，不得借用 Hermes 的授权或测试结果。未通过者不展示可连接入口，旧版不能伪装为兼容实现。
- [ ] 4.4 在启用 Knowledge 的 Hosted 上，A、B 同时各有独立库。分别经 Adapter、Git、后台任务、搜索、游标和附件验证只能访问自身库与授权全局库。全局提议批准前他人不可见，批准后可读。个人用户仍能管理所有库。
- [ ] 4.5 轮换 A 密钥、撤销其知识权限、切换 Backend，覆盖复用的 SSH 连接、旧游标和迟到换钥结果。保留库 UUID、Git 别名和未决提议原作者；B 不受影响。自托管和关闭 Knowledge 的 Hosted 不出现入口或伪库。

## 5. Meridian 设计和客户端

- [ ] 5.1 按 [MA01–MA38](multi-agent-prd.md#设计索引) 逐屏对照 Web 桌面、窄屏、iPhone 的 Light/Dark。检查列表边距、重名长名、长摘要、空态、错误、焦点、非颜色提示、触控区域和文字对比度。真实运行截图与设计预览分开存档。
- [ ] 5.1a 对照 MA03b、MA07b、MA14–MA24：候选简介采用前不得发布，键盘打开仍能辨认定向目标，离线和仅点名分别标注。换绑显示可核对的公开码和未完成项，取消排队与停止等待各自关联原消息。移除确认说明成员不会自动退出、历史保留。核对已删除 DM 和零成员 Thread 的不同后续操作。
- [ ] 5.1b 对照 MA25–MA28，在窄屏和 iPhone 软键盘打开时验证菜单限高、内部滚动、焦点与草稿保留。删除确认须明确不可撤销、受影响的 DM、历史、库及尚未处理的任务数。MA28 只覆盖零任务；有未完成任务时按 1.10–1.12 验收。
- [ ] 5.1c 对照 MA29–MA34，验证全局任务清单与单 Thread 清单的范围提示、紧急撤权入口与后果说明、手填卡的必填字段和首轮目标，以及新 Thread 中的用户署名。
- [ ] 5.1d 对照 MA03、MA04b 和 MA35–MA38，检查 7 天周期和手动刷新、四种接入选项、移除最后一人的只读提示、内联新建分类和成功后的自动导航。分别验证未通过验收的接入方式不出现在实际产品中。
- [ ] 5.2 Web 在 320、390、平板和桌面宽度测试，切换侧栏、抽屉、目录、Inbox、资料页和链接。选错人后可取消，清空参与者不误发。菜单支持键盘导航、Escape、触控和中文 IME；保留 `/`、附件和断线草稿。
- [ ] 5.3 iPhone 在键盘打开时验首条与回复两个入口、成员 sheet、工作栏、审批、返回手势和长列表位置。验证 Dynamic Type、VoiceOver、前后台切换、离线重连和设备撤销。真机蜂窝、锁屏和通知回跳单独签收，模拟器不能替代。

## 6. 开发顺序与发布证据

- [ ] 6.1 合入顺序：协议向量与开关 → 数据迁移与单人成员等价性 → 多投递及 Adapter → DM 交接与知识绑定 → CLI 双路径 → Web/iPhone → 联合回归。每步保持关闭新能力时的旧流程，跨端兼容完成前不开放多人写入。
- [ ] 6.2 将以上用例接入现有入口或新增项目脚本。存储和协议：`script/test-noise`、`script/test-host-store`、`script/test-host-bridge`、`script/test-host-runtime`。Hermes：`script/test-gateway`、`script/test-hermes-connect --native-package`、`script/test-host-e2e`。知识：`script/test-host-knowledge`、`script/test-host-e2e --knowledge`。按各脚本平台要求执行。
- [ ] 6.3 `script/ui-theme --check`、`python3 -B tests/ios/ios_design.py`、`SCREENSHOTS=1 script/test`、`SCREENSHOTS=1 script/test-web-host`、`SCREENSHOTS=1 script/test-ios "$simulator_id"` 与 `script/ios-build`。使用新建的专用模拟器；实际支持矩阵另附真实 Backend 与真机记录。Linux 与 Mac iOS 模拟器/构包结果见上方记录，真机与双主机仍待签收。
- [ ] 6.4 在合成数据上完成停写备份、失败升级、离线还原、删除账本、密钥失效与回滚演练。记录恢复后每个身份和会话是否一致。跨账号错发、重复执行、越权、丢历史、误审批或 DM 原文外泄任一发生均阻止发布。版本标签、部署和 Desktop 不属于本次设计交付。
