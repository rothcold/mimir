# 官方 Host：M0–M2 开发与复测台账

范围见[开发计划](rothcold-agent-v1.0.0-host-plan.md)。从 `v0.4.0` 分出 `integration/host-m0-m2`。M3 不启动。此分支不升级已有的 v0.4.0 服务，不读个人工作区；手测另起空 PostgreSQL 实例，使用独立凭据与 Noise 身份。

| 工作包 | 依赖 | 状态 | 交付证据 |
| :----- | :--- | :--- | :------- |
| M0 官方端点、身份、类型与预算 | v0.4.0 | 端点与协议向量已独立复验，轮换/预算已记录 | `ffc6bfd`；`cargo test --locked --manifest-path server/Cargo.toml -p rothcold-noise-protocol --test host_v1`、`script/test-host-m0` 通过。隔离网络同一构建、两种地址、错 pin 后零凭据。见[手册与估算](host-m0-runbook.md)；预算不是实测账单。 |
| M1/M2 PostgreSQL 单工作区存储 | v0.4.0 | 数据层已独立复验；不代替 M1/M2 验收 | `1ec86e0` 已修原连接迟到 final 和保留 `released`；集成树 `7982c16` 上 `script/test-host-store` 7/7 通过（真实 PG 17），含轮换、并发、设备、历史和资料。 |
| M1 出站 Hermes adapter | v0.4.0 | 通过，待人工复测 | `855184a`：真实 Gateway 与正常 Host 分处两个网络命名空间；离线 FIFO、原连接迟到 final、旧授权在已有 TLS 连接上被拒、重绑和主动通知幂等均通过。`20411c1` 防止旧 final 被恢复为新推送。 |
| M1 Host 入口、账号与 Web 授权闭环 | M0 契约和 PG、adapter | 通过，待人工复测 | `855184a`，`script/test-host-e2e --web`：同一空 PG 工作区，Chromium 用密码登录、在 Settings 签发授权、真实 Gateway 联系 Host、Web 发送首条任务、同一 Thread 显示唯一 final；独立 Native 客户端再核对同一 turn。 |
| M2 最新页、增量、Web 缓存及原生向量 | M0/M1 | Linux 范围通过，待人工复测 | `855184a`，`script/test-web-hosted`：48/128 轮冷读分别 40/35 ms，各含 2 个出站记录；热读 23/17 ms，自己的消息 45 ms 可见（本次单样本，非 SLA）。真实 PG、Chromium：旧页锚点、断线时的迟到 final、未看不标已读、设备撤权均通过。 |
| M0–M2 iPhone | Linux 契约冻结、Mac 接手 | SwiftUI 已接入；真机待验收 | [iPhone 手册](noise-ios.md)：签名构建配置、账号与 Keychain、Hermes 授权、最新页与增量、消息时间和密码变更 |
| 独立手测环境 | Linux 各项验收 | 本机独立实例已启动，等待用户 | `855184a` 的实际二进制、完整 Web 资源、allowlist/RECORD 验证的 wheel 已暂存。一次性工作区启停演练核对备份、相同 pin/账号/分类后已清理；长期手测实例另行创建，交付时 1 个新账号、0 个 turn、0 台已登录设备、0 个集成授权。 |

当前并行工作从 `73800ab` 起步，分支为 `feat/host-contract`、`feat/host-pg-store`、`feat/host-hermes`、`feat/host-web`；worktree 位于 `../rothcold-host-development/`。对应 Pi workflow：`c8a330cc-2c28-456d-ae76-3194011eee26`。续接时核对 workflow、子任务及各分支状态，不重复派工。接口基线 `7cc0072` 已纳入共享类型、PG 存储检查点 `b0ec582` 和 adapter 契约 `a2d4b55`，不是运行时验收。后续接线 worktree 为 `runtime`（Noise/账号/CLI）和 `bridge`（PG 运行状态与集成路由），对应 workflow `97b20d0a-89e1-42bc-948b-567728573115`。必须实测已接线的正常二进制，不能用 mock 接口替代。

接续任务已完成：真实 Hermes ↔ PG Host 联测 `7ccd3c08-24e4-4e5f-b421-ab89996abe1c`、手测脚本 `76bfb309-d5e2-4cef-b374-5c9eaf65cc1f`、真实 Chromium 首次授权到原 Thread 显示 final `83a5526`、浏览器 Rust codec 密码缓冲清理 `09a5a15`。Docker 日志参数与 TLS 证书扩展问题已修复。主 agent 的脱敏复验日志在 `.tools/host-integration-checks/`（`4735804/{runtime,bridge,web}.log` 及 `component.ok`）；`8151509/` 含该检查点构建的正常服务端、原生测试驱动与校验和，供一次性联测使用，不是手测实例。

## 当前交付与证据

- 候选代码 `855184a87ba7e8e57a63b8e3000243b544b56d64`；[人工检查单](host-m0-m2-manual-checks.md)、[启停与信任手册](host-handtest.md)、[Mac 端类型/向量](thread-history-plan.md)。未动 `main`、未替换 v0.4.0，不是发布签核。
- 此机工作区：`~/.local/state/rothcold-host-handtest/m2`。`script/host-handtest status` 加工作区绝对路径可获取实际端点和本机私有文件位置。手测实例不启动个人 Hermes，不代用户签发令牌；发送前未绑定 Hermes 时只会排队。
- 最终快照 `855184a` 独立运行：`SCREENSHOTS=1 script/test`、`script/test-gateway`、`script/test-host-m0`、`script/test-host-store`、`script/test-host-bridge`、`script/test-host-runtime`、`script/test-host-hermes`、`script/test-host-e2e --web`、`SCREENSHOTS=1 script/test-web-hosted`、`python3 -I -B tests/host_handtest.py`，均通过。固定 PG 17；Gateway 使用独立源码/venv，并核对 12 个关键源文件与 README 的 Hermes pin 一致。脱敏日志与产物校验：`.tools/host-integration-checks/855184a/`。启动后以单独信任库的 Chromium 验证到账号表单，不代用户输入密码。
- 静态诊断：pi-lens 扫 77 项，8 项未确认；rust-analyzer 在协议 crate 的外部测试模块报告 1 个路径诊断。用原始 `v0.4.0` 快照复验得到相同诊断；文件存在，Cargo 实际编译并运行了相应测试。未抑制诊断，也不写为全量零告警。
- 停在人工复测门槛。真实 PostgreSQL Hosted 服务（Linux 或 Mac）与 iOS App 的联测、物理 iPhone、VoiceOver / Dynamic Type 真机检查仍待验收。Android、APNs、容量/周期性孤立文件清理和恢复演练未进入本次范围。停止手测只影响独立容器/进程，保留数据和备份；不要把 reset 当作停止。

## 接口对齐记录（非正式发布声明）

- Web 对浏览器仍提供同源 `/noise/<id>` WSS 和原 CSP。官方模式可由管理员配置固定的、校验证书和主机名的 TLS 上游；不接收浏览器提供的目标 URL、不跟随重定向、不透传 cookie/认证头。端点映射变化使设备与缓存作用域失效。自托管回环路径保留。
- 客户端只在已验证 pin 的 Noise `Status` 中读取可选 `capabilities`；缺失表示旧 v1。标识为 `hosted_account_v1`、`hermes_integration_v1`、`history_window_v1`，仅在对应路径可用时声明。官方配置缺少所需能力时停止，不改用 owner token。
- Hermes 使用官方集成 HTTPS origin 和独立令牌。`POST /integration/v1/connect` 返回 `connection`，后续请求携带集成 bearer 和 `X-Rothcold-Connection`；领取的附件还需 `X-Rothcold-Turn`，进度更新显式绑定 turn。授权换代与消费者重连是两件事；撤销后旧授权失效，不能自动重跑不确定任务。独立发送可申请有时限的 `push_only` 连接，只能投递幂等主动消息，不挤掉主消费者。

- 重连接纳测试：连接 A 领取任务 T，随后同一授权下连接 B 接管。B 不能代 A 回传 T；只有原 A 能给原 T 提交迟到的 final，相同结果重送不增加 Inbox 事件。A 不再能领取、更新或读文件。撤销或重绑授权后 A、B 都不能提交。PG 必须在同一事务按业务 turn ID、原连接校验值和授权代际判定；不依赖进程内映射，也不把内部 claim ID 当作公开凭据。
- 工作区管理能力随领取产生，但在对应 owner 对话和任务都已接纳前不可用；final、进入 `unknown` 或消费者重连后，旧能力不能再改工作区。PG 与初步 bridge 层已有通过证据；实际端到端仍须覆盖。
- Web 的「重绑」只发一次 `issue_integration`。服务端在同一事务替换授权，使旧令牌及其普通、`push_only` 连接失效，同时清空最近联系时间；提交前失败则保留旧授权。新令牌仅在签发响应中展示一次。丢失回执时不自动重试，也不能从状态页取回令牌，用户可明确选择再次轮换。
- `integration_status` 的 `bound` 表示有未撤销的授权，不表示在线。无授权或已撤销为 `false/null`；已签发但尚未联系为 `true/null`；成功联系为 `true/last_seen`。`last_seen` 使用服务端 UTC Unix 秒，仅由当前授权下成功的集成请求更新；设备查询状态或旧连接被拒绝均不更新时间。Hosted 启动路径使用同一 Rust 服务端的 `noise::Config::load_hosted()`，不改变自托管默认值。

- `history_window_v1` 的 JSON 样例见 [host-v1.json](../server/noise-protocol/vectors/host-v1.json)。最新页的 `older` 用于向前翻页；仅首次最新页为增量读取提供起始 `since`，不要用旧页响应覆盖它。两种结果的行都带稳定 `order_seq`（十进制正整数字符串）和 `has_updates`（提示，不代表审批权）。增量按 UUID 合并，`more` 表示继续，`history_reset` 表示丢弃旧窗口重读；未加载旧消息的迟到 final 不得冒充最新消息。

## iPhone 本地验收

- Apple silicon / Xcode 27.2：`script/ios-build` 默认构建官方 Release；`ROTHCOLD_IOS_OFFICIAL_CONFIG` 必须指向库外可信 JSON（仅公开 endpoint / pin）。`script/test-ios-packaging` 通过 26 项配置预检，并在两个 SDK 上验证官方 plist 与输入完全一致、`--self-hosted` 在同一环境变量存在时仍将两项留空。设备包未签名；模拟器包仅使用本地 ad-hoc 签名（无 Apple 账号、团队或描述文件）。配置方法见 [iPhone 手册](noise-ios.md#official-host)。
- 新建并已删除的 iPhone 17e / iOS 27.2：直接安装并冷启动上述 Release 模拟器包，无运行时配置覆盖。一次性 localhost hosted Noise 对端的身份验证后显示官方用户名／密码，无手输地址／pin；自托管包显示 Connect。通过证据（`checks.log`、构建日志、截图、OCR 文本）在 `mobile/core/target/ios-packaging-evidence-xydbrhqb/`；最初未签名模拟器包的 Keychain `-34018` 失败证据另存 `mobile/core/target/ios-packaging-evidence-4wlxr4ec/official-cold-launch.*`。此次为合成对端打包验证，不是生产包、真机验收或发布签核。
- iPhone 17e / iOS 27.2：`script/test-ios "$udid"` 的 host harness 与 5 项 XCUITest 通过（4 项正常 SQLite v8 自托管、1 项合成 hosted Noise）。Hosted UI 覆盖账号、Keychain 恢复、Hermes 授权、48 轮翻页与时间显示、密码变更和丢回执。日志与浅色／深色截图位于本机 `mobile/core/target/ios-evidence-20261201-160637-50284/`；不是 PostgreSQL 或物理设备联测。
- `script/test-noise-joint` 验证同一自托管工作区内 Chromium 与 iPhone 模拟器往返 98,345 字节，业务 HTTP 请求数为 0。本机证据：`mobile/core/target/joint-20261201-155930-39845/`。

## 消息时间（Web／iPhone／服务端）

- `sent_at`、`answered_at`、`recorded_at` 为可选、独立的 UTC Unix 秒。历史没有可信时间时保留未知，不影响排序、游标和通知。迟到 final 在原 `released` turn 显示自己的答复时间。Web 和 iPhone 按查看者的时区显示，不用客户端时钟补值；iPhone 省略未知时间。见 [冻结契约](noise-client-contract.md#message-and-activity-times-additive-v1-fields) 与 [迁移 006／回滚](host-handtest.md#upgrade-and-rollback-for-message-times)。
- `script/test-host-store` 验证 PG 迁移前历史保持未知、写入与重复请求的时间不变；`script/test-host-runtime` 用真实 Noise/TCP 验证视图及回执。`SCREENSHOTS=1 script/test-web-hosted` 在隔离 PG 与 Chromium 验证跨设备回执和时区、进度、迟到答复与主动送达。48 / 128 轮冷读均仍为 20 条和 2 个出站 Noise 记录（单次样本，非 SLA）；桌面／窄屏浅色和深色截图在 `.screenshots/web-hosted/`。

各项记录实际提交、测试命令及结果；只完成子模块不等于通过端到端验收。允许本地回环作为测试默认值，不将地址范围当作授权。人工复测通过前不启动 Android、推送或发布工作。
