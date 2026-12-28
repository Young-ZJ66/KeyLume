# SmartKey

SmartKey 是一款面向 Windows 11 的轻量级键盘状态提示与输入法场景管理工具。

## 核心特性（规划）

- **锁键 OSD**：Caps Lock / Num Lock / Scroll Lock 状态切换时，在屏幕底部居中显示毛玻璃提示，响应目标 < 30ms，空闲零占用。
- **场景规则（V2）**：按前台窗口自动切换中英文输入状态，支持 Shift / Ctrl+Space 等可配置切换方式。
- **原生实现**：Rust + Win32 + Direct2D / DirectComposition，单 exe、无运行时依赖。

## 文档

- [需求规格说明书](docs/01-需求规格说明书.md)
- [技术方案设计](docs/02-技术方案设计.md)
- [视觉稿](原型/SmartKey-视觉稿.html)

## 状态

需求与技术方案评审阶段（v0.1）。V1 范围：仅 OSD 提示；输入法自动切换为 V2。
