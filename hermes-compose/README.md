# Hermes Compose 手测

在仓库根目录运行 `script/build` 生成 `dist/rothcold_agent.bundle`，再执行：

```sh
cd hermes-compose
./gateway gateway-a install
```

首次测试用新的项目名，在 Hermes 的提示中确认启用。只测安装不需要 `.env`、CA 或密钥，也不会启动 Gateway。免交互安装请显式使用 `./gateway gateway-a install --enable`。

要自动检查首次安装、重复安装和本地修改保护，可在仓库根目录运行 `script/test-hermes-compose-install`。它用新的临时项目，并在退出时清理测试卷。

如需连接独立测试工作区、启动 Gateway 或清理测试卷，见[完整手测步骤](../docs/host-hermes-compose.md)。
