# SmartKey

SmartKey 是一款面向 Windows 11 的轻量级键盘状态提示工具：按下 Caps Lock / Num Lock / Scroll Lock 时，在屏幕底部居中显示通透的毛玻璃 OSD，并提供系统托盘与原生自绘设置窗口。

## 当前状态（V1）

- **锁键 OSD**：Caps Lock（A/a）、Num Lock（1）、Scroll Lock（⇅）状态提示；基于 Windows.UI.Composition **HostBackdropBrush 的实时背景模糊**（无抓屏、无旧背景残留，背景变化即时透出）+ Direct2D / DirectWrite 自绘半透明卡片；初始化失败时回退局部抓屏盒式模糊；深浅主题跟随系统或手动指定；支持尺寸、透明度、模糊度（0~100%）、停留时长、实际显示器选择与垂直偏移。
- **输入监听**：Raw Input（`RIDEV_INPUTSINK`）全局监听，不安装键盘钩子、不读取输入字符、不缓存按键。
- **托盘与单实例**：托盘菜单（启用/暂停/设置/自启/关于/退出）、双击打开设置、第二实例唤起设置窗口；可选开机自启。
- **设置窗口**：760×600dp 原生自绘窗口（125% 缩放下为 950×750 物理像素），支持自由缩放、最大化与内容垂直滚动（高度不足时自动出现滚动条）；常规 / OSD / 关于三页无大标题；卡片统一间距标准（标题区 40dp、行距 48dp、底部留白 8dp、卡片间距 16dp），最大化时卡片随内容区拉伸；常规页单卡片（开机自动启动、界面语言）；OSD 页单列三卡（监听按键、外观含居中实时预览与桌面预览、行为与显示器下拉）；关于页居中布局（应用图标、双色名称、软件版本、系统版本、固定宽度更新状态卡与带旋转动画的检查更新、GitHub 官方图标 / 意见反馈链接、底部简介）；按钮与开关均为圆角矩形，开关带弹簧阻尼滑动动画。
- **多语言**：内置 12 种常用语言（简体中文、繁體中文、English、日本語、한국어、Deutsch、Français、Español、Português、Italiano、Русский、Tiếng Việt），设置窗口、OSD 与托盘文案即时切换。
- **性能**：启动时预渲染 6 张状态表面；本机 release 实测首次 OSD 显示约 4ms、后续 <1ms，空闲 CPU 0.00ms/5s，空闲 Working Set 约 1~3MB；单文件约 0.6MB，静态链接 CRT，无 VC++ 运行库依赖。
- **打包**：提供 Inno Setup 安装脚本与便携版打包脚本。

> 「真实玻璃（实验）」开关已持久化并在预览中显示标识，更强的折射/色散效果属于 V1.1；默认 OSD 已使用系统实时背景模糊；输入法自动切换规则属于 V2。

## 构建

环境要求：Windows 11 22H2+ x64、Rust stable（MSVC 工具链）、Visual Studio Build Tools 2022（含 Windows SDK 10.0.26100）。

```powershell
cargo build --release
```

产物：`target\release\smartkey.exe`（静态 CRT，由 `.cargo/config.toml` 启用 `+crt-static`）。

```powershell
cargo test
cargo clippy --all-targets
cargo run --release
```

## 运行与配置

- 启动后常驻系统托盘；双击托盘图标或再次运行 `smartkey.exe` 打开设置窗口。
- 配置文件：`%APPDATA%\SmartKey\config.json`；损坏的配置会备份为 `config.bad-<时间戳>.json` 并回退默认值；越界参数自动钳制并回写；旧版显示器策略字段自动迁移到主屏。
- 主要配置：`general.reducedMotion`（默认 `false`）、`general.language`（默认 `zh-CN`）、`osd.blurPercent`（0~100，默认 50，控制 HostBackdropBrush 模糊叠入强度，0 为不模糊）、`osd.monitor`（实际显示器设备名，空字符串表示主屏）。
- 便携模式：在 `smartkey.exe` 同目录放置 `portable.flag`，配置改读写同目录 `config.json`。
- 日志：`%APPDATA%\SmartKey\smartkey.log`。

## 打包

```powershell
powershell -ExecutionPolicy Bypass -File tools\package.ps1
```

输出到 `dist\`：

- `SmartKey-<version>-setup.exe`：Inno Setup 安装包（需要 Inno Setup 6）。
- `SmartKey-<version>-portable.zip`：便携版（含 `portable.flag`）。

## 项目结构

```text
src/
  app.rs         核心消息循环、托盘、单实例、配置联动
  i18n.rs        12 种语言文案与本地化
  input/         锁键状态机与 Raw Input 监听
  osd/           OSD 窗口、HostBackdropBrush 实时玻璃（host_glass.rs）、抓屏模糊回退（glass.rs）、预渲染表面与动画
  settings/      原生自绘设置窗口（D2D/DWrite/DComp + Mica）
  config/        配置模型、钳制、原子存储与损坏恢复
  platform/      Win32 封装（DPI、显示器枚举、注册表、主题、自启、工作集裁剪）
  tray.rs        托盘图标与通知
assets/          manifest、图标、资源脚本
tools/           图标生成、Inno Setup 安装脚本与打包脚本
tests/           配置与锁键状态机单元测试
docs/            需求规格说明书、技术方案设计
原型/            HTML 视觉稿
```

## 文档

- [需求规格说明书](docs/01-需求规格说明书.md)
- [技术方案设计](docs/02-技术方案设计.md)
- [视觉稿](原型/SmartKey-视觉稿.html)

## 文档中的后续规划

- **V1.1**：真实玻璃（B 方案，实验开关）、液态玻璃路线 A 视觉增强、音量 OSD 评估。
- **V2**：按前台窗口匹配规则自动切换输入法状态（`SetWinEventHook` + 规则引擎 + 常见切换快捷键模拟）。
