<div align="center">
  <img src="assets/readme-banner.svg" alt="KeyLume — Real-time glass OSD for Windows 11" width="100%" />
</div>

<div align="center">

[![Windows 11](https://img.shields.io/badge/Windows-11%2022H2%2B-0078D4?style=flat-square&logo=windows11&logoColor=white)](https://github.com/Young-ZJ66/KeyLume)
[![Rust](https://img.shields.io/badge/Rust-1.101%2B-DEA584?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Version](https://img.shields.io/badge/version-0.1.0-22c55e?style=flat-square)](https://github.com/Young-ZJ66/KeyLume/releases)
[![Size](https://img.shields.io/badge/binary-~0.8%20MB-7c5cff?style=flat-square)](https://github.com/Young-ZJ66/KeyLume/releases)
[![Languages](https://img.shields.io/badge/languages-12-0ea5e9?style=flat-square)](#-多语言)

**键光 · 让每一次按键状态，都清晰可见。**

KeyLume 是一款为 Windows 11 打造的原生轻量键盘状态 OSD 工具：按下 Caps Lock / Num Lock / Scroll Lock 时，在屏幕底部浮现一块**真正实时透出背景的毛玻璃卡片**。没有全局钩子，没有后台轮询，只有毫秒级响应和几乎为零的资源占用。

[下载安装](#-下载安装) · [功能特性](#-为什么选择-keylume) · [界面预览](#-界面预览) · [从源码构建](#-从源码构建) · [路线图](#-路线图)

</div>

---

## ✨ 为什么选择 KeyLume

| | |
| :--- | :--- |
| 🪟 **真正的实时毛玻璃** | 默认基于 Windows.UI.Composition **HostBackdropBrush** 实时采样并模糊窗口后方，叠加普通玻璃外观（白色 3% 底色、顶部 0.9 内高光、1px 内描边 0.3、底部 0.25 内高光、双层外阴影）。开启「液态玻璃」后，进一步通过 Windows Magnification API 的透明镜像实时捕获 OSD 后方桌面，经 Windows Graphics Capture 送入 D3D11 着色器复刻 SVG 位移图折射与三通道色散（中心清晰、边缘弯曲与轻微彩边），全局生效且背景变化即时更新；镜像不可用时回退窗口捕获，再回退默认玻璃。 |
| ⚡ **毫秒级响应** | 通过 Raw Input（`RIDEV_INPUTSINK`）监听锁键，不安装键盘钩子；6 张状态表面启动时预渲染。本机实测首次显示约 **4 ms**，后续 **< 1 ms**。 |
| 🪶 **原生轻量** | Rust + Win32 + Direct2D / DirectWrite / DirectComposition 全原生实现，静态链接 CRT，单文件约 **0.8 MB**，无 VC++ 运行库依赖。 |
| 🎨 **为细节而生** | 自绘玻璃卡片、预乘 alpha 圆角、淡入淡出与交叉过渡、弹簧阻尼开关；支持主题（跟随系统 / 深色 / 浅色）、尺寸、透明度、模糊度（0~100%）、停留时长、显示器与底部偏移。 |
| 🌍 **12 种语言** | 简体中文、繁體中文、English、日本語、한국어、Deutsch、Français、Español、Português、Italiano、Русский、Tiếng Việt，界面 / OSD / 托盘即时切换。 |
| 🖥️ **现代设置窗口** | 原生 Mica 自绘窗口，支持自由缩放、最大化与垂直滚动；带实时预览舞台、真实桌面预览、显示器下拉选择与检查更新动画。 |
| 🧩 **安静地待命** | 系统托盘常驻、单实例运行、可选开机自启；空闲 CPU 约 **0.00 ms / 5 s**，空闲 Working Set 约 **1~3 MB**。 |

## 🎛 界面预览

<div align="center">
  <img src="assets/readme-osd.svg" alt="KeyLume OSD 状态预览" width="100%" />
</div>

<div align="center">
  <img src="assets/readme-settings.svg" alt="KeyLume 设置窗口预览" width="100%" />
</div>

## 📊 性能实测

> 测试环境：Windows 11 26H2 x64 · 1920×1080 @125% · release 构建（`opt-level = 3`、thin LTO、`panic = abort`、静态 CRT）

| 指标 | 实测结果 |
| :--- | :--- |
| 首次 OSD 显示延迟 | **~4 ms** |
| 后续 OSD 显示延迟 | **< 1 ms** |
| 空闲 CPU 占用 | **0.00 ms / 5 s** |
| 空闲 Working Set | **1~3 MB** |
| 可执行文件大小 | **~0.8 MB** |

## 📦 下载安装

前往 [Releases](https://github.com/Young-ZJ66/KeyLume/releases) 下载最新版本：

| 版本 | 说明 |
| :--- | :--- |
| **安装版** `KeyLume-<version>-setup.exe` | Inno Setup 安装包，自动创建开始菜单与桌面快捷方式，按用户安装，无需管理员权限。 |
| **便携版** `KeyLume-<version>-portable.zip` | 解压即用，目录内含 `portable.flag`，配置保存在同目录 `config.json`，不写入系统。 |

**系统要求**：Windows 11 22H2 及以上（x64）。

## 🚀 从源码构建

**环境要求**

- Windows 11 22H2+ x64
- [Rust](https://www.rust-lang.org/tools/install) stable（MSVC 工具链）
- Visual Studio Build Tools 2022（含 Windows SDK 10.0.26100）

```powershell
git clone https://github.com/Young-ZJ66/KeyLume.git
cd KeyLume

# 运行测试与检查
cargo test
cargo clippy --all-targets -- -D warnings

# 构建 release（target\release\keylume.exe）
cargo build --release

# 生成安装包与便携版（需要 Inno Setup 6）
powershell -ExecutionPolicy Bypass -File tools\package.ps1
```

打包产物输出到 `dist\`：

- `KeyLume-<version>-setup.exe`
- `KeyLume-<version>-portable.zip`

## ⚙️ 配置说明

配置文件默认位于 `%APPDATA%\KeyLume\config.json`；日志位于 `%APPDATA%\KeyLume\keylume.log`。配置损坏时会自动备份为 `config.bad-<时间戳>.json` 并回退默认值，越界参数会自动钳制并回写。

```json
{
  "version": 1,
  "general": {
    "autoStart": false,
    "language": "zh-CN"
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
    "offsetBottomDp": 72,
    "keys": { "capsLock": true, "numLock": true, "scrollLock": true }
  }
}
```

| 字段 | 说明 |
| :--- | :--- |
| `general.language` | 界面语言，默认 `zh-CN`，支持 12 种语言 |
| `general.theme` | 软件界面主题：`system`（跟随系统）/ `dark` / `light`，默认 `system` |
| `general.hideTrayIcon` | 是否隐藏托盘图标，默认 `false` |
| `general.runAsAdmin` | 是否以管理员身份启动（打开时触发 UAC 重启提权），默认 `false` |
| `osd.scale` | OSD 尺寸，`0.8 ~ 1.5`，默认 `1.0` |
| `osd.opacity` | 整体不透明度，`0.3 ~ 1.0`，默认 `1.0` |
| `osd.blurPercent` | 背景模糊度 `0 ~ 100`，默认 `20`；`0` 为不模糊 |
| `osd.durationMs` | 停留时长，`400 ~ 3000` ms，默认 `1000` |
| `osd.theme` | `system` / `dark` / `light` |
| `osd.monitor` | 实际显示器设备名，空字符串表示主屏 |
| `osd.offsetBottomDp` | 兼容旧配置的字段（已不再参与定位） |
| `osd.posXPercent` / `osd.posYPercent` | OSD 位置百分比 `0 ~ 100`，原点为显示器工作区左下角（X 向右增大、Y 向上增大，默认 `50, 0` 即底部居中贴边）；设置页支持 9 种贴边预设（左上/中上/右上/左中/中间/右中/左下/中下/右下）与 X/Y 滑块拖动，非预设值自动显示为“自定义” |
| `osd.realGlass` | 「液态玻璃」开关（默认关闭）：开启后通过 Windows Magnification API 的透明镜像窗口实时捕获 OSD 后方桌面（排除 OSD 自身，不依赖前台窗口大小），再经 WGC 送入 D3D11 位移/色散着色器实现全局 SVG 液态折射；Magnification 不可用时回退 WGC 窗口捕获，再回退默认实时玻璃；不影响系统截图/录屏 |

> **便携模式**：在 `keylume.exe` 同目录放置 `portable.flag`，配置改读写同目录 `config.json`。

## 🗺️ 路线图

- [x] **V1.0** — 锁键 OSD（Caps Lock / Num Lock / Scroll Lock）、HostBackdropBrush 实时玻璃、无色液态玻璃默认外观、液态玻璃实时折射（实验）、Raw Input 监听、托盘与单实例、原生设置窗口、12 种语言、安装包与便携版
- [ ] **V1.1** — 液态玻璃视觉增强、音量 OSD 评估
- [ ] **V2.0** — 输入法自动切换规则：按前台窗口匹配规则自动切换中英文状态（`SetWinEventHook` + 规则引擎 + 常见切换快捷键模拟）

## 🤝 反馈与贡献

- 发现问题或有功能建议？欢迎提交 [Issue](https://github.com/Young-ZJ66/KeyLume/issues)。
- 如果 KeyLume 对你有帮助，欢迎点一个 ⭐ **Star** 支持项目。

---

<div align="center">

**KeyLume · 键光**

*Lightweight, native, real-time glass OSD for Windows 11.*

</div>
