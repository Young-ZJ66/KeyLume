# SmartKey

SmartKey 是一款面向 Windows 11 的轻量级键盘状态提示工具：按下 Caps Lock / Num Lock / Scroll Lock 时，在屏幕底部居中显示通透的毛玻璃 OSD，并提供系统托盘与原生自绘设置窗口。

## 当前状态（V1）

- **锁键 OSD**：Caps Lock（A/a）、Num Lock（1）、Scroll Lock（⇅）状态提示；DWM Acrylic 毛玻璃 + Direct2D / DirectWrite 自绘；深浅主题跟随系统或手动指定；支持尺寸、透明度、停留时长、显示器策略与垂直偏移。
- **输入监听**：Raw Input（`RIDEV_INPUTSINK`）全局监听，不安装键盘钩子、不读取输入字符、不缓存按键。
- **托盘与单实例**：托盘菜单（启用/暂停/设置/自启/关于/退出）、双击打开设置、第二实例唤起设置窗口；可选开机自启。
- **设置窗口**：760×560 原生自绘窗口，常规 / 锁键提示 / 关于三页，实时预览与桌面预览；修改即时生效并原子写入配置。
- **性能**：启动时预渲染 6 张状态表面；本机 release 实测首次 OSD 显示约 4ms、后续 <1ms，空闲 CPU 0.00ms/5s，空闲 Working Set 约 1~3MB；单文件约 0.6MB，静态链接 CRT，无 VC++ 运行库依赖。
- **打包**：提供 Inno Setup 安装脚本与便携版打包脚本。

> V1.1 规划中的「模糊度滑块」「真实玻璃（实验）」控件已出现在设置页并持久化到配置，但暂未改变 OSD 渲染；输入法自动切换规则属于 V2。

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
- 配置文件：`%APPDATA%\SmartKey\config.json`；损坏的配置会备份为 `config.bad-<时间戳>.json` 并回退默认值；越界参数自动钳制。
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
  input/         锁键状态机与 Raw Input 监听
  osd/           OSD 窗口、Acrylic 背景、预渲染表面与动画
  settings/      原生自绘设置窗口（D2D/DWrite/DComp + Mica）
  config/        配置模型、钳制、原子存储与损坏恢复
  platform/      Win32 封装（DPI、显示器、注册表、主题、自启、工作集裁剪）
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

- **V1.1**：模糊度连续调节、真实玻璃（B 方案，实验开关）、液态玻璃路线 A 视觉增强、音量 OSD 评估、英文 UI。
- **V2**：按前台窗口匹配规则自动切换输入法状态（`SetWinEventHook` + 规则引擎 + 常见切换快捷键模拟）。
