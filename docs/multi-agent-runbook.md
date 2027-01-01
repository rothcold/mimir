# Mimir v0.6.0 Multi-Agent 联调手册

默认关闭。仅用于独立测试环境。不要把允许列表当作生产支持声明。尚未完成[验收清单](multi-agent-checklist.md)，也未批准发布、升级生产库或回滚生产环境。

## 开始前

1. 准备空工作区或合成数据副本。隔离数据库、附件目录、Git、设备和运行器配置。停止旧写入进程。保存同一时点的数据库、文件、Git、配置和版本。按 [Hosted 备份与恢复](../host-podman/README.md#restore) 单独保管删除账本。
2. 先运行默认模式，确认现有用户可登录、读历史并收发消息。SQLite v10 和 Hosted PG 012 会安装新表，不会自动启用多人写入。不要让旧二进制打开升级后的库。
3. 仅为测试服务进程设置 `ROTHCOLD_MULTI_AGENT=1` 和 `ROTHCOLD_MULTI_AGENT_BACKENDS`。后者是逗号分隔的非空列表，值为 `hermes`、`open_claw`、`acp`、`open_ai_compatible` 的不重复子集。只列出本次测试的接入方式。Hosted 新配对还要配置[配对入口](host-agent-pairing-contract.md)。自托管仍使用独立的合成 owner 和 adapter 凭据。共享 adapter 凭据不能作为某个 Agent 的身份。
4. 启动正常服务。首次切换会导入当前记录，Hosted 在一个事务内切换所有工作区和新开户策略。旧 Thread 不变成 DM。已绑定的 Hosted Hermes 只有在原凭据和账号路由匹配时才能沿用身份。自托管的共享 bearer 不会转为个人授权。切换后 `ROTHCOLD_MULTI_AGENT=0` 或移除开关会拒绝启动，不会重新写旧投影。
5. 通过经过 pin 校验的 Noise 登录。确认 `status` 提供 `multi_agent_v1`。在 Agents 中选 Add agent。只将主机显示的公开码输入 Mimir。核对主机、工作区、名称和能力，然后批准。等待该主机连接并成功轮询。Default 只预选新 Thread 的成员。

如需撤销试验，先停写，另存切换后的状态，再离线恢复成套的切换前快照。不得用降级 SQL 或复制单张旧表代替恢复。Hosted 还须核对删除账本、使旧 Git 密钥失效，并复查授权与路径。先在合成数据上完成恢复演练。

## 接入矩阵

使用 ACP 或 OpenAI Compatible 时，先[下载并验证独立的 `mimir-connector.pyz`](../README.md#install-mimir-connector)，再按 [Connector 指南](../connector/README.md#install-and-create-a-profile) 配置并配对。无需安装 Hermes。

下列是代码可声明的能力上限，不是通过真机或远程模型验收的清单。每个实例使用单独的配对凭据和连接。所有路径都必须支持普通文字对话，支持直接点名和 `@all`。没有 `decide` 时为 `Mention only`。非空资料、用户名和在线状态都不授予模型能力。

| 接入与版本 | 上下文和认证 | 可选能力与限制 |
| --- | --- | --- |
| [Hermes](../hermes-adapter/connector-release.md)，`caafe5389ae585ef77387a962aee05b1bcf17029` | 每个 Agent 一个隔离的 Gateway 配置；按绑定和会话区分上下文，可读已提交历史 | 实时审批、附件、命令、标题和推送。Knowledge 仅限符合要求的 Hosted。没有自动判断、主动邀请和自动交接。不能把 Agent 发起的任务伪装成 owner。 |
| [OpenClaw](../openclaw-adapter/README.md)，`2026.12.21` | 原生 channel；独立配置、配对和会话，读取获准的会话历史 | 文字上下文最多 8 页、64 条、16 KiB。不声明审批、命令、附件传输、推送、Knowledge 或自主协作。 |
| [Connector ACP](../connector/README.md)，Python 3.14、ACP stdio v1 | 只运行预先指定的可信程序与固定参数；每次投递创建独立会话，从 Mimir 取历史。程序认证在主机完成 | 可选权限请求与简介。无原生恢复、主动判断、邀请、交接、命令、附件、推送或 Knowledge。协议测试对端不是已认证的实际产品。 |
| [Connector OpenAI Compatible](../connector/README.md)，Python 3.14、Chat Completions | API 密钥只留在主机；按需读取获准的分页历史，不依赖服务商会话 | 显式开启并验证后可使用简介、审批、结构化判断、委派、邀请和交接。无命令、附件、推送或 Knowledge。服务商和模型版本须逐项验收。 |

## 协议与故障处理

- [设备契约](../server/noise-protocol/src/v1/multi_agent.rs)沿用 Noise v1。`multi_agent` 的 `command.op` 与 `result.op` 分别表示请求和响应。先完成设备认证，再读目录或写数据。旧客户端不能用旧的 history、发送或已读请求修改新工作区。不要用 HTTP 作为设备端回退。
- [运行器契约](../server/noise-protocol/src/v1/multi_agent/runtime.rs)使用 `POST /pair/v2/start`、`POST /pair/v2/poll` 和 `POST /integration/v2/agent`。自托管只接受 `http://127.0.0.1:8766`，Host 与 Origin 必须匹配。Hosted 使用独立 HTTPS 入口和精确 Host，不发 Origin，不跟随重定向或读取环境代理。不要记录正文、摘要、私有码、令牌、模型参数、审批内容或文件。
- 公开码有效期 600 秒，轮询间隔 5 秒。poll 的私有码与获批后的集成令牌不同。先在主机私存令牌，再正常连接。丢失一次性 poll 回执时重新配对；丢失连接回执时用已保存的同一令牌重连。新连接不会重放不确定请求。除连接本身外，任务调用须提供 `X-Rothcold-Connection`。附件还需要当前已准入的 delivery 和 claim。Knowledge 后台读取独立检查当前授权，注册密钥还要核对连接。
- 每个工作区最多 64 个未删除身份，每个会话最多 16 个成员。每个根任务最多 32 个投递，委派深度最多 4 层。同一会话每位成员最多一项在途任务，队列互不等待。只处理明确的结构化意图。命令目录有效期 300 秒。最近 45 秒内成功轮询才显示在线。简介周期 7 天，单个生成作业有效期 120 秒。DM 交接提案有效期 1 小时。
- 委派投递的 `parent` 是同一会话中已发布的原回复 ID。用它定位历史边界，不按字面相同的正文定位。普通请求和交接摘要用本轮开场记录。找不到来源时不得把之后的消息当成先前上下文。
- 在 Hosted 的 Agents 详情中打开 Agent library。启用访问后，可点 Regenerate keypair 并确认。轮换仅针对当前代际，立即撤销旧密钥并使旧游标和旧登记请求失效。核对下一次 hello 的新请求 ID；收到新公钥前 Git 不可用。撤销 Knowledge 不会断开聊天。
- 设备结果最多 512 KiB，历史每页最多 20 条。历史定位用 `position:seq`，刷新用独立修订号。收到 `reset` 时重读，不重发写操作。批准只在最长 90 秒的在线请求期间有效。停止等待不等于取消远端执行。已释放任务的有效迟到回复只能写回原轮。撤权后旧授权不再有效。
- 用户消息最多 8,000 字符及 8 个附件。每条进度最多 4,000 字符，单次投递最多 256 条。回复或推送最多 32,000 字符。运行侧 JSON 请求上限 256 KiB。Connector 的 ACP 会话限时 180 秒，模型 HTTP 请求限时 120 秒。超时不是主动沉默。

## 联调与证据

- `script/test-noise` 包括[正常二进制双绑定用例](../tests/noise/multi_agent.rs)。`script/test-host-store` 先跑旧模式，再运行带显式开关的 [PG 17 联合测试](../tests/host/host_store_multi_runtime.rs)。`script/test-host-bridge` 另跑两个绑定的 Knowledge 路由。PG 脚本使用独立容器和私有 Unix socket。
- `SCREENSHOTS=1 script/test-web` 先验证原路径，再用真实 Web 构建、WSS、Noise 服务和两个合成运行器，检查配对、私聊交接、首轮目标、回复与刷新。运行截图在 `.screenshots/web-noise/`。`tests/browser/browser-multi-agent.cjs` 是单独的合成界面用例，不能替代正常构建验证。
- `script/test-hermes-multi` 要求 `HERMES_SOURCE` 或 `.tools/hermes-qualified` 指向指定版本的临时 checkout 与 venv。`script/test-openclaw` 需要先按其 README 安装固定版本。`script/test-connector` 需要 Python 3.14。这些测试不使用个人主机凭据，不证明实际模型或完整 Gateway 部署可用。
- `script/test-gateway --multi-agent` 在仅回环的 Linux 命名空间内运行两个真实 Hermes Gateway、两个独立资料目录和一个本地模型替身。通过原生 CLI 执行 `/mimir-connect`，由 Noise 设备批准；核对两条独立回复、命令、自动标题和单独撤权。原有 `script/test-gateway` 仍验 v1。
- `ROTHCOLD_HOST_BINARY="$PWD/server/target/release/rothcold-agent" HOSTED_WEB_CHECKPOINT=multi-agent SCREENSHOTS=1 script/test-web-host` 使用 PG 17、两个合成运行器和独立 HTTPS 入口。核对授权、换钥、撤权、私聊交接与刷新。查看 `.screenshots/web-hosted/theme-*-multi-agent-*.png`。另跑不带 checkpoint 的默认 Hosted 回归。
- Mac iOS：`script/test-ios-multi` 在新建的专用 `iPhone-17e`（`iOS-27-2`）模拟器上运行 `ios-native-tests --multi-agent-live`（对接 `ROTHCOLD_MULTI_AGENT=1` 服务与两个合成运行器），以及 Light 私聊交接与 Dark 成员目录、仅点名拦截、实时审批工作栏、分组斜杠命令和零成员只读 Thread 共 17 张截图。另跑 `SCREENSHOTS=1 script/test-ios "$simulator_id"` 验证单人、Hosted 与 Knowledge 回归，以及 `script/ios-build --self-hosted` 验证 arm64 Release 构包。
- 真实模型须显式执行 [Connector 本机检查](../connector/README.md#local-model-check-on-linux)。插件和模型版本见[验收清单](multi-agent-checklist.md)。仅挂载本地模型文件，禁止使用个人配置、凭据、会话或云端推理。
- 不要并行运行占用 8766 的套件。单机隔离进程不能替代两台独立主机。真机蜂窝、锁屏、输入法、线上等价 HTTPS 与成套离线恢复必须另验。逐项记录版本和脱敏证据后再勾选清单。
