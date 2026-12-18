# 用 Docker Compose 启动 Hosted Hermes 测试实例

要通过 `/mimir-connect` 配对并测试知识库，请按 [Hermes Compose README](../hermes-compose/README.md) 操作，无需手动填写集成令牌。下文只适用于手动令牌模式。

这是保留给手测和已有授权的手动模式，不是普通用户的[一句话接入入口](host-connect-plan.md)。每个实例只连接一个独立测试工作区，使用该工作区有权的设备通过兼容接口签发的集成令牌。新版 Web 设置页不再显示令牌。不要使用网站密码、Noise 设备凭据或个人 Hermes profile。同一 workspace 的新 Gateway 可能接管连接，使旧 Gateway 失效；不要对同一项目使用 `--scale`，也不要让两个项目使用同一个 workspace。

## 1. 单独测试原生安装

需要 Docker Engine 和 Compose v2 或更高版本。若已运行 `script/build`，直接使用 `dist/mimir.bundle`。如果只想构建插件，在仓库根目录用 uv 0.13.9 和独立的 Hermes CPython 3.14 venv 执行：

```sh
# 使用独立的工具目录（含 venv/bin/python）。
export HERMES_SOURCE=/path/to/hermes-tools
script/uv lock --check --no-build
script/uv build --wheel --no-sources --out-dir ../dist
script/build-hermes-plugin dist/hermes_mimir-1.0.1-py3-none-any.whl dist/mimir.bundle
```

```sh
cd hermes-compose
./gateway gateway-a install
```

首次手测请用新的项目名。安装不需要 `gateway-a.env`、CA、工作区令牌或模型密钥。安装容器没有网络；Docker 首次使用时仍需拉取固定 digest 的官方镜像。它在项目专属 `profile` 卷内从只读 bundle 创建 Git 源，然后运行 `hermes plugins install file://… --ref <固定提交>`。阅读 Hermes 提示，确认后启用。看到 `mimir enabled at …` 表示实际安装记录、检出提交和启用状态验证通过。未启动 Gateway，也未发起配对或模型调用。

重复运行不会覆盖插件。需要免交互时，由操作员明确运行 `./gateway gateway-a install --enable`；原生扫描和策略仍然生效。旧版用只读目录挂载插件，不能作为原生安装记录。不要删除旧卷来迁移；另选新项目名，并在连接同一测试工作区之前停掉旧 Gateway。若只测安装，到此即可。仅清理不再需要的安装测试卷：`docker compose -p gateway-a --env-file /dev/null -f compose.install.yaml down -v`。

## 2. 配置 Hosted 手测并启动

当前手测域名使用公开 CA。Web `:8765` 和连接器 `:8769` 由不同进程提供服务，引用同一套 Web 域名证书；容器默认用系统信任根，不需要复制证书。如果旧的项目 env 文件仍指向 IP，请由操作员改为下面的域名再重建容器。其他使用私有 CA 的部署可显式添加 `-f compose.ca.yaml`，设置 `ROTHCOLD_CA_FILE` 到经过独立核验的公开 CA 文件。不要挂载服务器私钥。

在 `hermes-compose/` 下以**非 root 用户**操作。分别创建权限为 `0600` 的文件；当前部署每份文件只要填写 `ROTHCOLD_AGENT_INTEGRATION_TOKEN` 和 `MINIMAX_API_KEY`。不要把值放到命令行；值可用单引号括起来以保留 `$` 等字符。当前部署不用设置 `ROTHCOLD_CA_FILE`。

```sh
(umask 077; set -C; cat .env.example > gateway-a.env)
(umask 077; set -C; cat .env.example > gateway-b.env)
```

`ROTHCOLD_AGENT_INTEGRATION_ENDPOINT` 默认填当前部署的 `https://agent-dev.rothcold.me:8769`，可改为该环境的 Hosted 集成 HTTPS origin（不是 Web `:8765` 或原生 Noise `:8768`）。镜像固定到官方 Hermes v0.23.3 的多架构 digest，模型配置为国际站 `minimax.io` 的 `MiniMax-M2.7`。

下面适用于**当前 Linux 部署同机**：已确认 Docker bridge 的源地址不在 `192.168.31.0/24` 的 ingress ACL 内，而 host 网络能连通。只在信任该容器可访问宿主机本地网络服务时使用 host 网络；它共享宿主机网络命名空间。不改 ingress 规则。在**另一台 LAN Docker 主机**上，去掉 `--host`，使用默认 bridge。两种模式都不发布端口、不挂载 Docker socket，并关闭 Hermes 的 OpenAI 兼容 API、Webapp 和独立 dashboard。v0.23.3 本身仍为本地会话在 `127.0.0.1` 开一个随机端口；使用 host 网络时宿主机上的进程也能访问该本地端口。

```sh
./gateway --host gateway-a up -d
# 如果还要启动 B，先为 B 安装，再用另一个测试工作区的授权。
./gateway gateway-b install
./gateway --host gateway-b up -d
```

`./gateway` 把项目名传给 Compose 的 `-p`，并通过 `--env-file` 读取项目名对应的 `.env` 文件。每个项目使用自己的 Docker `profile` 卷。Docker 的 `init: true` 启用镜像支持的直接初始化路径；镜像仍以非 root 用户运行 Gateway，但不会再由 s6 启动第二个 Gateway。会话、原生插件和配置都保存在各自的卷。首次安装从 `config.yaml` 写入测试设置，只有 Hermes 原生命令负责启用插件。启动和重启 Gateway 只检查安装，不覆盖配置、不重新安装，也不挂载宿主机插件目录。不要改成个人 `~/.hermes`。`.env` 副本已被 Git 忽略，但有 Docker 管理权限的用户仍可读取容器环境；仅用于受信任的手测机。

## 3. 查看状态、重启和清理

```sh
./gateway --host gateway-a ps
./gateway --host gateway-a logs --tail=80 gateway  # 仅本机查看

./gateway --host gateway-a restart  # 保留 profile，不重读 env 文件
# 更新 token、API key 或证书后：
./gateway --host gateway-a up -d --force-recreate

./gateway --host gateway-a down     # 删除容器，保留 profile
# 确认项目名后执行：永久删除 A 的本地 profile，不影响 B。
./gateway --host gateway-a down -v
```

排查时先确认 `:8769`、源地址 ACL、证书可读及是否与 endpoint 匹配，再核对 workspace 授权是否仍然有效。不要关闭 TLS 校验，不要粘贴 env、原始日志、`docker inspect` 或完整 `docker compose config` 输出；仅检查配置时用 `./gateway --host gateway-a config --quiet`。`up`/`ps` 本身不是端到端验收；发送消息可能产生 MiniMax 费用。`down -v` 不会撤销 Hosted 授权；手测结束后在该 workspace 的设置中撤销授权，并安全删除该实例的 `.env` 副本。
