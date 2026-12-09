# Meridian UI：设计对照与运行记录

基线 `release/v1.0.0`，提交 `d3d6092`。本目录只放运行截图。桌面 Web 使用 Chromium；窄屏 Web 是同一份 Web build，不是 iPhone app。原生截图来自一次性 iOS 27.2 模拟器。测试账户、消息、设备与附件均为合成数据。选择的原生图片缩小至 540 px 宽，保留全屏比例。

## 从设计到运行

| 流程       | Pencil 导出或画板       | Web 运行图                    | iPhone 运行图                 |
| :--------- | :-------------------- | :---------------------------- | :---------------------------- |
| 连接与登录 | S.03–04 / I.07–08     | [默认桌面](web/default-connect.webp)、[默认窄屏](web/default-connect-narrow.webp)、[登录](web/sign-in-dark.webp) | [自托管连接](ios/connect-light.webp)、[登录](ios/sign-in.webp)、[Hosted](ios/hosted-sign-in.webp) |
| 分类目录   | S.01 / [I.02](../previews/meridian/ios-category.webp) | [目录](web/directory-light.webp)、[导航抽屉](web/drawer-light.webp) | [工作区](ios/directory.webp)、[分类](ios/category.webp)、[键盘](ios/category-keyboard.webp) |
| 会话与恢复 | S.02、S.10–12 / I.03–05、I.13–16 | [桌面](web/thread-dark.webp)、[窄屏](web/thread-narrow.webp)、[命令](web/commands-light.webp) | [会话](ios/thread.webp)、[键盘](ios/thread-keyboard.webp)、[重连](ios/reconnect.webp)、[命令](ios/commands.webp) |
| 通知与归档 | S.05、S.07 / I.06     | [收件箱](web/inbox-light.webp)、[归档](web/archive-light.webp) | [收件箱](ios/inbox.webp) |
| 设置与身份 | [Web 稿 S.06](../web.pen)、[iOS 设计](../previews/meridian/ios-settings.webp) | [桌面设置](web/settings-light.webp)、[窄屏设置](web/settings-narrow-dark.webp) | [Light](ios/settings-light.webp)、[Dark](ios/settings-dark.webp)、[外观菜单](ios/appearance-options.webp)、[Hosted 设置](ios/hosted-settings.webp) |
| 弹层与文件 | S.08、S.11 / I.11、I.15 | [搜索](web/search-dark.webp)、[管理](web/controls-dark.webp)、[附件](web/attachment-dark.webp) | [管理](ios/thread-controls.webp)、[文件](ios/file-preview.webp) |

Web Hermes 的[三步配对弹层](../previews/meridian/web-pairing.webp)是 Pencil 导出，不是连接了真实 Hermes 的运行证据。原生 Hosted 的授权管理沿用服务器支持的原生路径，不新增 Web 专用的配对码流程。

桌面可同时展示索引与内容；窄屏将索引收进抽屉。原生保持系统键盘、原生文件选择器和返回手势。设计示例与截图的用户名、消息数和设备名可以不同。比较的是相同状态的布局、边界、层级和交互，不是固定测试文案或像素快照。

## Web 控件迁移复查

本次 Linux 复查刷新了设置、命令列表、管理弹层和默认连接页的运行图。[窄屏下拉框](web/backend-select-narrow.webp) 来自 `script/pnpm start` 的默认 `Local server` 配置和全新浏览器上下文。Settings 的真实自托管工作区显示 `01`、`02`、`03`、`07`，目录与正文一致。`SCREENSHOTS=1 script/test`、`script/test-gateway` 和 `SCREENSHOTS=1 script/test-host-onboarding-web` 已在隔离环境通过。Pencil 的检查验证了文件结构、组件引用和主题变量，未在本机编辑器中重新导出画板。

Web 的 [桌面连接详情](web/connected-hermes-light.webp) 和 [窄屏连接详情](web/connected-hermes-narrow.webp) 来自隔离的 `SCREENSHOTS=1 script/test-host-agent-connect`。Settings 的 `04 / Connect agent` 使用真实 Gateway 的实例名、可信测试入口观察到的来源 IP 和已确认的轮询状态，不是预览假数据。对应画板是 `S.H6 · Connected Hermes`。

## iPhone 组件对齐复查

以 Web 提交 `8b1f0a1` 为参照。打开 [iPhone 稿](../mobile.pen) 的 `Components & states · iPhone` 查看基础实例，`Native patterns` 查看组合件。`I.09` 是设置首屏；`I.18` 展示外观菜单，`I.19` 展示设备撤销确认，`I.20` 展示自托管分区索引，`I.21` 展示归档开关的打开状态。Pencil 导出和上表的模拟器截图独立获取。

- `script/ui-theme --check` 和 `python3 -B tests/ios_design.py` 通过。后者检查两份设计稿的七个分区标题与内容插槽，并拒绝把母组件放回 iPhone 业务页面。
- Xcode Debug 模拟器构建及 `script/test-ios-packaging` 通过，包括设备与模拟器 Release 构建和两种部署模式的无启动参数冷启动。
- `script/test-ios <UDID>` 仍在基线 `OnboardingVectorTests.swift` 的 `outcomes[7]` 失败。单独运行其 `tests/ios_ingress.py` 通过五个 XCTest 场景：工作区/文件、撤销/重连、时间线、分类/键盘、Hosted 设置/密码。自托管索引的缺项、跳转与外观选择也在实际应用内验证。没有改测试向量或生产配置来绕过总入口。
- SwiftUI 公共控件继续使用系统字体样式和原生选择语义。最大辅助字号与真机 VoiceOver 未手测；上述图片是 iPhone 17e 模拟器，不是物理设备验收。

## 先前基线执行结果

使用 Node `26.14.0`、项目 pnpm `10.33.0`，Rust 工具链目录通过 `dirname "$(rustup which cargo)"` 加入 `PATH`。所有网络测试都使用隔离的本地测试数据，未启动个人 Hermes 或连接生产服务。

| 检查 | 结果 |
| :--- | :--- |
| `script/ui-theme --check`、`git diff --check` | 通过。生成的 CSS、Swift 和 Pencil 变量一致；两份稿的实例引用有效，隐藏归档未变。 |
| `script/pnpm format:check`、`lint`、`typecheck`、`test`、`test:noise-codec`、`build` | 通过。Web 单元测试 41 项、codec 3 项。产物包含定制的 shadcn 源码的 MIT 通知。Vite 仍提示主包超过 500 kB。 |
| `SCREENSHOTS=1 script/test-web` | 通过并重跑。实际 Chromium + 本地 TLS / Noise：登录、历史、附件、收件箱、归档、搜索焦点、IME、审批、草稿、外观首绘、明暗对比度、横竖屏、串行切换工作区。Linux 独立网络命名空间的并行切换不在 macOS 上运行。 |
| `script/pnpm start` | 用默认 `default-web-config.json` 和全新浏览器上下文，经临时 loopback HTTPS ingress 打开，无 mock、无脚本注入、无预置 storage。验证默认选择 `Local server` 并截图；完整登录后的截图使用上面的本地 Noise 流程。 |
| `script/ios-build --self-hosted`、`script/test-ios-packaging` | 通过。打包测试构建两种 Release 的设备与模拟器 app，核对 plist 和签名，分别无启动参数冷启动；官方模式使用一次性可信 localhost 配置。不是生产发布包。 |
| `script/test-ios <一次性模拟器 UDID>` | 总入口失败，退出 133。Rust 核心 3 项通过；随后基础分支已有的 `OnboardingVectorTests.swift` 把 `outcomes[7]` 解码为带 `url` 的 GitHub 响应，实际该项是邮件 challenge，`github_authorize` 是下一个。该断言及向量文件与基线一致。本次未修改协议或放宽测试。 |
| `python3 -B tests/ios_ingress.py <binary> <harness> <driver> <evidence> <UDID>` | 单独执行被上述失败挡住的原有 driver。首次 Debug UI 等待 `serverAddress` 失败。用临时 `XCODE_XCCONFIG_FILE` 置空本地官方连接配置，不改 `Local.xcconfig`，重跑通过。包括五个 XCTest 场景：登录恢复与文件、撤销重连、时间线、分类和键盘、Hosted 设置与密码。此夹具结果不代替 Release 冷启动。 |
| `SCREENSHOTS=1 script/test`、`script/test-gateway` | 未通过前置条件：本机没有约定的 Hermes checkout/venv；Gateway 还需要 Linux `bwrap`。未改用个人 profile 或非隔离替代流程。 |
| `SCREENSHOTS=1 script/test-host-onboarding-web`、`script/test-web-hosted` | 环境受限：脚本要求隔离 Linux namespace。Hosted Web 的注册、邮件、OAuth、Hermes 配对未取得 joined 运行截图。 |
| iOS 独立 lint | 未配置。Swift 类型检查和构建通过 Xcode / Swift 编译器执行。 |
| pi-lens | 已执行变更路径的主动 LSP 检查，没有报告剩余错误。部分推送式语言服务器不确认每份文件均干净；`.pen` 和截图无 LSP 分析器。Swift 索引使用本次实际 Xcode 编译参数，未新增业务类型桩、抑制诊断或放宽编译条件。 |

未做物理 iPhone、VoiceOver 人工朗读、最大辅助字号、真实邮件/GitHub 提供商或生产环境验收。iOS 的 GitHub 回调路径兼容性仍沿用基础分支。Release 构建日志仍有 `ConversationView` 泛型的 Swift Sendable 警告。

## 复查

1. 从磁盘重新打开 `designs/web.pen`、`designs/mobile.pen`。如果 Pen 已打开过旧稿，先关闭旧标签，不要把旧内存版本保存到磁盘。工具验证使用重新载入的磁盘副本。
2. 在 Pencil 中切换 `Chart: Day/Night` 或浏览成对的画板，对照 [token 与组件说明](../../COLORS.md)。
3. Web 用上述测试生成新的 `.screenshots/web-noise/`；原生按 [iOS 运行说明](../../docs/noise-ios.md) 使用新的专用模拟器。不要以旧的导出或历史截图代替当前 build 的证据。
