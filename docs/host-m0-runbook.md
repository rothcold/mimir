# 官方 Host M0：端点、信任与预算

范围：开发中的配置和 Noise v1 加法契约。本手册不授权部署、切换入口或购买服务。M0 的端点测试复用真正的 Rust 配置、TCP 分帧、Noise 握手与结果编码；它没有官方账号、PostgreSQL 或 Hermes 集成后端。各功能只在对应入口实际接通并测试后才发布能力。

## 分别配置监听与对外地址

| 用途 | 服务侧监听／转发 | 客户端由可信渠道取得 |
|---|---|---|
| 原生 Noise | `ROTHCOLD_NOISE_NATIVE_BIND`，默认 `127.0.0.1:8768`；Host 入口调用 `Config::load_hosted()`，允许显式单播 IP（含非 RFC1918），拒绝通配地址。自托管 `Config::load()` 仍只允许回环或原有私网 LAN/VPN | 签名发行版随包交付 `hostname:port`（也可为 IP 地址）与 responder 公钥 pin。正常解析名称，但不根据解析结果选择信任或在 pin 不符时重试密码 |
| 浏览器 Noise | `ROTHCOLD_NOISE_WS_BIND`、`ROTHCOLD_NOISE_WS_HOST`、`ROTHCOLD_NOISE_WS_ORIGIN` 一起设定；监听仍为回环，Host/Origin 精确匹配。HTTPS/WSS 站点只转发到管理员配置的确定上游；需要跨机时验证上游 TLS，不能以 HTTP 明文替换 | 从可信 HTTPS 发布站点的版本化配置获得 pin；WebSocket 入口保持同源，二进制 Noise 业务。不能从业务 socket、用户参数或 WSS 响应发现 pin |
| 官方 Hermes HTTPS | 部署单独配置 HTTPS 入口 `/integration/v1/*`；不转发到本地 `/adapter/*` | 管理员提供 HTTPS 地址，用户从已授权的设置界面一次性取得集成令牌，Hermes 主动连入，验证证书和主机名 |
| 自托管 Hermes | 仍只监听 `127.0.0.1:8766`，保留 Host、Origin 与独立 bearer | 无官方账号或集成令牌回退 |

绑定和发布值**不必相同**。不用固定端口的 DNS 发现机制，不要求客户端、Host 与 Hermes 在同一子网。对外可达性和网络访问控制由部署确定，但 IP 和 Origin 都不是凭据。所有 Web/原生业务和文件仍走已授权的 Noise，没有业务 HTTP 回退。

## 授权与能力协商

四类材料不能互换：

- **Responder pin** 验证 Host。在输入传输前验证 Noise 对端；错误的 pin 不得让 Host 收到任何认证请求或密码字节，也不能回退到自托管认证。pin 公钥可公开；私钥只能留在 Host 和受控加密备份中。
- **账号密码** 只用于已验证官方 Host 上的设备开通。账号创建、密码重置由管理员在服务器端操作，不提供公开注册。存储只保存加盐的抗猜测哈希；禁止在 URL、命令行、日志或浏览器存储中保存密码。重置密码销毁既有设备会话，不撤销集成授权。
- **设备凭据** 经现有 `native_login` / `device` 和 resume 协议使用、到期与逐台撤销。浏览器使用不可导出的密钥与现有注册/恢复签名域（包含本连接握手绑定与 pin）；原生只将作用域凭据写入按 endpoint/pin 划分的 device-only Keychain。设备相互独立，撤权不授予另一种身份。
- **Hermes 集成令牌** 仅代表当前授权代次。签发原子替换旧授权，新明文仅在签发回执中显示一次；只存校验值，回执丢失不自动重放。每次请求（包括文件、admission、update、final 与 workspace）都复核当前代次和适用的 claim ID，不能凭连接存续延长授权。撤销不使设备退出；不确定 claim 保留 `unknown`，重新授权不自动重跑。配置失败或凭据遗失时从可信设置重新签发，而不是去日志找明文。

先验证 Noise，再发 `{"type":"status"}`。旧结果精确保持 `{"type":"status","service":"rothcold-agent","version":1}`；新结果只在功能可用时附 `"capabilities":[…]`。省略/空列表都表示只有 v1 基线；忽略不认识的标识，不盲探接口。旧客户端仍可解析新 Status。

| 能力 | 新请求（省略 `type` 字段之外的 JSON 包装） | 结果 |
|---|---|---|
| `hosted_account_v1` | `login_native_password {pin,username,password,name}` / `register_browser_password {pin,username,password,name,public_key,signature}` | 现有 `native_login` / `device`，后续沿用 `resume_native` / `resume_browser` |
| `hermes_integration_v1` | `integration_status {}` / `issue_integration {}` / `revoke_integration {}` | `integration_status {bound,last_seen}` / `integration_issued {token}` / `ok` |
| `history_window_v1` | `latest_history` 与 `history_changes` | [既定的共享历史契约](thread-history-plan.md#共享-wirenoise-v1-加法扩展) |

`bound` 指当前有未撤销令牌**而非在线**。没有有效授权时是 `false/null`；新签发或轮换是 `true/null`；当前授权成功与 Host 联系后才更新 `last_seen` 为 UTC Unix 秒，设备查询或被拒绝的请求不更新。现有 Noise `unauthorized` 用于错误或失效的凭据/证明，`invalid` 用于无效请求，`rate_limited` 用于登录错误次数受限；不能从错误信息披露账号、令牌或私有数据。

## Pin 轮换与丢失

- **计划轮换**：定时切换前最多 14 天为通知和客户端发行准备窗口，而非扩大在线 pin 信任。独立生成新密钥，先在隔离环境验证拟发的 Web 版本化配置和签名 App，发布新 pin 的公开指纹及 UTC 切换时间。到预告的切换点，在受控维护窗口切换服务身份与可信客户端配置，停止使用旧身份，旧版客户端要求升级。不要让客户端从旧 socket 获取新 pin，不自动回退或试发密码。M0 不实现同一工作区的双身份并行或无缝轮换。
- **切换核对**：新客户端在新 pin 下重新登录建立新作用域凭据；确认旧 pin 连接失败且零密码字节，旧 pin scope 的设备凭据失效。旧私钥若未泄露，仅可在经过批准的回滚窗口离线保存，用于配置与服务同时回滚；结束后按密钥保管政策清退。Hermes HTTPS 令牌与 Noise pin 独立。
- **遗失或疑似泄露**：停止客户端入口，先判定是否能从经过核验的加密备份恢复原身份；不要在存在工作区上静默生成新密钥。若原私钥已泄露、丢失且不可恢复，或无法证明备份可信，旧身份立即停用，不给继续信任窗口。重新生成并经签名 App／可信 HTTPS 分发，撤销旧设备会话，并在不能证明备份包含最新集成撤销时撤销集成授权，重新开通。保留 `unknown`，不得把密钥恢复变成任务重跑。恢复入口前在一次性数据上验证拒绝及重新登录路径。

## 开发证据与下一个验收门

- `script/test-host-m0`（Linux，需要 `unshare`、`ip`、`mount`、Python 3）先编译锁定的测试程序，并用**同一文件**分别绑定 `127.0.0.1:8768` 和 `192.0.2.10:8768`。第二次从另一网络命名空间解析 `host.fixture.invalid`，经过隔离 veth 访问 RFC 5737 TEST-NET-1；只有本机文件解析，无公网路由。两次都读到已验证的新连接的 v1 Status；带错 pin 的对照连接只发送握手，不发送密码或应用载荷。fixture 生成的一次性公钥通过私有 scratch 文件预先交付，没从业务 socket 取 pin。
- `script/test-noise` 验证正常自托管二进制和既有开发回归；没有新能力的实例拒绝官方开通与管理请求，不改变旧设备或 v1 历史。共享 [JSON 向量](../server/noise-protocol/vectors/host-v1.json) 包含可交接的 Swift/Rust 载荷样例，使用占位数据，不是可用凭据。
- M1/M2 仍需由集成层验收正式入口、真实账号与 Postgres 语义、独立管理粒度、Hermes 出站 HTTPS、在途撤权，及实际 Web 与 Mac/真机联测。Linux M0 不是 SwiftUI 构建、真机可达性、成本实测或部署通过。

## 月成本上限（只估算，不购买）

2026-11-30 查阅 DigitalOcean 公共美元价目表：[区域](https://docs.digitalocean.com/platform/regional-availability/)、[Basic Droplets](https://www.digitalocean.com/pricing/droplets)、[Block Storage](https://docs.digitalocean.com/products/volumes/details/pricing/)、[Spaces](https://docs.digitalocean.com/products/spaces/details/pricing/) 与[出站计费](https://docs.digitalocean.com/platform/billing/bandwidth/)。示例预算使用美国 San Francisco `SFO3` 单机（计算、Web、Noise 与同机 Postgres），备份只用私有加密对象到另一机器及区域 New York `NYC3`；不是供应商或区域选择。域名以续费 18 美元/年占预算，实际报价待审批，非首年折扣。

| 项目 | 预期用量与月费 | 高用量与月费 |
|---|---:|---:|
| Basic 计算及系统盘 | 2 GiB/1 vCPU，系统盘 50 GiB，$12.00 | 4 GiB/2 vCPU，系统盘 80 GiB，$24.00 |
| 数据盘（PG、附件，$0.10/GiB） | 40 GiB，$4.00 | 100 GiB，$10.00 |
| 异机备份（Spaces Standard 付费方案含 250 GiB、1,024 GiB 出站） | 保留至 80 GiB，$5.00 | 保留至 250 GiB，$5.00 |
| 域名摊销 | $1.50 | $1.50 |
| 日志 | 系统盘内限额 2 GiB，不收集正文/凭据，$0 增量 | 系统盘内限额 5 GiB，$0 增量 |
| 应用及附件出站（含异区域备份上传） | 总计 150 GiB，低于含量 2,000 GiB，$0 | 总计上限场景 4,100 GiB，含量 4,000 GiB，超 100 × $0.01 = $1.00 |
| 备份对象出站（恢复演练） | 总计 50 GiB，$0 | 总计 1,124 GiB，超 100 × $0.01 = $1.00 |
| 税前小计 | **$22.50** | **$42.50** |
| 另预留 15% 税费／价格变动（非税率断言） | **$25.88** | **$48.88** |

这些是应用运营支出，不含用户 Hermes/模型费用、人工、移动商店费或一次性支出。商店与签名账号费用另立预算，不用免费时段或试用抵扣成本。高用量是有上界的规划场景，不是供应商硬扣费上限。上线前如需完全不同的网络或备份分区，重新报价并做容量/恢复演练。月预测到 **$35** 告警并检查出站/盘容量；到 **$45** 暂停扩容，先降低附件容量或保留期（不破坏备份恢复要求）并重测；预测 **$50** 或以上不批准放行。任何购买、外网入口和维护窗口另行授权。
