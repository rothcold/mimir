# Mimir 知识库契约（D5–D12）

状态：已决定（用户于 2026-12-09 确认 [开发计划](knowledge-base-plan.md)阶段 0 的 D5–D12）。已实现（验证状态见[发布清单](knowledge-base-checklist.md)），不授权部署。只用于官方 Hosted。D1–D4 见 [ADR 0003](adr/0003-knowledge-git-entry.md)。Noise 类型见 `server/noise-protocol/src/v1.rs` 与 `server/noise-protocol/vectors/host-knowledge-v1.json`；adapter 路由见 [Hosted Hermes 契约](host-hermes-integration.md#knowledge-base)。

固定 Hermes 指 [README](../README.md) 中的修订 `caafe5389ae585ef77387a962aee05b1bcf17029`。本文引用的 Hermes 文件和行号都在该修订上核对过。

## D5：检索

约束：中文、日文正文的检索必须可用；现有代码没有 FTS 或 tsvector；Git 正式分支是唯一事实来源；索引滞后不能显示为「没有这份资料」。

| 选项                                                           | 判断                                                                                                                                                          |
| -------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| A. 每次检索直接对正式提交运行 `git grep`（已选）               | 按字节做固定字符串匹配，不依赖分词和 locale；结果总是对应正式提交，没有索引滞后；不在 PostgreSQL 中复制正文                                                   |
| B. PostgreSQL `pg_trgm`：把正式树的文本复制到表中，建 GIN 索引 | 要复制全部正文并维护索引；PostgreSQL 17 文档说明，模式中提取不出三元组时退化为全索引扫描，而两个汉字的查询词很常见；CJK 字符是否算单词字符取决于数据库 locale |
| C. PostgreSQL `tsvector`（`simple` 配置）                      | 不切分没有空格的 CJK 文本，子串查不到。未在本机实测                                                                                                           |
| D. 服务端内嵌检索库（例如 Tantivy 加 CJK 二元切分）            | 新依赖和新索引目录，要处理滞后和重建                                                                                                                          |
| E. `zhparser`、`pg_bigm` 等扩展                                | 官方 `postgres:17` 镜像不带，排除                                                                                                                             |

实测（2026-12-09，macOS，Apple Git 2.54.0）：生成 5,006 个合成文件，共 22.8 MB 的中、日、英文混合文本；其中 6 个文件含探测词，其余是不含探测词的填充文本。提交后对 `HEAD` 运行 `LC_ALL=C git grep -l -F -i -e <词> HEAD`。

| 查询                               | 命中                                  | 耗时                   |
| ---------------------------------- | ------------------------------------- | ---------------------- |
| `发布`（2 字）                     | `archive/README.md`、`work/README.md` | 126 ms（首次，冷缓存） |
| `规范`、`回归测试`、`排查记录`     | 各 1 个正确文件                       | 99–113 ms              |
| `提议`、`デプロイ`、`本番`、`東京` | 各 1 个正确文件                       | 24–26 ms               |
| `staging`、`STAGING`               | 同一文件（ASCII 不区分大小写）        | 23 ms                  |
| `Git 推送`（含空格）               | 1 个正确文件                          | 22 ms                  |
| `版`（1 字）                       | 3 个正确文件                          | 23 ms                  |
| `--all-match -e 发布 -e 回归测试`  | 只有 `work/README.md`                 | 未计时                 |

全部命中正确，没有误报和漏报。生产环境的 git（Debian trixie 2.47.3）尚未在 Linux 上复测。

B 的实测没有运行：本机没有 Docker 和 PostgreSQL，下载的 PostgreSQL 17 二进制被本机执行权限拦截。用户确认 `git grep` 的证据已足够，不再比较 B。

决定：

- 正文检索：`git grep -F -i -z --all-match -e <词1> -e <词2> … <正式提交>`。用户输入按空白切分，多个词按文件取「与」。只对 ASCII 做大小写折叠；不折叠全角与半角，不做简繁转换。
- 文件名和路径检索：服务端对 `git ls-tree -r -z --name-only <正式提交>` 的结果做子串匹配（Unicode 小写）。
- 排序：路径命中在前，其后按命中行数。每页最多 50 条；摘要不超过 200 字符。单次检索超过 3 秒就终止，返回 `limit`。
- 每条结果带库、路径、提交号和行号。
- 检索没有滞后。PRD 中的「索引尚未就绪」状态保留给附件关联（D10）：崩溃或恢复后重建期间使用。

## D6：Agent 工具形状

- 新工具 `mimir_knowledge`，独立工具集 `mimir_knowledge`。插件静态注册，`check_fn` 只在 Hosted 且服务端 `hello` 回答已启用时为真。`mimir_workspace` 的规则不变。
- 新路由：`POST /integration/v1/knowledge`（JSON，`{"op": …}`）和 `POST /integration/v1/knowledge/attachment`（流式返回附件字节）。沿用现有 integration 的 Host、HTTPS、无重定向、无查询串和 `Cache-Control: no-store` 规则。
- 操作：阶段 B 为 `hello`、`libraries`、`list`、`search`、`read`、`attachment`；阶段 C 增加 `register_key`、`stage_conflict`。
- 结果状态：`ok`（`items` 可以为空，表示无结果）、`forbidden`（该库或附件无权限）、`disabled`（服务端未开启或用户已收回 Agent 的知识库访问）、`not_ready`（附件关联正在重建）。凭据无效仍是 HTTP 401，不是结果状态。
- 游标：不透明，服务端签名，绑定账号、授权代次、知识库访问代次、库、提交号和操作。换绑、轮换或撤销后返回 `cursor_expired`。

鉴权（与计划原文不同，用户已确认）：计划原写「按授权代次和连接鉴权」。固定 Hermes 可以在独立的工作进程中运行 cron 任务：`cron/scheduler.py` 的 `_launch_external_cron_worker` 启动 `python -m cron.scheduler --external-worker-file …`，见 `cron/worker_bootstrap.py`。这类进程没有 Gateway 中 adapter 的活连接。进程外发送现在用 `push_only` 连接（`hermes-adapter/mimir/adapter.py` 的 `standalone_send`），而 PRD 不允许纯推送连接访问知识库。如果在工作进程中新建普通连接，又会替换 Gateway 的连接，打断聊天。

决定：知识库路由只用 `Authorization: Bearer <integration token>` 鉴权，检查当前授权代次和知识库访问状态，不要求连接 ID，也不要求 claim。工具在任一进程中都从 Hosted 配对存储读取令牌，与 `standalone_send` 相同，但不建立任何连接。这个令牌本来就是 Agent 的凭据，所以没有扩大信任边界。轮换或断开后令牌失效；收回知识库访问后结果为 `disabled`。KB-10 按凭据验收：仅有 `push_only` 连接句柄不能读库，也不能作为 Noise 设备凭据。进程若另持有效 integration token，则按该 Agent 的当前授权读库，与是否已申请推送句柄无关。

其他平台（用户已确认按 PRD 处理）：PRD 第 4 节规定当前 Agent 的所有任务继承知识库权限，不区分触发来源。所以操作者若在同一 Hermes profile 的其他平台（例如 Telegram 群）启用 `mimir_knowledge` 工具集，那里的消息也能触发知识库读取。服务端不检查 Hermes 的发起者。安装文档须说明这一点，只建议在 `platform_toolsets.mimir` 和 cron 中启用。

## D7：使用提示的注入位置

结论：固定 Hermes 可以逐条附加独立上下文，不改原话。KB-04 的验收方式不需要调整。

| 证据（`caafe538`）                                              | 内容                                                                                                                            |
| --------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------- |
| `gateway/platforms/event.py:109-110`                            | `MessageEvent.channel_prompt`：「Per-channel ephemeral system prompt; applied at API call time, never persisted to transcript」 |
| `gateway/run_turn_runner.py:1268-1287`                          | `_combined_ephemeral_prompt` 把平台上下文、本事件的 `channel_prompt` 和 `channel_overrides` 拼成临时系统提示                    |
| `agent/turn_context.py:1450-1458`、`agent/system_prompt.py:806` | 临时系统提示只在调用 API 时加入；`messages` 不变；不进入缓存的系统提示                                                          |
| `agent/title_generator.py:332`                                  | `build_title_input` 只用用户原话，不读 `channel_prompt`                                                                         |
| `gateway/session_envelope.py:28`、`:167-169`                    | 原生准入保存 `channel_prompt`，只校验它是字符串                                                                                 |
| `gateway/run_agent_cache.py:766-790`                            | 人发的消息记录本条的 `channel_prompt`；内部事件沿用该会话上一条人发消息的值                                                     |
| `gateway/platform_registry.py:92-95`                            | 另一选项 `platform_hint_tool_notes`：静态文字，按工具集加入每会话只构建一次的系统提示                                           |

决定：

- 服务端在 claim 返回的消息行中增加 `"knowledge": true`，只在能力开启且 Agent 有知识库访问时出现。
- adapter 在 `claim_event` 中据此设置 `channel_prompt` 为一段固定的 Mimir 使用提示。提示不含目录、摘要、正文、链接或凭据。
- 不用 `platform_hint_tool_notes`：它在会话开始时固定，收回访问后仍会留在该会话的系统提示中。

已知行为：

- 原生准入记录（Hermes 本地）会保存这段固定文字。
- `agent/agent_init.py:1046-1048` 会打印临时提示的前 60 个字符。
- 内部事件沿用会话上次的提示，所以收回访问后，下一条人发消息之前的内部事件仍可能带着提示。提示不授予权限；工具调用仍由服务端拒绝。
- 运行时证明放在 `script/test-host-e2e`（Linux）：真实 Gateway 中提示每次只出现一次，且不进入会话记录。

## 用户的 Git 克隆地址

- `knowledge_libraries` 的 `clone_url` 使用两段路径。标准 SSH 端口示例：`git@mimir.rothcold.me:rothcold/knowledge-base.git` 和 `git@mimir.rothcold.me:rothcold/hermes.git`。非标准端口使用 `ssh://git@mimir.rothcold.me:2222/rothcold/hermes.git`。
- 用户名区分大小写，不改写。用户名不能安全地用作单个路径段时（例如包含空格、`@` 或 `/`），继续返回 UUID 地址。
- 全局库保留 `knowledge-base`。Agent 库按建库时的库名生成别名：保留字母和数字，ASCII 字母转小写，其他连续字符用一个 `-` 分隔，空名用 `agent`。同一账号内重名依次加 `-2`、`-3`。PG 010 按创建时间、UUID 的顺序为已有库分配别名。解绑、换绑不改变别名。
- 旧 UUID 地址继续有效。Agent 集成接口仍返回 UUID 地址，不向 Gateway 新增披露站点用户名。公钥决定账号，别名不授予访问权。

## D8：Agent 密钥的本机保存和使用

- 算法：Ed25519。adapter 用 `cryptography` 生成密钥。`cryptography==50.0.2` 是固定 Hermes 的核心直接依赖（Hermes `pyproject.toml` 第 117 行），adapter 不需要新依赖，wheel 声明的依赖不变。
- 文件：`$HERMES_HOME/mimir/knowledge/` 目录权限 0700，沿用配对存储的属主和权限检查。其中有 `id_ed25519`（0600，OpenSSH 格式私钥）、`id_ed25519.pub`、`known_hosts`（服务端主机公钥，来自已认证的 `hello`）和 `request.json`（`request_id` 与公钥指纹）。私钥只写这个文件。
- Agent 使用：工具的 `hello` 结果给出 clone 命令，例如：

  `git clone -c core.sshCommand='ssh -F /dev/null -i <私钥路径> -o IdentitiesOnly=yes -o UserKnownHostsFile=<known_hosts 路径> -o StrictHostKeyChecking=yes' ssh://git@<主机>:<端口>/<库 UUID>.git`

  模型只看到路径，看不到私钥。Agent 主机需要系统的 `ssh` 和 `git`。

- 限制：Agent 的终端工具与 adapter 是同一系统用户，能读这个文件。Mimir 不能阻止，只保证 Mimir 自己不读取、不传输、不记录私钥。
- 全站公钥表：放在 `rothcold_host` 下单独版本化的控制 schema。唯一键是公钥本体的 SHA-256，忽略注释。
  - 用户删除自己的公钥：删除该行，之后可以重新添加。
  - Agent 公钥被撤销：保留指纹墓碑，同一把钥永远不能再登记。
  - 恢复备份：Agent 公钥全部改为墓碑；用户公钥全部删除。
  - 每个登记请求带唯一 `request_id`；回执丢失后重试返回原结果。
- 接受的类型：Agent 只接受 `ssh-ed25519`。用户接受 `ssh-ed25519`、`sk-ssh-ed25519@openssh.com`、`ecdsa-sha2-nistp256` 和不少于 3072 位的 `ssh-rsa`。客户端和服务端都拒绝含 `PRIVATE KEY` 或 `openssh-key-v1` 的输入。

## D9：控制消息

- claim 可返回新的控制行 `{"knowledge_key": true, "request_id": "<uuid>", "reason": "initial"|"regenerate"}`。
- 只发给已经调用过 `hello` 并声明 `knowledge_v1` 的连接。原因：现有 adapter 把不认识的 claim 行当作消息，调用 `admit(row)` 并读取 `row['chat']`（`adapter.py:461`），会反复出错。旧 adapter 不调用 `hello`，所以不会收到，请求保持等待。
- 服务端为每个授权保存至多一条未完成的请求。60 秒内没有回报就在下一次 claim 时重发。`regenerate` 生成新的 `request_id`，并在同一事务中撤销旧公钥。
- adapter 按 `request_id` 幂等：同一请求重复收到时，重报已保存的同一公钥，不重新生成。
- 服务端只接受当前授权代次中与未完成请求匹配的 `register_key`。迟到的回报、已换绑 Agent 的回报和过期请求都返回 `stale`，不改变当前授权。
- 控制行不占用消息队列；聊天投递不等待密钥登记。

## D10：附件引用语法和关联

- 引用语法：文本中的 `mimir://attachment/<uuid>`，通常写成 Markdown 链接或图片的目标。服务端只识别这一种精确格式。
- 上传：Noise `Upload` 增加用途 `knowledge`，并带目标库。`host_attachments` 的 `purpose` 增加 `knowledge`，新增 `library` 列（迁移 009）。在关联生效前，附件处于暂存状态。
- 关联：每次正式分支更新后，从正式树派生（库、路径、附件）关联。只有满足以下两条的引用才是有效关联：附件属于同一账号，用途为 `knowledge`，上传时选定的库就是这座库；引用出现在该库正式树的某个文件中。聊天附件、别的库的附件和猜出的 ID 都不构成关联，编辑器把它们显示为无效引用。
- 读取：Agent 调用 `attachment {library, path, attachment}`。服务端检查当前正式提交中存在这条关联，且该身份能读这座库。旧提交、提议分支和工作分支都不授予读取权限。
- 配额：沿用工作区总量 1 GiB（计入知识库附件）和单文件 25 MiB。
- 回收（与计划原文不同，用户已确认）：计划原写「复用 24 小时孤立回收规则」，但 `docs/host-runtime-runbook.md` 第 68 行说明 Hosted 的这项回收仍是 M4 工作，尚未实现。决定在阶段 B 为知识库附件单独实现回收：从未关联的暂存上传超过 24 小时后删除；关联后又被移除引用超过 30 天后删除。30 天内用户若用 Git 恢复引用，读取权限随之恢复。

## D11：合并和冲突计算位置

- 三方合并只在服务端计算，使用 `git merge-tree --write-tree --merge-base`（Debian trixie 的 git 2.47.3 支持）。Web 和 iPhone 只展示结果并提交选择。
- 编辑器保存带基线提交。基线不是当前正式提交时，服务端先尝试三方合并：无冲突就提交（全局提议仍要用户重新确认新差异）；有冲突就生成待处理项，不覆盖。
- 冲突暂存（Agent 默认路径）不另设上传格式：
  1. Agent 把候选提交推到 `work/<身份 ID>/<名称>`；在全局库则推到 `proposals/<身份 ID>/<名称>`。推送按 D4 校验，按 D12 限额。
  2. Agent 调用 `stage_conflict {library, ref, base, request_id}`。
  3. 服务端把该提交复制到 `refs/mimir/pending/<待处理 ID>`，然后才返回待处理 ID。之后 Agent 离线或删除分支都不会丢稿。
- 双端解决（2026-12-10 修订，原因见下）：
  - 服务端按文件给出基线、当前正式版和本次修改的文本（每个不超过单文件上限）。
  - 冲突区由服务端对三份文本做行级三方合并算出（与 xdiff 相同，相接的修改也算同一区），不从带上下文的展示差异推算。`knowledge_conflict_file` 带算出冲突区所用的正式提交 `current`。
  - 逐区解决：客户端只提交每个冲突区选「当前版」还是「本次修改」（`{"type":"regions","choices":[...]}`，按冲突区顺序）。服务端把选择用到冲突区，冲突区以外双方不冲突的修改自动保留，生成该文件全文，存进草稿并在 `knowledge_conflict_file` 的草稿里返回。客户端不自行拼接全文。正式提交变了以后，逐区草稿作废，该文件回到未解决。
  - 所见版本（2026-12-10 第二次复审）：`knowledge_resolve_file` 必须带用户解决时看到的 `knowledge_conflict_file` 的 `current`。正式分支已变时服务端拒绝保存（`conflict`），客户端重新读取冲突区。否则冲突区数目不变时，旧选择会套到另一处冲突上，并被标为已解决。
  - 整文件选择（当前版、本次修改、删除）不随正式提交作废。手工全文编辑与逐区草稿相同，正式提交变了以后作废，因为全文基于用户当时看到的当前版。
  - 发布前预览：`knowledge_conflict_preview` 按当前草稿生成发布时将使用的合并提交（父提交为正式提交和候选提交），返回其 ID `preview`，不移动正式分支。客户端用 `knowledge_changes` 和 `knowledge_diff`（以 `current` 为基线）显示整棵树的差异，包括没有冲突、由服务端自动合入的文件。
  - 发布：`knowledge_publish_resolution` 必须带用户看过的 `preview`。服务端在库锁内按草稿重新生成树；正式提交、候选提交或树与预览不同（例如另一台设备改了草稿）都拒绝，提示重新预览。没有 `preview` 的请求无效，不退回到客户端拼接的全文。正式分支已变时，发布先以 `conflict` 拒绝，不读取已作废的草稿；预览遇到在旧正式提交上保存、已作废的草稿也返回 `conflict`（未解决的文件仍返回 `invalid`），客户端据此重新读取冲突。
  - 修订原因：原方案由客户端从当前版加冲突区拼全文，冲突区又按三行上下文推算，会丢掉冲突区附近 Agent 的无冲突修改；预览也只含冲突文件，发布却含整棵合并树；发布只绑定正式提交，不绑定草稿。
  - 客户端提交手工编辑的全文：整条请求编码后放得进一条 Noise 记录时内联（`{"type":"inline"}`）；否则先用 `knowledge_upload`（用途 `text`）暂存，再按 ID 引用（`{"type":"staged"}`）。原因是一条 Noise 请求的密文不超过 65,535 字节，JSON 转义会使文本变长。
  - 读取同理：`knowledge_file` 的编码结果不超过 512 KiB 时带 `text`；否则只带 `download`，客户端用现有 `Download` 分块读取。保存和编辑器保存使用相同规则。`knowledge_conflict_file` 里的草稿全文也一样：放不进一条结果时只带 `download`。
  - 服务端以「正式提交、候选提交」为父生成合并提交（即预览提交），按 D4 校验，用比较并交换更新正式分支。
  - 草稿保存在服务端的待处理项中。期间正式分支再变时，保留草稿，重新计算，用户再确认。
- 高级路径：Agent 推工作分支，用户在本地解决后以自己的身份推 `main`。服务端确认正式分支包含该候选提交后，才结束待处理项。
- 全局库的冲突暂存：Agent 对自己的提议分支调用 `stage_conflict` 时，同一候选的待批准提议关闭为过期，由冲突项取代，用户在冲突流程中解决。同一请求或同一分支和候选重复暂存，返回同一个待处理 ID。
- 全局库还没有正式提交时，Agent 的提议照常进入待处理：`knowledge_proposal` 的 `current` 为空字符串，`result` 为候选提交，批准即以候选提交创建正式分支。`knowledge_changes` 和 `knowledge_diff` 的 `base` 为空字符串时表示空树。
- 批准、拒绝、忽略和发布都在库锁内重新读取待处理项状态，再移动正式分支；已被另一端处理的项不再移动正式分支。会改同一待处理项的其他写入也拿同一把库锁：保存草稿、Agent 暂存冲突、记录 Git 推送（提议更新、正式分支合入后关闭）。因此发布读到的草稿在移动正式分支前不会被改；Agent 更新提议和用户批准按先后进行，批准失败时正式分支不动。Agent 已更新的提议（状态为过期）再批准时，提示重新审阅新差异。库锁只在一个服务进程内有效：`host-podman` 的部署只有一个 `rothcold-host` 容器；改成多进程前须换成数据库锁。
- Agent 的推送分支：`libraries` 结果给每个库带 `branch_prefix`（全局库为 `refs/heads/proposals/<身份 ID>/`，Agent 库为 `refs/heads/work/<身份 ID>/`）。新配对的 Agent 只凭工具结果就能命名第一个分支。

## D12：配额

初值如下。阶段 R 压测后可以调整，但调整须记录在本节。

| 项目                               | 上限                                                                                     | 超限时                                                                 |
| ---------------------------------- | ---------------------------------------------------------------------------------------- | ---------------------------------------------------------------------- |
| 单个文本文件                       | 512 KiB（Noise 读写超出单条记录时走分块传输，见 D11）                                    | Git：`remote: Mimir: file too large <路径>`；客户端和 adapter：`limit` |
| 单库正式树                         | 10,000 个文件，正文合计 64 MiB                                                           | 同上，整批拒绝                                                         |
| 单库磁盘（含历史、提议和工作分支） | 256 MiB                                                                                  | 推送和保存被拒绝；仍可读取和删除                                       |
| 每账号知识库磁盘合计               | 1 GiB（不含附件）                                                                        | 同上                                                                   |
| 单次推送                           | pack 32 MiB（`receive.maxInputSize`），最多 1,000 个新提交                               | 整批拒绝                                                               |
| 单次导入                           | ZIP 32 MiB，解压后 64 MiB，最多 5,000 个条目，压缩比不超过 100:1                         | 预览阶段拒绝，不写入                                                   |
| 保留的导入预览                     | 每账号最多 4 份、80 MiB；全服务最多 32 份、256 MiB；有效期 30 分钟                       | 新预览返回 `limit`，不替换已有预览，不写入 Git                         |
| 检索                               | 每账号每分钟 60 次（设备和 Agent 分开计数）；每账号同时 2 个；全服务同时 8 个；单次 3 秒 | `rate_limited` 或 `limit`，可退避重试                                  |
| Git 会话                           | 每账号同时 4 个；全服务同时 32 个；每身份每小时 120 次 fetch 或 push                     | SSH 拒绝并提示稍后重试                                                 |
| adapter 读取附件                   | 单文件 25 MiB；每账号每天 2 GiB                                                          | `limit`                                                                |
| 待处理项                           | 每座库最多 50 个未决提议和 20 个冲突项                                                   | 新提议或暂存被拒绝，并说明原因                                         |
| 公钥                               | 每账号最多 10 把用户公钥；每个 Agent 绑定同时只有 1 把有效公钥                           | `limit`                                                                |

计量规则（2026-12-12，用户确认）：

- Agent 附件流量按账号和 UTC 自然日累计，每天 00:00 重置。Hosted PostgreSQL 只保留该账号最近一天的计数，首次跨日下载时替换。服务重启、换钥或换库不重置额度。通过授权和引用检查后，在发送前按文件大小预扣；只读元数据不扣额度。
- 磁盘按写入开始时的用量检查。允许本次写入越过上限；下次写入时如已超限，拒绝新增内容，仍允许读取和纯删除。单库和账号上限不变。

导入预览与暂存 ZIP 分开计量。同一上传的每次预览均占用名额，包括空预览。按预览结构、基线提交、文件与条目列表、路径和正文的分配容量计量。取消或成功确认后释放名额；接收下一份预览前清除过期项。

超限结果只说明规则和路径，不回显正文。
