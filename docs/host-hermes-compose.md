# 用 Docker Compose 启动 Hosted Hermes 测试实例

每个实例只连接一个独立的 **测试账号 / workspace**；用该 workspace 的 owner 在 Web 设置中创建 Hermes 集成授权，保存一次性显示的 integration token。不要使用网站密码、Noise 设备凭据或个人 Hermes profile。同一 workspace 的新 Gateway 可能接管连接，使旧 Gateway 失效；不要对同一项目使用 `--scale`，也不要让两个项目使用同一个 workspace。

## 1. 准备插件和公开证书

需要 Docker Engine 和 Compose v2。在仓库根目录，把与当前版本匹配的 adapter-only wheel 放到 `dist/`（只留一个 `.whl`）。如果只有干净的源码检出，可用仓库要求的 uv 0.13.9 和独立的 Hermes CPython 3.14 venv 构建 wheel，不必构建服务端：

```sh
# 仅在还没有 wheel 时执行；使用独立的工具目录（含 venv/bin/python）。
export HERMES_SOURCE=/path/to/hermes-tools
script/uv lock --check --no-build
script/uv build --wheel --no-sources --out-dir ../dist
```

```sh
# 从仓库根目录执行；如已 staging，先移走旧的 hermes-compose/.staged/plugins。
python3 -I -S script/stage-wheel.py dist/*.whl hermes-compose/.staged/plugins
chmod -R a+rX hermes-compose/.staged/plugins

# 当前 LAN 部署：只复制公开 CA 证书，不复制私钥，不修改原文件权限。
install -m 0644 \
  "$HOME/.local/state/rothcold-agent/deployments/lan-web-20261126-234028-o4TaIy/tls/ca.crt" \
  hermes-compose/.staged/lan-ca.crt
cd hermes-compose || exit
```

如果换了一台 LAN 主机或部署，请通过可信渠道取得该部署的公开 `ca.crt`，并核对指纹再复制。容器把证书追加到系统信任根；仍校验证书及主机名 / IP。Hermes 用 HTTPS CA，不使用浏览器 / iPhone 的 Noise pin。

## 2. 启动两个独立实例

在 `hermes-compose/` 下以**非 root 用户**操作。分别创建权限为 `0600` 的文件；编辑每份文件，填写该 workspace 的独立 token 和你自己的国际站 MiniMax API key（不要把值放到命令行）。密钥值可用单引号括起来以保留 `$` 等字符。`ROTHCOLD_CA_FILE` 填 `pwd` 显示的绝对目录加 `/.staged/lan-ca.crt`。

```sh
(umask 077; set -C; cat .env.example > gateway-a.env)
(umask 077; set -C; cat .env.example > gateway-b.env)
```

`ROTHCOLD_AGENT_INTEGRATION_ENDPOINT` 默认填当前部署的 `https://192.168.31.183:8769`，可改为该环境的 Hosted 集成 HTTPS origin（不是 Web `:8765` 或原生 Noise `:8768`）。镜像固定到官方 Hermes v0.23.3 的多架构 digest，模型配置为国际站 `minimax.io` 的 `MiniMax-M2.7`。

下面适用于**当前 Linux 部署同机**：已确认 Docker bridge 的源地址不在 `192.168.31.0/24` 的 ingress ACL 内，而 host 网络能连通。只在信任该容器可访问宿主机本地网络服务时使用 host 网络；它共享宿主机网络命名空间。不改 ingress 规则。在**另一台 LAN Docker 主机**上，去掉 `-f compose.host.yaml`，使用默认 bridge。两种模式都不发布端口、不挂载 Docker socket，并关闭 Hermes 的 OpenAI 兼容 API、Webapp 和独立 dashboard。v0.23.3 本身仍为本地会话在 `127.0.0.1` 开一个随机端口；使用 host 网络时宿主机上的进程也能访问该本地端口。

```sh
gateway() {
  [ "$(id -u)" -ne 0 ] || { echo 'Do not run as root' >&2; return 1; }
  project=$1; shift
  env -u ROTHCOLD_AGENT_INTEGRATION_ENDPOINT -u ROTHCOLD_AGENT_INTEGRATION_TOKEN \
    -u ROTHCOLD_CA_FILE -u MINIMAX_API_KEY \
    docker compose -f compose.yaml -f compose.host.yaml \
    -p "$project" --env-file "$project.env" "$@"
}
gateway gateway-a up -d
gateway gateway-b up -d
```

每个项目使用自己的 Docker `profile` 卷。profile 内的会话和状态会保留，启动时用仓库的 `config.yaml` 覆盖 profile 配置。不要改成个人 `~/.hermes`。`.env` 副本已被 Git 忽略，但有 Docker 管理权限的用户仍可读取容器环境；仅用于受信任的手测机。

## 3. 查看状态、重启和清理

```sh
gateway gateway-a ps
gateway gateway-a logs --tail=80 gateway  # 仅本机查看，不直接分享原始日志

gateway gateway-a restart               # 保留 profile，不重读 env 文件
# 更新 token、API key 或证书后：
gateway gateway-a up -d --force-recreate

gateway gateway-a down                  # 删除容器，保留 profile
# 确认项目名后执行：永久删除 A 的本地 profile，不影响 B。
gateway gateway-a down -v
```

排查时先确认 `:8769`、源地址 ACL、证书可读及是否与 endpoint 匹配，再核对 workspace 授权是否仍然有效。不要关闭 TLS 校验，不要粘贴 env、`docker inspect` 或完整 `docker compose config` 输出；仅检查配置时用 `gateway gateway-a config --quiet`。`up`/`ps` 本身不是端到端验收；发送消息可能产生 MiniMax 费用。`down -v` 不会撤销 Hosted 授权；手测结束后在该 workspace 的设置中撤销授权，并安全删除该实例的 `.env` 副本。
