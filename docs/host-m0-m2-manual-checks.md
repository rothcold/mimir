# 官方 Host M0–M2：人工复测单

只测新建的空 PostgreSQL 工作区。不要在旧版 `8765/8766/8768` 入口、个人 Hermes profile 或生产账号上照做。M3 在人工确认之前不启动。结果填写实际提交、浏览器/系统、是否通过和复现步骤，不附密码、令牌、密钥、会话或未打码的截图。

## 打开与连接

1. 在仓库根运行 `script/host-handtest status "$WORKSPACE"`。默认只监听本机。使用输出的 **Web HTTPS** 地址，而不是原生 TCP 或 Hermes HTTPS 地址。在独立测试浏览器 profile 中信任该工作区的 `tls/ca.pem`，详见[手测手册](host-handtest.md)。不关闭 TLS 校验，不改系统信任。
2. 进入登录页应已验证官方身份，只输入账号和密码。账号名由 `status` 显示，密码只从它列出的本机私有文件读取，不在聊天或日志里传递。新浏览器不应要求填 pin、owner token 或服务地址。输错密码不能进工作区，改正后可登录。确认是新工作区，不应见到 v0.4.0 的任何历史。
3. 在 Settings → Integration 点击 Connect Hermes。令牌只显示这一次。按[出站 adapter 配置](host-hermes-integration.md)和[隔离操作说明](host-handtest.md#use-an-isolated-hermes-profile-only-with-owner-consent)配置自己的测试 Hermes，不改个人 Gateway。设置只需测试集成 HTTPS origin、集成令牌和 `owner` 限制，不要给 Hermes 账号密码；测试 Gateway 也需信任该测试 CA。隐藏令牌后再截图。绑定和最近联系时间不等于持续在线。
4. 若在另一台开发机用浏览器复测回环实例，不要直接点服务器的 `127.0.0.1`。可在那台机器用 SSH 将 `status` 列出的 Web 端口原号转发，例如 `ssh -N -L 127.0.0.1:WEB_PORT:127.0.0.1:WEB_PORT USER@SERVER`，将大写占位符替换为实际值；仍用同一个 `https://127.0.0.1:WEB_PORT`，并仅在独立测试 profile 中信任该实例的 CA。若测试 Hermes 也在那台开发机，对集成 HTTPS 端口另加同样的回环转发。不要用 `0.0.0.0` 转发，不复制 TLS 私钥。本次 Linux 复测不要求 iPhone。

## 手测场景与通过条件

| 场景 | 操作 | 期望结果 |
| :--- | :--- | :--- |
| 首次任务 | 浏览器创建 Thread，发送一条容易辨认的测试请求 | 自己的消息收到持久化回执即上屏，随后在同一 Thread 收到一次 Hermes final；Inbox 没有第二条重复提醒 |
| 离线与 FIFO | 停止测试 Hermes，在同一 Thread 发送两条不同消息，再启动它 | 两条均保留，按提交顺序处理，不多跑；其他 Thread 独立 |
| 历史加载 | 打开长 Thread，向上加载，切走再回来；第二个设备在同 Thread 追加消息 | 最新页先读；旧页插入不跳位置，不因读取将整页标为已读；回到最新能见新消息，旧 final 不冒充新消息。空工作区没有预置长对话，可先用自动合成的 48/128 轮用例复验 |
| 附件与审批 | 发一个测试文件，核对下载内容；遇到显式审批卡时，核对命令再选择所显示的选项 | 只见完整附件；只作用于当张仍有效的卡，断开不会重发审批。不为制造审批而在真实主机执行危险命令 |
| 区分两种撤销 | 在另一个测试浏览器登录；先撤销其中一个设备，再在仍有效的设备上撤销集成 | 被撤设备失去工作区访问，不影响 Hermes 授权；撤销集成后旧 Hermes 不再领活或回传，现有有效设备不退出 |
| 重绑与丢回执 | 明确重绑，配置新令牌；对结果不明的任务先看原 Thread 和 Inbox | 旧授权不复活，旧回复不变成新推送；相同任务无重复。`unknown` 只在可验证的原 final 或 owner 明确释放后解除阻塞 |
| 停止与恢复 | 先停测试 Hermes，再按手册 stop、start 同一工作区 | 保留账号、历史和 Noise pin；stop 留下私有备份。`reset` 会删除数据和该槽位的备份，不是重启步骤 |

## 自动证据和 Mac 交接

自动证据与剩余项记录在[台账](host-m0-m2-progress.md)。`script/test-host-e2e --web` 在一次性实例用 Chromium 和真实 Gateway 验证首条任务及撤销/重绑；与人工实例互不读写。若只需重现这条链路而不配置自己的 Hermes，使用该命令及[环境前置条件](host-hermes-integration.md#automated-postgresql-acceptance)。

Mac 端先读[共享 wire 与历史向量](thread-history-plan.md#共享-wirenoise-v1-加法扩展)和[官方身份/登录契约](host-m0-runbook.md)，按 `hosted_account_v1`、`history_window_v1` 能力接入。签名 App、Keychain、真机网络与重连仍需 Mac/iPhone 验收。这里不将它们记为已通过。
