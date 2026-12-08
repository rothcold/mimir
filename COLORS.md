# Meridian UI

[Web 稿](designs/web.pen) 和 [iPhone 稿](designs/mobile.pen) 的可见页面是布局依据。两份稿均内嵌 `Meridian UI / Components & states`；不需要安装外部字体、登录 registry 或挂载另一份设计文件。隐藏的 `ARCHIVE`、`references/` 与旧的 `previews/` 不是当前验收图。[本次运行截图及检查记录](designs/runtime/README.md) 与设计示例分开保存。

## 主题维护

[designs/theme.json](designs/theme.json) 是颜色和尺寸的唯一输入。数组按 Light、Dark 排列；字符串引用另一个角色。先改它，再运行 `script/ui-theme`。该命令同步两个 Pencil 文档中的变量、[Web CSS variables](web/src/assets/theme.css) 和 [Swift Palette](mobile/ios/UI/Theme/Palette.swift)。`script/ui-theme --check` 只检查差异，`script/test-web` 也会执行。使用生成器前保存并关闭正在编辑的设计稿，重新打开读取磁盘版本，避免旧窗口覆盖改动。

| 用途           | Token                               | 约束                                         |
| :------------- | :---------------------------------- | :------------------------------------------- |
| 阅读、分组     | `background`、`card`、`popover`     | 阅读区连续；设置分组使用卡片；弹层使用不透明底 |
| 文字           | `foreground`、`body`、`muted-foreground` | 标题、消息、辅助说明分级，不用品牌蓝写正文 |
| 提交           | `primary` / `primary-foreground`    | 保留品牌蓝 Light `#005FAF`、Dark `#66DAFF`   |
| 当前项         | `accent` / `accent-foreground`      | 配合字重、选中标记、轮廓或可读状态            |
| 次操作、搜索   | `secondary`、`field`、`input`       | `input` 是控件边界，不是输入框底色            |
| 焦点、分隔     | `ring`、`border`                    | 分隔线仅作装饰，不能代替焦点环或控件边界      |
| 危险、异常     | `destructive`、`destructive-foreground`、`destructive-surface` | 删除/撤销操作与内联错误分别配色，保留解释和恢复路径 |
| 地图、代码     | `plot`、`route`、`code`、`code-foreground` | 只在目录和接入页使用航图；会话正文不叠网格   |

Pencil 用 `Chart: Day/Night` 两种模式；Web 由 `color-scheme` 和 `light-dark()` 选值；SwiftUI 从系统 `colorScheme` 或用户的 Appearance 选择生成 sRGB `Color`。System 不是第三套主题。Web 保留首绘前的同源 theme 脚本，不增加 CSP 例外。

按不透明 sRGB 值计算，Light / Dark 的正文对画布为 10.54 / 12.53，主操作文字为 6.17 / 10.08，输入边界对画布为 3.73 / 4.72。Web 测试另外检查浏览器实际渲染的文字、边界与焦点，不用色表代替运行验收。

## 字体、尺寸与状态

- 页面标题用系统无衬线半粗字。Web 窄屏从 24 px 起，桌面工作区上限约 34 px；正文 16 px，控件标签 14 px。编号、路径和代码用系统等宽字体。iPhone 使用 `.title`、`.headline`、`.body`、`.callout`、`.caption` 等 Dynamic Type 样式，不把 CSS 像素值固定成字体点数。Pencil 中的 Inter 是排版参考。
- 间距阶梯为 4、8、12、16、24、32。控件圆角 8，分组/浮层 14。Web 单行普通按钮至少 36 px，触屏操作至少 44 px；iPhone 触控至少 44 pt。徽标和身份图形可有独立轮廓。普通分组用细边线，Web 浮层使用 `0 12px 36px` 加 `scrim` 的阴影；原生 sheet 使用系统抬升和拖动指示器。
- Web 支持 hover、pressed、`:focus-visible`；原生使用 pressed、焦点环及系统选择器。禁用保留文字、真正禁用操作。loading 用状态文字或 `ProgressView`。empty 说明当前没有内容，error 说明当前操作失败，不用相同的空卡片代表两者。

## 组件映射

| Pencil                             | Web                                             | 原生 iPhone                             |
| :--------------------------------- | :---------------------------------------------- | :-------------------------------------- |
| `Button/Primary, Outline, Destructive` | `components/ui/Button`，含 ghost 变体         | SwiftUI `Button` + `ActionStyle`        |
| `Input/Default`、焦点和错误实例    | `components/ui/Input`，保留 HTML label、ref、约束 | `TextField` / `SecureField` + `InputStyle` |
| `Card / Group`、`Settings / Section` | `SettingsSection` 通过 `Card asChild` 输出 `section > h2` | `SettingsSection` 组合 `WorkspaceCard`，标题保留 VoiceOver heading 语义 |
| `List / Indexed row`、`Command / Item`、`Badge / Status` | `CategoryPage`、shadcn Command、Badge | `MeridianListRow`、`MeridianBadge`，点击命令只更新草稿 |
| 线程、命令、附件与审批             | `TurnArticle`、TipTap composer、附件预览        | `ConversationView`、`MessageComposer`、`FilePreview` |
| 搜索、导航、管理与确认面板         | shadcn `Dialog` / `Sheet`、结果链接与焦点还原       | `WorkspaceSheet`、`Menu`、`confirmationDialog` |
| 选择、布尔开关与折叠项 | shadcn `RadioGroup`、`Select`、`Checkbox`、`Collapsible` | `MeridianPicker` 使用原生菜单列出选项；`MeridianSwitch` 保留系统开关；`MeridianDisclosureLabel` 标记活动展开状态 |
| 图标、状态反馈与身份 | `Button`、`Alert`、`Avatar` | `MeridianIcon` 提供 44 pt 点击区；`MeridianAlert` 显示原因；`ProfileAvatarView` 保留角色裁切 |

Settings 的目录和内容读取同一份分区定义，隐藏功能不重排编号。仅 Settings 分区使用 `编号 / 标题`；桌面和窄屏共用 `webTypography.section-heading`。Web 稿通过 `Settings / Section` 的标题和内容插槽、`Select / Trigger`、RadioGroup 选中/未选中和弹层实例复用控件。

iPhone 的 `Components & states · iPhone` 放基础控件，`Native patterns` 放目录航图、导航、输入区和审批等组合件。业务画板只引用母组件，`Settings / Section` 的内容通过 slot 覆写。`SettingsDestination` 同时驱动原生菜单和分区：自托管使用 01、02、03、07，Hosted 按能力加入 04、05、06。设备撤销使用系统确认框，不仿制 Web 遮罩交互；触屏不引入仅靠 hover 才能发现的操作。

接入和目录保留 [Meridian 品牌图形](assets/brand/)。用户头像使用圆角矩形，agent 使用六角裁切。Web 桌面侧栏在窄屏变成抽屉；iPhone 沿用逐层返回手势、安全区和系统键盘。系统 Files、GitHub 系统认证界面和 VoiceOver 保留平台语义，不制作 Web 仿件。

## 上游来源

- Pen 1.2.27 内置 `shadcn.lib.pen`，87 个 reusable 定义。按钮从 `VSnC2`、`C10zH`、`YKnjc` 的布局和文本结构定制；输入与分组按本项目角色、尺寸重建。Pen 库使用 2.8 schema，交付文件为 2.25，没有可据以声明相同 Web 版本的元数据。
- Web 通过官方 [Manual installation](https://ui.shadcn.com/docs/installation/manual) 方式复制 [button](https://ui.shadcn.com/r/styles/new-york-v4/button.json)、[input](https://ui.shadcn.com/r/styles/new-york-v4/input.json)、[card](https://ui.shadcn.com/r/styles/new-york-v4/card.json)。保留 `data-slot`、变体、Radix Slot 与原生 props，以项目 CSS 替换 utility 类。新增的 [Select](https://ui.shadcn.com/r/styles/base-nova/select.json)、[Dialog](https://ui.shadcn.com/r/styles/base-nova/dialog.json)、Sheet、RadioGroup、Checkbox、Collapsible 和 Tooltip 按官方 Base UI 版本定制，命令列表使用 shadcn Command 的 cmdk 原语。样式来自静态 CSS，不注入样式表。TipTap 保留输入焦点和 IME 处理，Command 只选择草稿文本。MIT 通知在 `web/src/components/ui/LICENSE`，随 Web build 写入 notices。
- 检查过[文档索引](https://ui.shadcn.com/llms.txt)、[主题](https://ui.shadcn.com/docs/theming)、[官方 skill](https://ui.shadcn.com/docs/skills) 和 [MCP](https://ui.shadcn.com/docs/mcp)。当前会话未注册 shadcn MCP；官方 CLI 的 `mcp --help` 可通过项目 pnpm 执行。未修改全局 agent 配置。
