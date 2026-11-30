# 官方 Host：M0–M2 开发与复测台账

范围见[开发计划](rothcold-agent-v1.0.0-host-plan.md)。从 `v0.4.0` 分出 `integration/host-m0-m2`。M3 不启动。此分支不升级已有的 v0.4.0 服务，不读个人工作区；手测另起空 PostgreSQL 实例，使用独立凭据与 Noise 身份。

| 工作包 | 依赖 | 状态 | 交付证据 |
| :----- | :--- | :--- | :------- |
| M0 官方端点、身份、类型与预算 | v0.4.0 | 端点与协议向量已独立复验，轮换/预算已记录 | `ffc6bfd`；`cargo test --locked --manifest-path server/Cargo.toml -p rothcold-noise-protocol --test host_v1`、`script/test-host-m0` 通过。隔离网络同一构建、两种地址、错 pin 后零凭据。见[手册与估算](host-m0-runbook.md)；预算不是实测账单。 |
| M1/M2 PostgreSQL 单工作区存储 | v0.4.0 | 数据层已独立复验；不代替 M1/M2 验收 | `1ec86e0` 已修原连接迟到 final 和保留 `released`；集成树 `7982c16` 上 `script/test-host-store` 7/7 通过（真实 PG 17），含轮换、并发、设备、历史和资料。 |
| M1 出站 Hermes adapter | v0.4.0 | 真实 Gateway 与 Host 已联通 | `4cfd83c`：`script/test-host-e2e` 在两个隔离网络用正常二进制、PG 17 和真实 Hermes Gateway 完成任务、离线 FIFO、迟到 final、撤销、重绑、主动通知幂等。`20411c1` 修复旧 final 被当作新推送的回归。用户操作在本次由 Native 驱动，Web 首尾另验。 |
| M1 Host 入口、账号与 Web 授权闭环 | M0 契约和 PG、adapter | 正常二进制与官方 Web 授权已复验；待真实 Gateway 串联 | `4735804`：`script/test-host-runtime` 通过，`script/test-host-bridge` 四项通过，`script/test-web-hosted` 完整模式通过登录、恢复、签发/重绑/撤销。尚不能代替同一工作区内真实 Gateway 首尾联测。 |
| M2 最新页、增量、Web 缓存及原生向量 | M0/M1 | Linux Chromium 的长历史和授权已复验；其他路径另验 | `4735804`：真实 PG 与 Chromium，48/128 轮首次显示分别为 40/50 ms（本次单样本，分别发 2/3 个含并发读取的 Noise 记录）；发送后自己的消息 55 ms 可见。旧页插入、热切换及撤销通过。桌面与手机宽度截图已审；非真机或 SLA。 |
| M2 iPhone | Linux 契约冻结、Mac 接手 | 待 Mac 开发/真机验收 | Linux 不代签通过；记录所用提交及设备 |
| 独立手测环境 | Linux 各项验收 | 一次性启停演练已通过；长期手测实例未启动 | `56393c8`：严格 TLS/WSS、独立账号、未签发集成、停止后完整备份、重启同一 pin/账号/分类，以及清理仅本次临时实例均已复验。见[手测手册](host-handtest.md)。 |

当前并行工作从 `73800ab` 起步，分支为 `feat/host-contract`、`feat/host-pg-store`、`feat/host-hermes`、`feat/host-web`；worktree 位于 `../rothcold-host-development/`。对应 Pi workflow：`c8a330cc-2c28-456d-ae76-3194011eee26`。续接时核对 workflow、子任务及各分支状态，不重复派工。接口基线 `7cc0072` 已纳入共享类型、PG 存储检查点 `b0ec582` 和 adapter 契约 `a2d4b55`，不是运行时验收。后续接线 worktree 为 `runtime`（Noise/账号/CLI）和 `bridge`（PG 运行状态与集成路由），对应 workflow `97b20d0a-89e1-42bc-948b-567728573115`。必须实测已接线的正常二进制，不能用 mock 接口替代。

接续任务：真实 Hermes ↔ PG Host 联测 `7ccd3c08-24e4-4e5f-b421-ab89996abe1c`；独立手测环境脚本 `76bfb309-d5e2-4cef-b374-5c9eaf65cc1f`。Docker 日志参数与 TLS 证书扩展问题已经修正；`56393c8/rehearsal.log` 是修正后完整启停演练。当前两项收尾：真实 Chromium 首次签发 → Hermes 执行 → 同一浏览器显示 final（`1a2cfa60-b2eb-4d5e-b5fb-671cbe4827be`），以及浏览器 Rust codec 的密码缓冲清理（`718b6266-8e73-4713-a397-1b6df869d474`）。主 agent 的脱敏复验日志在 `.tools/host-integration-checks/`（`4735804/{runtime,bridge,web}.log` 及 `component.ok`）；`8151509/` 含该检查点构建的正常服务端、原生测试驱动与校验和，供一次性联测使用，不是手测实例。

## 接口对齐记录（开发中，非上线声明）

- Web 对浏览器仍提供同源 `/noise/<id>` WSS 和原 CSP。官方模式可由管理员配置固定的、校验证书和主机名的 TLS 上游；不接收浏览器提供的目标 URL、不跟随重定向、不透传 cookie/认证头。端点映射变化使设备与缓存作用域失效。自托管回环路径保留。
- 客户端只在已验证 pin 的 Noise `Status` 中读取可选 `capabilities`；缺失表示旧 v1。标识为 `hosted_account_v1`、`hermes_integration_v1`、`history_window_v1`，仅在对应路径可用时声明。官方配置缺少所需能力时停止，不改用 owner token。
- Hermes 使用官方集成 HTTPS origin 和独立令牌。`POST /integration/v1/connect` 返回 `connection`，后续请求携带集成 bearer 和 `X-Rothcold-Connection`；领取的附件还需 `X-Rothcold-Turn`，进度更新显式绑定 turn。授权换代与消费者重连是两件事；撤销后旧授权失效，不能自动重跑不确定任务。独立发送可申请有时限的 `push_only` 连接，只能投递幂等主动消息，不挤掉主消费者。

- 重连接纳测试：连接 A 领取任务 T，随后同一授权下连接 B 接管。B 不能代 A 回传 T；只有原 A 能给原 T 提交迟到的 final，相同结果重送不增加 Inbox 事件。A 不再能领取、更新或读文件。撤销或重绑授权后 A、B 都不能提交。PG 必须在同一事务按业务 turn ID、原连接校验值和授权代际判定；不依赖进程内映射，也不把内部 claim ID 当作公开凭据。
- 工作区管理能力随领取产生，但在对应 owner 对话和任务都已接纳前不可用；final、进入 `unknown` 或消费者重连后，旧能力不能再改工作区。PG 与初步 bridge 层已有通过证据；实际端到端仍须覆盖。
- Web 的「重绑」只发一次 `issue_integration`。服务端在同一事务替换授权，使旧令牌及其普通、`push_only` 连接失效，同时清空最近联系时间；提交前失败则保留旧授权。新令牌仅在签发响应中展示一次。丢失回执时不自动重试，也不能从状态页取回令牌，用户可明确选择再次轮换。
- `integration_status` 的 `bound` 表示有未撤销的授权，不表示在线。无授权或已撤销为 `false/null`；已签发但尚未联系为 `true/null`；成功联系为 `true/last_seen`。`last_seen` 使用服务端 UTC Unix 秒，仅由当前授权下成功的集成请求更新；设备查询状态或旧连接被拒绝均不更新时间。Hosted 启动路径使用同一 Rust 服务端的 `noise::Config::load_hosted()`，不改变自托管默认值。

- `history_window_v1` 的 JSON 样例见 [host-v1.json](../server/noise-protocol/vectors/host-v1.json)。最新页的 `older` 用于向前翻页；仅首次最新页为增量读取提供起始 `since`，不要用旧页响应覆盖它。两种结果的行都带稳定 `order_seq`（十进制正整数字符串）和 `has_updates`（提示，不代表审批权）。增量按 UUID 合并，`more` 表示继续，`history_reset` 表示丢弃旧窗口重读；未加载旧消息的迟到 final 不得冒充最新消息。

各项记录实际提交、测试命令及结果；只完成子模块不等于通过端到端验收。允许本地回环作为测试默认值，不将地址范围当作授权。人工复测通过前不启动 Android、推送或发布工作。
