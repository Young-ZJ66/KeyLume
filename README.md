<div align="center">
  <img src="assets/readme-banner.svg" alt="KeyLume — Real-time glass OSD for Windows 11" width="100%" />
</div>

<div align="center">

[![CI](https://github.com/Young-ZJ66/KeyLume/actions/workflows/ci.yml/badge.svg)](https://github.com/Young-ZJ66/KeyLume/actions/workflows/ci.yml)
[![Windows 11](https://img.shields.io/badge/Windows-11%2022H2%2B-0078D4?style=flat-square&logo=windows11&logoColor=white)](https://github.com/Young-ZJ66/KeyLume)
[![Rust](https://img.shields.io/badge/Rust-1.101%2B-DEA584?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Version](https://img.shields.io/badge/version-0.2.0-22c55e?style=flat-square)](https://github.com/Young-ZJ66/KeyLume/releases)
[![License](https://img.shields.io/badge/license-AGPL--3.0--only-blue?style=flat-square)](LICENSE)
[![Size](https://img.shields.io/badge/binary-~1.0%20MB-7c5cff?style=flat-square)](https://github.com/Young-ZJ66/KeyLume/releases)
[![Languages](https://img.shields.io/badge/languages-12-0ea5e9?style=flat-square)](#-为什么选择-keylume)

**键光 · 让每一次按键状态，都清晰可见。**

KeyLume 是一款为 Windows 11 打造的原生轻量键盘状态 OSD 工具：按下 Caps Lock / Num Lock / Scroll Lock 时，在屏幕指定位置浮现一块**真正实时透出背景的毛玻璃卡片**。没有全局钩子，只有毫秒级响应和几乎为零的资源占用。

[下载安装](#-下载安装) · [功能特性](#-为什么选择-keylume) · [界面预览](#-界面预览) · [从源码构建](#-从源码构建) · [路线图](#-路线图)

</div>

---

## ✨ 为什么选择 KeyLume

| | |
| :--- | :--- |
| 🪟 **真正的实时毛玻璃** | 默认基于 Windows.UI.Composition **HostBackdropBrush** 实时采样并模糊窗口后方，叠加普通玻璃外观（白色 3% 底色、顶部内高光、内描边、底部内高光与柔和外阴影）。开启「液态玻璃」后，优先通过 DXGI Desktop Duplication 实时采样 OSD 后方整个桌面（排除 OSD 自身，不可用时回退 Windows Magnification / WGC 窗口捕获），送入 D3D11 着色器实现超椭圆轮廓折射与色散（中心磨砂、边缘弯曲与轻微彩边、线性光高斯模糊与面积预过滤），并带弹簧入场、状态脉冲、液态形变与随鼠标移动的高光；根据背景亮度自动切换浅色 / 深色文字（WCAG 对比度），远程桌面、高对比度或关闭透明效果时自动回退默认玻璃。 |
| ⚡ **毫秒级响应** | 通过 Raw Input（`RIDEV_INPUTSINK`）监听锁键，不安装键盘钩子；6 张状态表面启动时预渲染。本机实测首次显示约 **4 ms**，后续 **< 1 ms**。 |
| 🪶 **原生轻量** | Rust + Win32 + Direct2D / DirectWrite / DirectComposition 全原生实现，静态链接 CRT，单文件约 **1.0 MB**，无 VC++ 运行库依赖。 |
| 🎨 **为细节而生** | 自绘玻璃卡片、预乘 alpha 圆角、淡入淡出与交叉过渡、弹簧阻尼开关；支持 OSD 颜色模式（跟随系统 / 深色 / 浅色）、尺寸、透明度、模糊度（0~100% 连续）、停留时长、显示器选择，以及 9 种贴边位置预设（左上贴边 / 顶部居中 / 右上贴边 / 左侧居中 / 屏幕居中 / 右侧居中 / 左下贴边 / 底部居中 / 右下贴边）+ X/Y 百分比滑块自定义（0% 起始贴边，非预设自动显示“自定义”）。 |
| 🌍 **12 种语言** | 简体中文、繁體中文、English、日本語、한국어、Deutsch、Français、Español、Português、Italiano、Русский、Tiếng Việt，界面 / OSD / 托盘即时切换。 |
| 🖥️ **现代设置窗口** | 原生 Mica 自绘窗口，保留系统最小化/最大化/还原过渡动画；支持自由缩放、最大化、垂直滚动、侧边栏收起、界面主题切换、界面字体大小（数字输入框，10~18 px，默认 13 px；低于 10 自动按 10、高于 18 自动按 18，布局随字号自适应）、实时液态玻璃折射预览舞台与“在桌面预览”；关于页提供 GitHub、更新日志与意见反馈入口。 |
| ♿ **无障碍与键盘操作** | 自绘控件完整接入 Windows UI Automation（读屏与辅助工具可读取状态并直接操作），支持 Tab / 方向键 / Home / End / PageUp / PageDown / Enter / 空格 / Esc 键盘导航与焦点环，跟随系统高对比度配色，侧边栏悬停或聚焦显示提示。 |
| 🧩 **安静地待命** | 系统托盘常驻（可隐藏，隐藏时会提示如何重新打开设置）、单实例运行、可选开机自启；空闲 CPU 约 **0.00 ms / 5 s**，空闲 Working Set 约 **1~3 MB**。 |
| 🛡️ **管理员启动 + 自启组合** | 可选“以管理员身份启动”（UAC 提权重启）；开启后开机自启自动改用任务计划程序 `KeyLume AutoStart`（登录时以最高权限运行），避免注册表 Run 与 UAC 冲突。卸载时自动清理计划任务与注册表自启项。 |
| 🔄 **自动更新** | 通过 WinHTTP 检查新版本，支持 **GitHub** 与 **Gitee** 两种更新源（常规页“更新源”下拉切换）：GitHub 读取 Releases Atom Feed（`github.com/.../releases.atom`，不调用 `api.github.com`，不受 GitHub REST API 频率限制）；Gitee 读取 Gitee v5 Release API（`gitee.com/api/v5/...`，国内直连），下载附件会经 `gitee.com` → `foruda.gitee.com` 重定向，软件自动跟随并校验每个跳转。默认启动后 8 秒自动检查、之后每 24 小时一次，也可在关于页手动检查（检查动画至少显示约 2 秒）。常规页可选择更新通道（**正式版**只接收正式版本，**预览版**包含 `rc`、`alpha`、`beta` 等预发布版本）。后台自动检查在开启“自动下载更新”且条件满足时会自动开始下载；**手动点击“检查更新”发现新版本后不会自动下载，始终停在“发现新版本”并等待点击“下载更新”**。下载后校验 `SHA256SUMS.txt`，显示进度、支持取消与失败重试。便携版下载校验后自动解压，点击“立即重启更新”或下次退出时自动替换程序文件（保留配置与用户文件）；安装版下载校验后在软件内提示“重启并安装”。权限模式遵循 `runAsAdmin`，检查更新异常静默按已是最新版本处理。 |

## 🎛 界面预览

<div align="center">
  <img src="assets/readme-osd.png" alt="KeyLume 实际 OSD 效果：液态玻璃卡片实时透出并折射背景" width="100%" />
</div>

<div align="center">
  <img src="assets/readme-settings.png" alt="KeyLume 最新设置窗口（常规页）" width="100%" />
</div>

## 📊 性能实测

> 测试环境：Windows 11 26H2 x64 · 1920×1080 @125% · release 构建（`opt-level = 3`、thin LTO、`panic = abort`、静态 CRT）

| 指标 | 实测结果 |
| :--- | :--- |
| 首次 OSD 显示延迟 | **~4 ms** |
| 后续 OSD 显示延迟 | **< 1 ms** |
| 液态玻璃实时折射端到端延迟（6ms tick） | 中位 **4.65–11.81 ms**，平均 **7.19–11.80 ms**，P95 **18.08–30.76 ms** |
| 空闲 CPU 占用 | **0.00 ms / 5 s** |
| 空闲 Working Set | **1~3 MB** |
| 可执行文件大小 | **~1.0 MB** |

## 📦 下载安装

前往 [GitHub Releases](https://github.com/Young-ZJ66/KeyLume/releases) 或 [Gitee 镜像](https://gitee.com/young-zj66/KeyLume/releases) 下载最新版本（两边文件完全一致，可用 `SHA256SUMS.txt` 校验）：

| 版本 | 说明 |
| :--- | :--- |
| **安装版** `KeyLume-<version>-setup.exe` | Inno Setup 安装包（安装向导支持简体中文 / English），自动创建开始菜单与桌面快捷方式，按用户安装，无需管理员权限（“以管理员身份启动”通过 UAC 按需提权）。安装目录包含 `keylume.exe` 及卸载程序 `unins000.exe` / `unins000.dat`（不包含 README/LICENSE）；卸载时清理卸载程序、安装目录、自启项、计划任务、开始菜单/桌面快捷方式，以及 `%APPDATA%\KeyLume`、`%LOCALAPPDATA%\KeyLume` 等全部用户数据（配置、日志、更新缓存与旧版 `SmartKey` 遗留目录），卸载后不残留。 |
| **便携版** `KeyLume-<version>-portable.zip` | 解压即用，目录内含 `portable.flag`，配置保存在同目录 `config.json`，不写入系统。 |

**系统要求**：Windows 11 22H2（Build 22621）及以上（x64）。Windows 10 不支持（缺少 Mica / HostBackdrop / 圆角与 Fluent 图标等能力）。

### 关于代码签名与 SmartScreen

本项目**没有购买代码签名证书**，Release 中的 `setup.exe` 与 `keylume.exe` 均为未签名文件。首次运行时 Windows SmartScreen 可能提示“Windows 已保护你的电脑”——可点击“更多信息 → 仍要运行”，或核对以下信息后再决定：

- 每个 Release 均附带 `SHA256SUMS.txt`，下载后可用 PowerShell 校验：

```powershell
Get-FileHash .\KeyLume-0.2.0-setup.exe -Algorithm SHA256
# 与 SHA256SUMS.txt 中对应行比对（忽略大小写）
```

- 源码公开可审计；Issue 与 PR 均欢迎。如无法接受未签名程序，请从源码自行构建。

## 🚀 从源码构建

**环境要求**

- Windows 11 22H2+ x64
- [Rust](https://www.rust-lang.org/tools/install) stable（MSVC 工具链）
- Visual Studio Build Tools 2022（含 Windows SDK 10.0.26100）
- [Inno Setup 6](https://jrsoftware.org/isinfo.php)（仅打包安装包时需要）

```powershell
git clone https://github.com/Young-ZJ66/KeyLume.git
cd KeyLume

# 运行测试与检查
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --all -- --check

# 构建 release（target\release\keylume.exe）
cargo build --release

# 生成安装包与便携版（需要 Inno Setup 6）
powershell -ExecutionPolicy Bypass -File tools\package.ps1
```

打包产物输出到 `dist\`：

- `KeyLume-<version>-setup.exe`
- `KeyLume-<version>-portable.zip`

**可选检查**

```powershell
# 依赖安全审计（首次运行需联网拉取 RustSec advisory-db；网络受限时可配置代理）
cargo audit

# 真实查询 GitHub Releases API（默认被 ignore，避免离线/限流时失败）
cargo test --lib live_github_release_lookup -- --ignored --nocapture
```

**CI / 发布自动化**

- `.github/workflows/ci.yml`：push 到 `main` 或 PR 时执行 fmt / clippy / test / release build / 打包并上传产物。
- `.github/workflows/release.yml`：推送 `v*` 标签时校验标签与 `Cargo.toml` 版本一致，执行检查、构建、打包、生成 `SHA256SUMS.txt`；从 `CHANGELOG.md` 读取与标签版本对应的章节作为发布说明（章节缺失或为空会令发布失败），写入 GitHub Release 并同步到 Gitee Release；带预发布后缀的标签（如 `v0.1.0-rc.1`）会自动标记为 Pre-release。

## ⚙️ 配置说明

配置文件默认位于 `%APPDATA%\KeyLume\config.json`；日志位于 `%APPDATA%\KeyLume\keylume.log`，超过 1 MiB 自动轮转为 `keylume.log.1`（仅保留一份备份）。配置损坏时会自动备份为 `config.bad-<时间戳>.json` 并回退默认值，越界或旧版本参数会自动规范化并回写。旧版 `osd.offsetBottomDp` 已移除，读取时自动忽略。

```json
{
  "version": 1,
  "general": {
    "autoStart": false,
    "language": "zh-CN",
    "theme": "system",
    "fontSize": 13,
    "hideTrayIcon": false,
    "runAsAdmin": false,
    "autoCheckUpdates": true,
    "autoDownloadUpdates": true,
    "updateChannel": "stable",
    "updateSource": "github"
  },
  "osd": {
    "enabled": true,
    "durationMs": 1000,
    "scale": 1.0,
    "opacity": 1.0,
    "blurPercent": 20,
    "realGlass": false,
    "theme": "system",
    "monitor": "",
    "posXPercent": 50,
    "posYPercent": 0,
    "keys": { "capsLock": true, "numLock": true, "scrollLock": true }
  },
  "advanced": { "logLevel": "info" }
}
```

| 字段 | 说明 |
| :--- | :--- |
| `general.autoStart` | 是否开机自启，默认 `false`。未启用管理员启动时写入 HKCU Run；启用管理员启动时改用任务计划程序 `KeyLume AutoStart`（登录时最高权限运行） |
| `general.language` | 界面语言，默认 `zh-CN`，支持 12 种语言 |
| `general.theme` | 软件界面主题：`system`（跟随系统）/ `dark` / `light`，默认 `system` |
| `general.fontSize` | 设置界面正文（行标签）字体大小，`10 ~ 18` px，默认 `13` px；在“字体大小”数字输入框中输入数字，按 Enter 或点击别处保存（Esc 取消）；小于 10 自动按 10 处理，大于 18 自动按 18 处理，界面布局随字号实时自适应 |
| `general.hideTrayIcon` | 是否隐藏托盘图标，默认 `false`（隐藏后可通过再次启动或开始菜单快捷方式打开设置） |
| `general.runAsAdmin` | 是否以管理员身份启动；切换时请求 UAC 重启提权，取消则回滚并提示，默认 `false`；更新安装/重启后的新进程也遵循该设置 |
| `general.autoCheckUpdates` | 是否自动检查更新，默认 `true`。启动约 8 秒后检查一次，之后每 24 小时最多一次；自动检查失败静默处理并在 6 小时后重试 |
| `general.autoDownloadUpdates` | 后台自动检查发现新版本时，是否自动下载更新，默认 `true`。仅在存在适用于当前安装方式（安装版/便携版）的更新包、校验文件与足够磁盘空间时自动下载；关闭后会显示“发现新版本”与“下载更新”按钮。**手动“检查更新”不受该项影响，发现新版本后始终等待点击“下载更新”** |
| `general.updateChannel` | 更新通道：`stable`（正式版，默认，只接受无预发布后缀的正式版本）/ `preview`（预览版，包含 `rc`、`alpha`、`beta` 等带非正式版后缀的版本以及正式版）。切换通道会取消进行中的检查/下载、清理旧通道的待安装更新并立即按新通道重新检查 |
| `general.updateSource` | 更新源：`github`（默认，GitHub Releases Atom Feed）/ `gitee`（Gitee Release API，国内直连）。切换后立即按新源重新检查更新；Gitee 上尚无发布时按“已是最新版本”处理。更新包只会从所选源的官方域名下载（GitHub：`github.com` 及其 Release CDN；Gitee：`gitee.com`、`foruda.gitee.com`），并校验每个重定向 |
| `osd.enabled` | OSD 总开关，默认 `true` |
| `osd.keys` | Caps Lock / Num Lock / Scroll Lock 分别监听开关，默认全开 |
| `osd.scale` | OSD 尺寸，`0.8 ~ 1.5`，默认 `1.0` |
| `osd.opacity` | 整体不透明度，`0.3 ~ 1.0`，默认 `1.0` |
| `osd.blurPercent` | 背景模糊度 `0 ~ 100`，默认 `20`；`0` 为不模糊，数值越大越趋向磨砂 |
| `osd.durationMs` | 停留时长，`400 ~ 3000` ms，默认 `1000` |
| `osd.theme` | OSD 颜色模式：`system`（跟随系统）/ `dark` / `light`，默认 `system` |
| `osd.monitor` | 实际显示器设备名（如 `\\.\DISPLAY1`），空字符串表示主屏，`cursor` 表示跟随鼠标所在显示器（设置页“跟随鼠标”） |
| `osd.posXPercent` / `osd.posYPercent` | OSD 位置百分比 `0 ~ 100`，原点为显示器工作区左下角（X 向右增大、Y 向上增大；默认 `50, 0` 即底部居中贴边）。`0%`/`100%` 为贴边；设置页提供 9 种预设（左上贴边/顶部居中/右上贴边/左侧居中/屏幕居中/右侧居中/左下贴边/底部居中/右下贴边）与 X/Y 滑块拖动，手动调整成非预设组合时自动显示为“自定义”；调整坐标或切换预设时会在目标位置实时预览 OSD |
| `osd.realGlass` | 「液态玻璃」开关（默认关闭）：优先通过 DXGI Desktop Duplication 实时采样 OSD 后方整个桌面（排除 OSD 自身），不可用时回退 Windows Magnification 镜像窗口或 WGC 窗口捕获，再回退默认实时玻璃；不会让 OSD 从系统截图/录屏中消失。远程桌面、高对比度或系统关闭透明效果时自动回退普通玻璃，设置页预览显示“兼容模式” |
| `advanced.logLevel` | 日志级别：`error` / `warn` / `info`（默认）/ `debug`，可在常规页“日志级别”下拉切换；日志超过 1 MiB 自动轮转为 `keylume.log.1` |

> **关于字体大小**：`general.fontSize` 直接对应界面行标签（正文）的逻辑像素字号（按 96 DPI 的逻辑 px 计，实际物理像素会再乘 Windows 缩放，例如 125% 下 13 px 显示为约 16.3 个物理像素）。卡片标题、按钮、页面标题、关于页大标题以及“软件版本 / 系统版本”等正文信息按各自相对比例同步缩放；常规页与 OSD 页的行距、卡片高度、控件宽度、滑块轨道、下拉面板与预览区都会随字号自适应，关于页则按实测行高动态排布标题、版本信息、状态卡与链接行。

> **便携模式**：在 `keylume.exe` 同目录放置 `portable.flag`，配置改读写同目录 `config.json`。便携版压缩包内含 `LICENSE` 与 `README.md`。

## 🔐 权限、自启与卸载

- **管理员启动**：设置页“以管理员身份启动”会保存配置并以 `runas` 启动新实例，原实例退出；UAC 被取消则自动回滚开关并提示。
- **自启组合**：`runAsAdmin = true` 时，自启通过任务计划程序创建 `KeyLume AutoStart`（`ONLOGON` + `RL HIGHEST`），并清理 HKCU Run 中的 `KeyLume` / 旧 `SmartKey` 值；`runAsAdmin = false` 时仅写 HKCU Run 并删除计划任务。
- **卸载清理**：安装版卸载时自动删除 `KeyLume AutoStart` 计划任务、HKCU Run 中的 `KeyLume` / `SmartKey` 自启值、开始菜单与桌面快捷方式、安装目录（`keylume.exe` / `unins000.exe` / `unins000.dat`），以及全部用户数据目录 `%APPDATA%\KeyLume`（配置、日志、更新状态、损坏配置备份）、`%LOCALAPPDATA%\KeyLume`（下载缓存与解压目录）和旧版 `%APPDATA%\SmartKey` / `%LOCALAPPDATA%\SmartKey`；卸载后不保留任何文件或注册表残留。
- **UIPI 兼容**：当其他管理员权限窗口处于前台时，系统可能不会向普通权限进程转发锁键事件；可在常规页开启“以管理员身份启动”。
- **远控/按键拦截兼容**：Raw Input 只作为按键触发信号，OSD 显示前会以系统实际锁定状态（`GetKeyState` 的开关位）校验；如果远程控制软件截获了 Caps Lock / Num Lock / Scroll Lock，使本机真实锁定状态没有变化，则不会误显示 OSD、也不会污染内部缓存。应用每 400ms 静默校正一次缓存，前台切换、锁屏解锁或外部程序改变锁定状态后都会自动恢复一致。
- **已知限制**：
  - 仅支持 Windows 11 22H2+ x64；ARM64 未验证。
  - 安全桌面（UAC 提示、锁屏、登录界面）上不显示 OSD；锁屏/安全桌面上的按键不会被捕获。
  - 液态玻璃为实验性增强：优先使用 Desktop Duplication 采样，不可用时回退 Magnification / WGC，仍失败则回退默认玻璃；在远程桌面、高对比度、关闭透明效果、部分虚拟显示或受保护内容窗口上会回退默认玻璃（设置页预览显示“兼容模式”）。
  - 自动更新：检查阶段所有异常（网络、限流、无 Release、缺少资产或校验文件、Feed 解析失败）均静默视为“已是最新版本”；下载失败会在关于页提示并可重试，取消下载会清理临时文件；便携版替换前会校验压缩包并保留备份，失败时自动回滚旧版本；更新元数据来自所选更新源（GitHub Releases Atom Feed 或 Gitee Release API），下载只允许所选源的官方 HTTPS 域名并做 SHA256 校验。
  - 可执行文件未签名（见上节）。
  - 隐藏托盘图标后，如需再次打开设置，可再次运行 `keylume.exe`（单实例会唤起设置窗口）或使用开始菜单快捷方式。

## 🗺️ 路线图

- [x] **V0.1.0-rc.1** — 首个公开预览版：锁键 OSD（Caps Lock / Num Lock / Scroll Lock）、HostBackdropBrush 实时玻璃、无色液态玻璃默认外观、液态玻璃实时折射（实验）、9 种位置预设 + X/Y 百分比自定义、Raw Input 监听、UIPI 状态同步、托盘与单实例、管理员启动 + 自启组合、界面主题/侧栏收起/隐藏托盘、自动检查/下载/安装更新（正式版/预览版通道，便携版自动解压替换）、原生设置窗口、12 种语言、安装包与便携版、AGPL-3.0 许可、CI 与 Release 自动化
- [x] **V0.1.0-rc.2** — 修复液态玻璃在部分电脑上的采样兼容性并增加窗口捕获回退；改用异步键状态并静默校正锁键状态，消除 OSD 反复切换；修复管理员重启时单实例互斥量句柄泄漏导致无法自动重启；安装目录不再放置 README/LICENSE，卸载文件移入 `uninstall` 子目录
- [x] **V0.1.0-rc.3** — 手动检查更新后不再自动下载，必须点击“下载更新”；日志改用本地可读时间；液态玻璃首帧超时缩短至 0.45 秒以更快回退窗口采样并增加首帧成功/回退诊断日志；安装目录仅保留 `keylume.exe`，卸载程序移至 `%LOCALAPPDATA%\KeyLume`，升级时自动清理旧版 `unins000.*` 与 `uninstall` 残留
- [x] **V0.1.0-rc.4** — 卸载程序 `unins000.exe` / `unins000.dat` 移回安装目录（与 `keylume.exe` 同目录，README/LICENSE 仍不安装）；升级时自动清理 `%LOCALAPPDATA%\KeyLume` 中旧版卸载文件，卸载后清理安装目录与空的 `%LOCALAPPDATA%\KeyLume`
- [x] **V0.1.0-rc.5** — 修复 Intel 核显等环境下液态玻璃着色器因 D3D11 图元拓扑未显式设置而静默不绘制的问题（每次折射绘制前强制设置 TriangleList 拓扑、清空输入布局与深度模板状态）
- [x] **V0.1.0-rc.6** — Raw Input 改为“按键触发 + 系统真实锁定状态校验”：远程控制软件截获锁键、本机锁定状态未变化时不再误显示 OSD 或翻转缓存；25ms 延迟复核本地状态变化，400ms 周期静默同步修复 UIPI/远控/锁屏后的状态漂移
- [x] **V0.1.0-rc.7** — 修正锁定状态读取 API：改用 `GetKeyState` 的开关键位（`GetAsyncKeyState` 最低位表示“自上次调用以来是否按下”，并非 Caps/Num/Scroll 的开关状态），修复连续按两次 Caps Lock 时 OSD 仍显示大写、双击才切回小写的问题
- [x] **V0.1.0-rc.8** — 更新检查改用 GitHub Releases Atom Feed（不再请求 `api.github.com`，避免 REST API 限流/单位未放行 API）；下载进度改由响应 `Content-Length` 计算；所有更新 URL 与重定向均做公网 HTTPS 校验（拒绝本机/环回/私有/保留地址）
- [x] **V0.1.0-rc.9** — 更新源改为 GitHub / Gitee 二选一（常规页“更新源”下拉，`general.updateSource`），替代 rc.8 的自定义镜像：Gitee 走 v5 Release API 并自动跟随 `gitee.com` → `foruda.gitee.com` 附件重定向；更新包只允许从所选源的官方域名下载
- [x] **V0.1.0** — 首个正式版：整合 rc.1–rc.9 的全部预览版能力，并完成下拉菜单展开方向与阴影、字体大小数字输入、OSD 位置四字命名、隐藏托盘图标排序与彻底卸载清理等反馈修正
- [x] **V0.2.0** — 设置窗口无障碍支持（UI Automation、键盘导航、高对比度、侧边栏提示）；液态玻璃折射质量升级（采样留白、线性光高斯模糊、面积预过滤、系统兼容回退）；OSD 自适应墨水颜色、Desktop Duplication 采样、弹簧入场 / 状态脉冲 / 液态形变 / 随鼠标高光与超椭圆卡片外观；无边框全屏避让；设置页实时折射预览；显示器“跟随鼠标”；日志级别下拉与 1 MiB 日志轮转；修复 DPI-unaware 前台窗口下的 OSD 尺寸问题
- [ ] **V0.3** — 音量 OSD 评估
- [ ] **V2.0** — 输入法自动切换规则：按前台窗口匹配规则自动切换中英文状态（`SetWinEventHook` + 规则引擎 + 常见切换快捷键模拟）

## 🤝 反馈与贡献

- 发现问题或有功能建议？欢迎提交 [Issue](https://github.com/Young-ZJ66/KeyLume/issues)。
- 如果 KeyLume 对你有帮助，欢迎点一个 ⭐ **Star** 支持项目。

## 📄 许可证

本项目基于 [GNU Affero General Public License v3.0](LICENSE)（SPDX: `AGPL-3.0-only`）开源。你可以自由使用、修改和分发，但分发修改版本时需同样以 AGPL-3.0 开源并提供完整对应源码；通过网络向用户提供服务时也需提供源码获取方式。

---

<div align="center">

**KeyLume · 键光**

*Lightweight, native, real-time glass OSD for Windows 11.*

</div>
