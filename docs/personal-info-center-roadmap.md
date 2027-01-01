# Mimir 长期规划：AI 时代个人信息中心路线图

状态：已确认长期产品方向，待分期推进。基线版本为 `v0.6.2`。本文定义架构原则、功能边界与阶段划分，不代表以下能力已在现有客户端或服务端实现。

配套产品需求：

- [v0.7.0 PRD：信息中心底座、全文检索与提醒基建](v0.7.0-foundation-prd.md)
- [v0.8.0 PRD：统一收集箱、多 Agent 权限与内置 ToDo](v0.8.0-capture-todo-prd.md)
- [v0.9.0 PRD：内置日历、外部日历镜像与今日决策视图](v0.9.0-calendar-today-prd.md)
- [v1.0.0 PRD：官方 Host 个人信息中心正式版发布门禁](v1.0.0-release-prd.md)

现有基础文档：

- [Mimir 知识库 PRD](knowledge-base-prd.md)
- [Mimir v0.6.0 多 Agent PRD](multi-agent-prd.md)
- [Mimir v1.0.0 官方 Host 开发计划](rothcold-agent-v1.0.0-host-plan.md)与[发布清单](rothcold-agent-v1.0.0-host-checklist.md)
- [ADR 0001：原生移动端技术栈](adr/0001-mobile-native-stack.md)、[ADR 0002：Noise 客户端传输](adr/0002-noise-client-transport.md)、[ADR 0003：知识库 Git 入口](adr/0003-knowledge-git-entry.md)

## 产品定位与已有基础

Mimir 的长期目标是成为单人私有、数据自主、多 Agent 原生协作的个人信息中心。人负责定方向、拍板决策与管理隐私边界；多个 Agent 在受控授权下负责收集、整理、检索、提议变更与执行受托任务。

截至 `v0.6.2`，Mimir 已具备两块核心地基：

1. 对话与多 Agent 协作层：Noise v1 客户端通道、Web 与 iPhone 原生端、Threads/Categories、Inbox、单次实时执行审批（Live Approval），以及 `v0.6.0` 多 Agent 预览（DM、多人 Thread、定向点名与 Connector CLI）。
2. 精炼知识层（Official Hosted 专属）：基于私有 Git 仓库的用户全局库与 Agent 专属库、Mimir 托管私有附件引用、全局知识提议审批与双端冲突解决。

本次长期规划补齐“捕获、检索、待办、日程、今日决策”闭环作为 `v1.0.0` 正式版的核心形态，并在 `v1.1+` 逐步收编结构化个人记录、长期记忆与语义召回、原生项目/监控控制面以及 macOS 原生桌面端。

## 已决定的架构边界

1. 部署范围：与知识库保持一致，个人信息中心新增模块全部面向 Official Hosted（PostgreSQL 17），不同步在自托管 SQLite 上维护双份存储、索引和同步逻辑。自托管单二进制保留现有对话与多 Agent 回归，不退化。
2. 事实来源切分：高频事务型数据（对话、多 Agent 状态、收集箱、ToDo、Calendar、异步提案、外部日历同步状态）以 PostgreSQL 17 为唯一事实来源，并保留开放标准导出与协议互操作（ICS/CalDAV、JSON/Markdown）；长文本与轻量结构化个人记录（知识库文档、远期结构化集合）以私有 Git 仓库为事实来源。
3. 传输与隔离边界：Web 与原生客户端的所有新业务操作继续走验证过的 Noise v1 协议（[ADR 0002](adr/0002-noise-client-transport.md)），不新增通用业务 HTTP 接口。唯一面向外部日历客户端开放的只读入口是按日历签发高熵令牌的私有 ICS/CalDAV 订阅，不包含聊天、待办或账号管理权限。
4. 服务端无模型依赖：Mimir 服务端不内置大模型或 ASR/Whisper 推理节点。语音捕获走端侧系统听写或作为原始音频附件交给授权 Agent 异步转写；分拣建议、任务拆分与日程起草由已连接的 Agent 经集成接口提交提案。

## 跨模块统一原则

1. 两层多 Agent 权限模型：所有模块（知识库、收集箱、ToDo、Calendar 及远期集合、记忆）共用一套鉴权体系。第一层为按 Agent 配置的模块档位（`none`、`read`、`propose`，ToDo 额外提供 `update_assigned`）；第二层为隐私域标签（如私密、财务、健康、家庭），默认对全部 Agent 拒绝，须逐 Agent 显式放行。
2. 异步提案与实时审批严格分离：知识库全局提议、收集箱分拣、ToDo 新建/修改与 Calendar 日程提案统一收口到异步提案引擎（支持离线留存、差异对比、目标版本 compare-and-swap，汇总于 Today）。实时命令执行审批（Live Approval）继续严格限定在原 Thread 内单次有效，断线或过期不可重放，两者绝不混用协议或交互。
3. 零隐式推理花销：在 ToDo 中把任务指派给 Agent 只记录归属与状态，不自动唤醒模型或产生费用。必须由用户在任务上显式启动关联 Thread/DM，或经已批准的预算/工作流派发。
4. 可重建的跨模块全文索引：Rust 服务端内嵌支持中英文分词的派生全文索引（如 Tantivy 类引擎），按账号物理隔离目录，统一索引 PG 实体与 Git 知识库正式提交。索引可随时从 PG 与 Git 重建，查询结果返回前必须由 PG 实时复核当前账号与 Agent 权限。
5. 静态凭据加密与后台工作池隔离：引入统一账号级 AEAD 静态凭据加密层（运维主密钥 + 版本号轮换 + 绑定 `account_id` 与用途的 AAD，接入账号删除账本），统一保护 APNs Token、CalDAV 凭据与 Google OAuth Token。所有外部网络同步、全文索引写入与推送投递运行在独立于 `hosted-workspace` 串行 PG 线程的后台工作池，显式暴露同步延迟或失败，绝不阻塞实时对话。
6. 三级通知纪律：时间敏感的日程与待办提醒由 iPhone 本地 `UNUserNotificationCenter` 按已同步数据本地排程，断网可响；紧急告警与待拍板的 Live Approval 走无明文内容 APNs 唤醒；非紧急异步提案与重要级监控变更不发即时推送，统一汇总进 Today 与固定本地时间（如 09:00）每日简报，无变动保持静默。
7. 导航收敛：Web 主导航收敛为 `Today`、`Inbox`、`Threads`、`Plan`（内切 ToDo 与 Calendar）、`Knowledge`，顶栏承载全局 `Capture`、全局搜索、`Agents` 与 `Settings`；iPhone 升级为底部主导航（`Today`、`Threads`、`Plan`、`Knowledge`）加全局快捷 `Capture`，`Inbox`、`Agents`、`Settings` 留在顶栏或 Today 聚合入口。

## 明确不做与暂缓项

明确不做：

- 完整邮件客户端（不托管邮箱、不做收发信与复杂邮件线程；如未来需要从邮件提取线索，留在 Agent 侧单向读取与提议）。
- ToDo 外部双向同步（不接 Apple Reminders 或第三方任务平台，ToDo 保持为 Mimir 纯内置应用）。
- 团队多人协作、共享工作区、企业级权限角色或 Notion 式通用关系数据库。
- Mimir 服务端内置外部爬虫/聚合器（RSS、Newsletter、GitHub 等非日历来源继续留在 Hermes/Agent 侧，按信息监控与知识捕获工作流经授权接口推送）。

暂缓评估（待 `v1.0.0` 日常使用验证需求强度后再立项）：

- 独立稍后阅读产品与大规模 PDF/图片 OCR 文件资料室（先由收集箱附件和知识库附件引用覆盖基础场景）。
- iOS 本机 EventKit 桥接（首期由服务端通用 CalDAV 覆盖 iCloud 及主流 CalDAV 服务；若后续存在无法通过 CalDAV 访问的本机专属日历强需求再评估补充）。
- Android 原生客户端与 FCM（继续按 [ADR 0001](adr/0001-mobile-native-stack.md) 延后至 `v1.0.0` 之后）。

## 阶段路线图总览

| 版本    | 阶段定位                 | 核心交付物                                                                                   | 配套文档                                                                                                                                      |
| :------ | :----------------------- | :------------------------------------------------------------------------------------------- | :-------------------------------------------------------------------------------------------------------------------------------------------- |
| v0.7.0  | 底座与安全/并发基建      | AEAD 凭据加密层、独立后台工作池、M4 无明文 APNs 与 iOS 本地通知框架、统一实体引用、全文检索  | [v0.7.0 PRD](v0.7.0-foundation-prd.md)                                                                                                        |
| v0.8.0  | 捕获、统一权限与内置待办 | 两层多 Agent 权限、统一异步提案引擎、离线收集箱与 iOS Share Extension、纯内置 ToDo           | [v0.8.0 PRD](v0.8.0-capture-todo-prd.md)                                                                                                      |
| v0.9.0  | 日历、外部镜像与今日视图 | 内置 Calendar 与私有 ICS/CalDAV 导出、Apple/Google 日历只读镜像、Today 视图、双端导航收敛    | [v0.9.0 PRD](v0.9.0-calendar-today-prd.md)                                                                                                    |
| v1.0.0  | 官方 Host 正式版发布门禁 | 原 M0-M5 门禁收口并覆盖全量新模块（删号账本、配额清理、备份恢复演练、域名/Bundle ID、真机）  | [v1.0.0 PRD](v1.0.0-release-prd.md)                                                                                                           |
| v1.1    | 日历写回与轻量结构化集合 | 外部 Apple/Google 日历双向写回；Git Markdown Frontmatter 校验与派生索引（Personal CRM/订阅） | 待 v1.0.0 后立项                                                                                                                              |
| v1.2    | 原生长期记忆与语义召回   | Freshness 复核、一键遗忘指纹、按隐私域语义检索，正式替代外部 Nowledge Mem                    | 承接知识捕获与记忆召回工作流                                                                                                                  |
| v1.3    | 原生项目与监控控制面     | Objectives 与 Watches 权威数据迁入 Hosted PG，原生面板管理进度、预算、基线与覆盖缺口         | 承接开发监督与信息监控工作流                                                                                                                  |
| v1.4    | macOS 原生桌面端         | SwiftUI + AppKit 复用 `mobile/core/`，提供全局快捷捕获、菜单栏议程、离线搜索与 Agent 管理    | 延续 [multi-agent-prd.md](multi-agent-prd.md) 预留                                                                                            |

## 远期扩展（v1.1 到 v1.4）关键约束

为避免 `v0.7.0` 到 `v1.0.0` 的实现给远期阶段埋下返工，以下约束须在前四期提前预留接口：

1. `v1.1` 外部日历双向写回与轻量结构化集合：`v0.9.0` 的外部日历表结构须保留远端 ETag/SyncToken、外部 UID 与只读标志位；`v0.7.0` 的全文索引与实体引用协议须预留“结构化集合记录”实体类型，便于后续基于 Git Frontmatter 派生索引。
2. `v1.2` 原生长期记忆与语义召回：`v0.7.0` 的实体引用协议须兼容跨路径迁移不变的永久 Finding ID；`v0.8.0` 的敏感隐私域标签体系须可直接作用于召回过滤与遗忘指纹匹配，保证撤销或遗忘后不因缓存延迟泄露摘要。
3. `v1.3` 原生 Objectives 与 Watches 控制面板：`v0.8.0` 的 ToDo 项目归组与 Agent 指派引用应保持轻量可挂载，以便未来将 Objective 挂载到一组 Thread、知识文档、ToDo 和 Calendar 里程碑之上；权威记录从 Hermes 私有 SQLite 迁移到 Hosted PG 后，Hermes 与其他 Agent 均以执行器身份经集成接口汇报。
4. `v1.4` macOS 原生桌面端：客户端协议与本地离线缓存逻辑继续沉淀在共享的 Rust `mobile/core/`（经 UniFFI 暴露给 Swift），避免把核心协议状态机写死在 iOS 专属视图层，从而支持未来 macOS SwiftUI/AppKit 客户端直接复用。

## 版本推进纪律

1. 每个里程碑按“PRD 确认 -> 技术设计与协议向量 -> 服务端/适配器/Web/iPhone 实现 -> 隔离集成与真机检查”闭环推进，不在单次发布中混入未验证的下一阶段能力。
2. `v0.7.0` 到 `v0.9.0` 的新功能在 Official Hosted 上继续通过显式能力位（Noise capability 与服务端开关）灰度启用，未完成 `v1.0.0` 全部门禁前不作为公开生产承诺。
3. 每次新增存储表、外部凭据类型或派生索引时，必须同步补齐账号删除账本（Deletion Ledger）与备份恢复演练的覆盖范围，不把安全与恢复欠账留到 `v1.0.0` 集中返工。
