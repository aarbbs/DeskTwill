# DeskTwill

Windows x64 桌面效率工具，使用 Rust 和 GPUI 构建。支持截图标注、滚动长图、录屏和本地文字识别，内置便签与剪贴板历史。

[使用指南](docs/guide.md) · [构建和测试](#构建和测试) · [验证记录](docs/verification.md) · [版本发布](https://github.com/aarbbs/DeskTwill/releases)

| 工具 | 设置 |
| --- | --- |
| ![浅色工具页](docs/screenshots/launcher-light.png) | ![主窗口中的设置](docs/screenshots/settings.png) |

## 快速上手

构建后运行 `dist\DeskTwill.exe`。首次启动会询问是否随 Windows 启动、是否记录剪贴板以及保留条数。登录启动和剪贴板记录默认关闭。程序启动时注册托盘图标，右键可打开便签、剪贴板历史、设置或退出程序。

| 操作 | 默认快捷键 |
| --- | --- |
| 开始截图 | `Ctrl+Shift+A` |
| 滚动长图、录屏、提取文字 | 工具页 `F2`、`F3`、`F4` |
| 新建便签、剪贴板历史 | `Ctrl+N`、`Ctrl+H` |
| 设置 | `Ctrl+,` |
| 快捷键速查 | 工具页 `?` |

主窗口固定为 800 × 520 逻辑像素。点击左下角「设置」进入当前窗口的设置页，在「常规」中切换[深色主题](docs/screenshots/launcher-dark.png)。点击返回入口或按 `Esc` 返回之前的页面。

便签、剪贴板历史和偏好保存在 `%LOCALAPPDATA%\DeskTwill\`。剪贴板历史只在用户同意后记录新内容，支持保留 25、50 或 100 条。详见[本机存储与隐私](docs/guide.md#便签与剪贴板历史)。

## 构建和测试

> **禁止在桌面 1 测试。** 下列测试命令会新建临时 Win32 后台桌面，确认与用户输入桌面分离后再执行，结束后释放。若创建或校验失败，脚本将报错停止。直接运行 `cargo test` 或双击成品会绕过隔离。详见[项目开发规则](AGENTS.md)。

项目使用 Rust 1.101.0、Cargo 1.101.0、GPUI 0.3.0 和 gpui_platform 0.3.0，工具链及依赖由 `rust-toolchain.toml` 和 `Cargo.lock` 固定。需要 rustup、MSVC x64 C++ 构建工具和 Windows SDK。首次构建需下载依赖。脚本将 Cargo、rustup 和临时文件放在项目内 `.local`，结束后恢复进程环境。

```powershell
# 在项目根目录执行，按需选一项
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\build.ps1
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\build.ps1 -Check
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\build.ps1 -Smoke
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\build.ps1 -Previews

# 比较产物哈希，独立启动并关闭主窗口
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\check-launch.ps1

# 通过 MCP 操作隔离桌面上的合成场景，验证控件、预览和窗口切换
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\check-launch.ps1 -Mcp
```

可选的 [gpui-mcp 接入说明](mcp/README.md) 包含 Codex 配置、控件操作和离屏预览方法。MCP 使用独立的 Cargo 工作区、锁文件和编译目录，正式版不需要安装 MCP。

`-Check` 增加格式、严格 Clippy 和常规测试。`-Smoke` 还会打开真实 GPUI 测试窗口，运行 OCR 和视频编解码测试。`-Previews` 包含上述验证，并在 `.local/previews/` 生成合成样例，不会覆盖文档插图。交互测试坐标基于 96 DPI，需要已登录的 Windows 会话、中英文 OCR 语言包和本地 FFmpeg。测试窗口仅在后台桌面显示，无需切换任务视图中的桌面。

运行 `-Smoke` 或 `-Previews` 时，脚本先查询自建窗口的 Windows.Graphics.Capture 尺寸。如果系统拒绝探测或连续两次返回 0×0，脚本会以 `SKIPPED` 标明跳过 `capture::content::allowed_window_surface`。此时不能宣称已验证真实合成取帧，其他测试照常执行。剪贴板历史和便签测试仅使用临时数据库与合成数据，启动检查也会单独指定临时用户数据目录。

## 工程结构

| 目录 | 内容 |
| --- | --- |
| [src](src/) | 取帧、标注、滚动拼接、音视频、OCR 与本地存储 |
| [src/ui/launcher](src/ui/launcher/) | 主窗口中的便签、剪贴板、引导和设置 |
| [src/ui/overlay](src/ui/overlay/) | 选区、工具栏、录制控制和预览 |
| [assets](assets/) | 图标、界面资源及 Windows 版本信息 |
| [scripts](scripts/) | 隔离桌面与启动检查 |
| [mcp](mcp/) | 可选的 GPUI 界面自动化工作区 |
| [docs](docs/) | 使用指南、界面示例与验证记录 |

### 内置插件和权限

[内置插件注册表](src/ui/launcher/plugins.rs)集中声明加载顺序、侧栏入口、快捷操作和权限。当前两个插件随主程序编译分发，共用本地存储和双栏视图。主程序不读取在线插件目录，也不会安装第三方代码。

新增敏感操作时，在插件的 `Consent` 中提供有版本的权限标识、用途说明、当前状态和保存回调。引导按顺序询问用户，`reviewed` 只记录已作出选择的权限版本。服务启动仍需检查具体的授权状态。扩大访问范围时应更换权限版本并再次询问。旧版用户主动开启的剪贴板记录沿用原配置。

## 版本更新

更新来自 [aarbbs/DeskTwill 的 GitHub Releases](https://github.com/aarbbs/DeskTwill/releases)。发布时使用高于当前版本的正式版标签（例如 `v0.7.1`），上传名为 `DeskTwill.exe` 的 Windows x64 文件。程序通过系统自带的 `curl.exe` 请求最近 30 条发布记录，跳过草稿和预发布版本。核对文件大小及 GitHub 提供的 SHA-256 摘要后在程序目录替换，并保留上一版 `.exe.previous`。更新需要程序目录的写权限，下载请求不携带本地便签或剪贴板数据。
