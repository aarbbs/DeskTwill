# DeskTwill

Windows x64 桌面效率工具，使用 Rust 和 GPUI 构建。支持截图标注、滚动长图、录屏和本地文字识别，内置便签与剪贴板历史。

[使用指南](docs/guide.md) · [构建和测试](#构建和测试) · [验证记录](docs/verification.md) · [版本发布](https://github.com/aarbbs/DeskTwill/releases)

| 首页 | 设置 |
| --- | --- |
| ![浅色首页](docs/screenshots/launcher-light.png) | ![主窗口中的设置](docs/screenshots/settings.png) |

## 快速上手

构建后运行 `dist\DeskTwill.exe`。首次启动会询问是否随 Windows 启动、是否记录剪贴板以及保留条数。登录启动和剪贴板记录默认关闭。程序启动时注册托盘图标，右键可打开便签、剪贴板历史、设置或退出程序。

| 操作 | 默认快捷键 |
| --- | --- |
| 开始截图 | `Ctrl+Shift+A` |
| 滚动长图、录屏、提取文字 | 首页 `F2`、`F3`、`F4` |
| 新建便签、剪贴板历史 | `Ctrl+N`、`Ctrl+H` |
| 设置 | `Ctrl+,` |
| 快捷键速查 | 首页 `?` |

主窗口固定为 880 × 580 逻辑像素，标题旁显示版本号。点击左下角「设置」进入设置页，在「常规」中切换[深色主题](docs/screenshots/launcher-dark.png)。点击左侧导航切换页面，或按 `Esc`、`Alt+←` 返回之前的页面。

在「设置」上方的[插件市场](docs/guide.md#插件市场)可启用字数统计、管理便签和剪贴板。停用插件保留已有数据，重新启用剪贴板后需单独开启记录。

便签、剪贴板历史和偏好保存在 `%LOCALAPPDATA%\DeskTwill\`。剪贴板历史只在用户同意后记录新内容，支持保留 25、50 或 100 条。详见[本机存储与隐私](docs/guide.md#便签与剪贴板历史)。

## 构建和测试

> 默认在专用 Win32 后台桌面测试。加 `-Foreground` 可在当前桌面左上角验证自建窗口取帧或成品启动。前台窗口在显示前完成定位，距主屏工作区左、上边缘各 8 个物理像素，宽高均控制在工作区的 40% 以内，不抢焦点。详见[项目开发规则](AGENTS.md)。

项目使用 Rust 1.101.0、Cargo 1.101.0、GPUI 0.3.0 和 gpui_platform 0.3.0，工具链及依赖由 `rust-toolchain.toml` 和 `Cargo.lock` 固定。需要 rustup、MSVC x64 C++ 构建工具和 Windows SDK。首次构建需下载依赖。脚本将 Cargo、rustup 和临时文件放在项目内 `.local`，结束后恢复进程环境。

```powershell
# 在项目根目录执行，按需选一项
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\build.ps1
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\build.ps1 -Check
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\build.ps1 -Smoke
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\build.ps1 -Previews

# 只测前台色卡取帧，或在完整预览检查中将这项放到前台
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\build.ps1 -Foreground
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\build.ps1 -Previews -Foreground

# 比较产物哈希，独立启动并关闭主窗口
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\check-launch.ps1
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\check-launch.ps1 -Foreground

# 通过 MCP 操作隔离桌面上的合成场景，验证控件、预览和窗口切换
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\check-launch.ps1 -Mcp
```

可选的 [gpui-mcp 接入说明](mcp/README.md) 包含 Codex 配置、控件操作和离屏预览方法。MCP 使用独立的 Cargo 工作区、锁文件和编译目录，正式版不需要安装 MCP。

`-Check` 增加格式、严格 Clippy 和常规测试。`-Smoke` 还会打开真实 GPUI 测试窗口，运行 OCR 和视频编解码测试。`-Previews` 包含上述验证，并在 `.local/previews/` 生成合成样例，不会覆盖文档插图。交互测试坐标基于 96 DPI，需要已登录的 Windows 会话、中英文 OCR 语言包和本地 FFmpeg。全屏、全局快捷键和界面自动化（含 MCP）始终在后台桌面运行。

后台桌面无法取得 Windows.Graphics.Capture 窗口表面时，`-Smoke` 或 `-Previews` 会单独标明 `SKIPPED`。可用 `build.ps1 -Foreground` 补测。该命令只执行 `capture::content::allowed_window_surface`，校验自绘的 320×180 色卡，不读取桌面或其他应用。与 `-Check`、`-Smoke` 或 `-Previews` 合用时，先在后台完成其他检查，再在前台执行此项。

启动检查只使用临时数据目录。前台模式按比例限制测试窗口大小，禁用交互、托盘和全局快捷键，以关闭消息退出。正常启动的窗口位置和尺寸保持不变。桌面或窗口位置校验失败时，脚本会报错停止。

## 工程结构

| 目录 | 内容 |
| --- | --- |
| [src](src/) | 取帧、标注、滚动拼接、音视频、OCR 与本地存储 |
| [src/ui/launcher](src/ui/launcher/) | 主窗口、插件市场、内置插件、引导和设置 |
| [src/ui/overlay](src/ui/overlay/) | 选区、工具栏、录制控制和预览 |
| [assets](assets/) | 图标、界面资源及 Windows 版本信息 |
| [scripts](scripts/) | 测试桌面与启动检查 |
| [mcp](mcp/) | 可选的 GPUI 界面自动化工作区 |
| [docs](docs/) | 使用指南、界面示例与验证记录 |

### 内置插件和权限

[内置插件注册表](src/ui/launcher/plugins.rs)集中声明稳定标识、默认启用状态、加载顺序、侧栏入口、快捷操作和权限。插件随主程序编译分发，市场离线可用。主程序不读取在线插件目录，也不会安装第三方代码。参阅[插件市场原理与开发指南](docs/plugins.md)，了解如何在源码中增加工具、复用宿主能力，以及何时适合做独立应用。

新增敏感操作时，在插件的 `Consent` 中提供有版本的权限标识、用途说明、当前状态和保存回调。引导按顺序询问用户，`reviewed` 只记录已作出选择的权限版本。服务启动仍需检查具体的授权状态。扩大访问范围时应更换权限版本并再次询问。旧版用户主动开启的剪贴板记录沿用原配置。

## 版本更新

更新来自 [aarbbs/DeskTwill 的 GitHub Releases](https://github.com/aarbbs/DeskTwill/releases)。发布时使用高于当前版本的正式版标签（例如 `v0.7.1`），上传名为 `DeskTwill.exe` 的 Windows x64 文件。程序通过系统自带的 `curl.exe` 请求最近 30 条发布记录，跳过草稿和预发布版本。核对文件大小及 GitHub 提供的 SHA-256 摘要后在程序目录替换，并保留上一版 `.exe.previous`。更新需要程序目录的写权限，下载请求不携带本地便签或剪贴板数据。
