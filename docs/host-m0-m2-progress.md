# 官方 Host：M0–M2 开发与复测台账

范围见[开发计划](rothcold-agent-v1.0.0-host-plan.md)。从 `v0.4.0` 分出 `integration/host-m0-m2`。M3 不启动。此分支不升级已有的 v0.4.0 服务，不读个人工作区；手测另起空 PostgreSQL 实例，使用独立凭据与 Noise 身份。

| 工作包 | 依赖 | 状态 | 交付证据 |
| :----- | :--- | :--- | :------- |
| M0 官方端点、身份、类型与预算 | v0.4.0 | 已派工 | 同一构建跨两种测试地址、错 pin 零凭据、轮换与成本边界 |
| M1/M2 PostgreSQL 单工作区存储 | v0.4.0 | 已派工 | 合成 PG 的事务、并发、幂等、附件、设备和恢复 |
| M1 出站 Hermes adapter | v0.4.0 | 已派工 | HTTPS、令牌作用域、撤销和隔离真实 Gateway |
| M1 Host 入口、账号与 Web 授权闭环 | M0 契约和 PG、adapter | 待集成 | 登录、签发、领取、final、撤销、重绑 |
| M2 最新页、增量、Web 缓存及原生向量 | M0/M1 | 待开发 | 旧客户端兼容；长 Thread 首屏与回执；Mac 对照向量 |
| M2 iPhone | Linux 契约冻结、Mac 接手 | 待 Mac 开发/真机验收 | Linux 不代签通过；记录所用提交及设备 |
| 独立手测环境 | Linux 各项验收 | 未启动 | 启动/停用命令、独立入口、凭据领取方式、复测清单 |

当前并行工作从 `73800ab` 起步，分支为 `feat/host-contract`、`feat/host-pg-store`、`feat/host-hermes`、`feat/host-web`；worktree 位于 `../rothcold-host-development/`。对应 Pi workflow：`c8a330cc-2c28-456d-ae76-3194011eee26`。续接时核对 workflow、子任务及各分支状态，不重复派工。下一步在集成树把真实 PG 数据层接入 Noise responder 和独立集成服务，不能用 mock 接口替代。

各项记录实际提交、测试命令及结果；只完成子模块不等于通过端到端验收。允许本地回环作为测试默认值，不将地址范围当作授权。人工复测通过前不启动 Android、推送或发布工作。
