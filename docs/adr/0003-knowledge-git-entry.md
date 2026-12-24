# ADR 0003：知识库的 Git 入口、仓库存储、ref 规则与内容校验

- 状态：已接受（用户于 2026-12-09 确认 [开发计划](../knowledge-base-plan.md)阶段 0 的 D1–D4）。已实现于 `server/src/knowledge/` 和 `host-podman/git/`（验证状态见[发布清单](../knowledge-base-checklist.md)），不授权部署。
- 日期：2026-12-09
- 范围：只用于官方 Hosted 的知识库。不改变自托管、SQLite v8、`/adapter/*`、`selfhost` 模式或 Noise 业务通道。
- 关联：[知识库 PRD](../knowledge-base-prd.md)、[知识库契约（D5–D12）](../knowledge-base-contract.md)、[ADR 0002](0002-noise-client-transport.md)、[Hosted Hermes 契约](../host-hermes-integration.md)。

## 已核实的现状

| 事实                                                                                                                                                                                               | 来源                                                                    |
| -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------- |
| Hosted 服务端镜像只装 `ca-certificates` 和 `libsqlite3-0`，没有 `git` 和 `ssh`。                                                                                                                   | `host-podman/Containerfile`                                             |
| 服务端容器只读，丢弃全部能力，使用宿主网络，只经 Unix socket 连接 PostgreSQL。                                                                                                                     | `host-podman/quadlet/rothcold-host.container`                           |
| 只有 `server/` 打开数据库。                                                                                                                                                                        | 根目录 `AGENTS.md`                                                      |
| 夜间备份先 `pg_dump`，再用 restic 备份整个数据目录。两者不是同一时间点。                                                                                                                           | `host-podman/bin/rothcold-backup`                                       |
| 新账号的文件在 `data/workspaces/<账号>/`；迁移来的所有者账号的附件在 `data/attachments/`，删号只删除该目录。                                                                                       | `server/src/host_state.rs` 的 `attachment_path`、`remove_account_files` |
| Debian trixie 提供 git `2.47.3-0+deb13u1` 和 OpenSSH `10.0p1-7+deb13u4`。                                                                                                                          | sources.debian.org，2026-12-09 查询                                     |
| `russh` 最新稳定版 0.66.1（2026-12-05）。RustSec 有 7 条 russh 公告，其中 6 条在 2026 年；RUSTSEC-2024-0450、2026-0154、2026-0493、2026-0494、2026-0496 都是未检查长度或预认证阶段的内存分配问题。 | crates.io、rustsec/advisory-db，2026-12-09 查询                         |

## D1：Git 入口的协议和实现

PRD 用公钥识别用户和 Agent，所以用 SSH 传输。比较四个选项：

| 选项                                                                                 | 优点                                                                      | 缺点                                                                                     |
| ------------------------------------------------------------------------------------ | ------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------- |
| A. 服务端内嵌 SSH（`russh`），子进程运行 `git upload-pack`/`receive-pack`            | 一个进程；撤销时可直接关闭会话                                            | SSH 协议安全由本项目承担；russh 近一年公告多且多为预认证内存问题；仍需在镜像中安装 `git` |
| B. 独立 OpenSSH 容器只做 SSH 终止和公钥查询；授权、仓库和 git 进程都在服务端（已选） | SSH 由维护成熟的 OpenSSH 处理；仓库只有一个写入进程；只有服务端访问数据库 | 新增一个容器、一个公网 TCP 端口和一个私有 Unix socket                                    |
| C. 独立 Git 平台（Forgejo、Gitea、Soft Serve 等）加授权回调                          | 现成功能多                                                                | 自带账号、权限、数据库和备份，与 Hosted 账号隔离和审批规则重复；攻击面最大               |
| D. 经 Caddy 的 Git smart HTTP                                                        | 不开新端口                                                                | 需要 HTTP 凭据，不符合 PRD 的公钥身份；Caddy 不能按公钥鉴权                              |

选 B，具体做法：

1. 新容器 `rothcold-git` 使用 Debian trixie 的 `openssh-server`，以非 root 用户运行，所有客户端都以 `git@` 登录。它只监听 TCP 端口 2222；不挂数据卷，不连 PostgreSQL，不保存仓库。Caddy 不能转发 SSH，所以这个端口直接对公网开放。
2. `AuthorizedKeysCommand` 调用 `rothcold-agent git-auth <type> <key>`，经新的私有 Unix socket 询问服务端。服务端查全站公钥表（D8）。已登记的公钥得到一行 `restrict,command="rothcold-agent git-serve <key-id>" <key>`；未登记的公钥得到空结果。
3. `git-serve` 把 `SSH_ORIGINAL_COMMAND` 和标准输入输出转给服务端。服务端每次重新检查当前身份、库和读写权限，然后在服务端容器中启动 `git upload-pack` 或 `git receive-pack`。服务端镜像增加 Debian `git` 包。
4. 用户复制的地址为 `git@<主机>:<用户名>/<库别名>.git`，非标准端口或 IPv6 使用 `ssh://git@<主机>:<端口>/<用户名>/<库别名>.git`。保留原来的 UUID 地址。先用公钥确定账号，再在该账号内精确匹配用户名和库别名。路径不能选择账号、数据库 schema 或磁盘目录。仍按库 UUID 和当前授权检查权限；库不存在和无权访问返回同一个结果。
5. 撤销：每条 SSH 命令（包括 ControlMaster 复用连接上的新命令）和每次 pre-receive 都回服务端重查。正在传输的 fetch 可以结束；下一次操作被拒绝，符合 PRD「下一次操作」的要求。
6. 限流：sshd 的 `MaxStartups`、`MaxSessions`、`LoginGraceTime`，加服务端按账号的并发和速率限制（D12）。
7. 日志：sshd 只记连接、公钥指纹和结果；服务端只记库、动作、结果和提交号，不记正文。

用户已批准的部署项：新增公网 TCP 端口 2222、新容器 `rothcold-git`、服务端镜像加 Debian `git` 包。sshd 主机密钥的生成和轮换写入阶段 A 的运维手册；实际部署仍须另行批准。客户端怎样核验主机密钥：Agent 从已认证的 `/integration/v1/knowledge` 取得 `known_hosts`（D8）；用户在 Settings 中看到主机密钥指纹。

## D2：仓库存储和备份一致性

- 路径：`<data>/workspaces/<账号 UUID>/knowledge/<库 UUID>.git`，裸仓库。迁移来的所有者账号也使用这个路径，不放进 `data/attachments/`。阶段 R 修改删号逻辑，让它对该账号也删除 `workspaces/<账号 UUID>/`。
- 只有服务端进程写仓库（D1 选 B 时成立）。每座库有一把进程内锁，ref 更新和备份快照都持有它。
- 备份：restic 在推送进行中复制仓库，可能得到 ref 指向未复制对象的坏仓库。restic 排除 `workspaces/*/knowledge/`；在 `pg_dump` 之后运行 `rothcold-agent knowledge snapshot <staging>`，逐库持锁写 `git bundle create --all`，再由 restic 备份 staging。这样每座库内部一致，且仓库快照不早于数据库快照。
- 恢复识别（2026-12-12，用户确认）：采用显式恢复。运行中的服务逐库持锁生成 bundle，区分空库和缺失的 bundle。恢复清单只随备份保存，正常备份不写线上密钥状态。不用数据库和磁盘双标记自动判定恢复：两次写入之间中断会把正常启动误判为回滚。
- 恢复时先停服。恢复命令先重放独立保存的删号台账，再按恢复清单核对账号、库和 bundle。缺少必要证据、校验失败或对账中断时不开放访问；不能把缺失的仓库当作空库新建。
- 恢复后对账（Git 正式分支是唯一事实来源）：
  - 正式提交指针、附件关联按 Git `main` 重建。
  - 数据库中有记录、Git 中没有 ref 的提议和冲突项标为失效。
  - Git 中有、数据库中没有记录的非正式 ref 删除。它们不是正式内容。
  - 无法证明撤销记录新于备份，所以所有 Agent 公钥作废，等待换钥；用户公钥删除，用户须重新上传。
  - 删号台账不在快照中，照旧先执行，已删账号不复活。
- 未采用：把 Git 对象存进 PostgreSQL（等于重写 Git 存储）；文件系统快照（依赖宿主文件系统）；备份期间全局停写（推送会停几分钟）。

## D3：ref 规则

身份分三类：用户（个人公钥或 Mimir 编辑器）、当前绑定的 Agent（Agent 公钥）、服务端内部操作。

| ref                                           | 用途                                 | 用户                                       | 当前 Agent                                            |
| --------------------------------------------- | ------------------------------------ | ------------------------------------------ | ----------------------------------------------------- |
| `refs/heads/main`                             | 正式分支；`HEAD` 固定指向它          | 自有的任一库：只能快进                     | 只限自己绑定的 Agent 库：只能快进。全局库：拒绝       |
| `refs/heads/proposals/<Agent 身份 ID>/<名称>` | 全局库的提议                         | 不能推送；拒绝提议时由服务端删除           | 只限全局库和自己的前缀：创建、快进、删除              |
| `refs/heads/work/<身份 ID>/<名称>`            | 冲突暂存和高级冲突路径的工作分支     | 自有的任一库、自己的前缀：创建、快进、删除 | 只限自己绑定的 Agent 库和自己的前缀：创建、快进、删除 |
| `refs/mimir/*`                                | 服务端私有（冲突暂存副本、批准快照） | 拒绝                                       | 拒绝                                                  |
| 标签、notes 和其他所有 ref                    | 无                                   | 拒绝                                       | 拒绝                                                  |

- 任何人都不能删除 `main`，任何 ref 都不能非快进更新。PRD 禁止 Agent 强推；为规则一致，用户也不能强推。需要改基线时推新名称。
- 全局库中 Agent 的备用分支就是提议，所以 Agent 在全局库没有 `work/` 前缀。
- 可见性按请求设置 `uploadpack.hideRefs`：Agent 在全局库只看到 `main` 和自己的提议；在自己的 Agent 库只看到 `main` 和自己的工作分支；用户看到 `main`、全部提议和工作分支；`refs/mimir/*` 对所有人隐藏。保持 Git 默认值，不允许按对象 ID 取隐藏的提交。
- 执行位置：服务端拥有的 pre-receive 钩子，对整批 ref 更新一起判定，任一项不合规则整批拒绝。服务端启动 `git receive-pack` 时用 `-c` 设置 `core.hooksPath`（服务端目录）、`receive.fsckObjects=true`、`receive.denyNonFastForwards=true`、`receive.advertisePushOptions=false` 和 `receive.maxInputSize`。客户端不能推送仓库配置。
- 服务端为每次 ref 更新记录实际推送身份、旧值和新值。提交里的 author 字段只作展示。

## D4：内容校验

导入器、编辑器保存和 Git 推送钩子调用同一个 Rust 模块。

- 检查范围：枚举推送隔离区（`GIT_QUARANTINE_PATH`）中的全部对象，不只检查最终树，也不只检查可达对象。拒绝 tag 对象。
- 文本：严格合法的 UTF-8；允许开头的 BOM；拒绝 NUL、除 TAB、LF、CR、FF 以外的 C0 控制字符和 DEL。按内容判定，不按扩展名判定。
- tree 条目模式只允许 `100644` 和 `040000`。拒绝 `100755`（可执行）、`120000`（符号链接）和 `160000`（子模块）。
- 路径的每一段：
  - 非空，不是 `.` 或 `..`，使用 NFC。
  - 不含 `\`、控制字符和 `<>:"|?*`；首尾不是空格；末尾不是 `.`。
  - 不以 `.git` 开头（不区分大小写，包括 `.gitmodules` 和 `.gitattributes`）。
  - 不是 Windows 保留名（`CON`、`PRN`、`AUX`、`NUL`、`COM1`–`COM9`、`LPT1`–`LPT9`，带扩展名时也拒绝）。
  - 单段不超过 255 字节；完整路径不超过 1024 字节；深度不超过 16 层。
  - 同一目录中，NFC 加大小写折叠后相同的两个名称算碰撞，拒绝。这样 macOS、iPhone 和 Windows 检出时不会互相覆盖。不同目录中的同名文件（例如 `work/README.md` 与 `archive/README.md`）允许。
- `receive.fsckObjects` 作为底线，覆盖 git 自带的 `.git` 路径变体（HFS、NTFS）检查。
- 提交对象：author 和 committer 只作展示；不校验签名；提交说明不超过 64 KiB；允许合并提交。
- 单文件大小、文件数、推送大小和提交数的上限见 D12。
- 被拒绝时，Git 客户端看到 `remote: Mimir: <规则> <路径>`，不回显正文。导入预览把不合规的项列为跳过项，不静默改名。
