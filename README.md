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

在[插件市场](docs/guide.md#插件市场)点击「刷新市场」发现、安装和更新独立插件。安装后可以从[首页](docs/screenshots/launcher-plugins.png)、侧栏或[全部工具](docs/screenshots/all-tools.png)直接打开。到[设置 → 侧栏](docs/screenshots/settings-sidebar.png)调整顺序和显示的插件。侧栏最多显示 4 个工具，其余可按名称、用途或插件 ID 搜索打开。

首页显示插件动态和可更新数量。每个插件都有自己的版本号和[更新日志](docs/screenshots/plugin-history-fresh.png)。首次安装保存截至当前版本的所有发布说明，跨版本更新自动补齐跳过的版本，断网后也能回看。DeskTwill 自身的更新在「设置 → 更新与关于」中管理。

便签、剪贴板历史和偏好保存在 `%LOCALAPPDATA%\DeskTwill\`。剪贴板历史只在用户同意后记录，支持保留 25、50 或 100 条。再次复制相同内容会将原记录移到最前。详见[本机存储与隐私](docs/guide.md#便签与剪贴板历史)。

## 构建和测试

> 常规检查直接在当前桌面运行，无可见测试窗口。成品启动和自绘色卡在首次显示前定位到主屏工作区左上角，距左、上边缘各 8 个物理像素，宽高均控制在工作区的 40% 以内，不抢焦点。全程避开屏幕中间区域。详见[项目开发规则](AGENTS.md)。

项目使用 Rust 1.101.0、Cargo 1.101.0、GPUI 0.3.0 和 gpui_platform 0.3.0，工具链及依赖由 `rust-toolchain.toml` 和 `Cargo.lock` 固定。需要 rustup、MSVC x64 C++ 构建工具和 Windows SDK。首次构建需下载依赖。脚本将 Cargo、rustup 和临时文件放在项目内 `.local`，结束后恢复进程环境。

```powershell
# 在项目根目录执行，按需选一项
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\build.ps1
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\build.ps1 -Check
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\build.ps1 -Smoke
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\build.ps1 -Previews

# 单独验证左上角的自绘色卡取帧
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\build.ps1 -Foreground

# 比较产物哈希，在左上角启动并关闭主窗口，或显式选用后台
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\check-launch.ps1
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\check-launch.ps1 -Background

# 通过 MCP 操作隔离桌面上的合成场景，验证控件、预览和窗口切换
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\check-launch.ps1 -Mcp
```

可选的 [gpui-mcp 接入说明](mcp/README.md) 包含 Codex 配置、控件操作和离屏预览方法。MCP 使用独立的 Cargo 工作区、锁文件和编译目录，正式版不需要安装 MCP。

`-Check` 增加格式、严格 Clippy 和常规测试。`-Smoke` 还会打开真实 GPUI 测试窗口，运行 OCR 和视频编解码测试。`-Previews` 包含上述验证，并在 `.local/previews/` 生成合成样例，不会覆盖文档插图。交互测试坐标基于 96 DPI，需要已登录的 Windows 会话、中英文 OCR 语言包和本地 FFmpeg。全屏、全局快捷键和界面自动化（含 MCP）始终在后台桌面运行。

`-Smoke` 和 `-Previews` 会自动在左上角用 Windows.Graphics.Capture 检查自绘的 320×180 色卡，不读取桌面或其他应用。单独运行 `build.ps1 -Foreground` 只执行该项。原有的 `-Check -Foreground` 会在常规检查后追加色卡测试。

发布插件后可单独运行 `build.ps1 -CheckMarket`。它使用主程序的下载逻辑匿名读取线上目录、插件包和版本日志，与当前源码目录比对，在临时数据库中验证安装和离线重开。常规测试和界面测试使用本地样例。

启动检查只使用临时数据目录。前台模式按比例限制测试窗口大小，禁用交互、托盘和全局快捷键，以关闭消息退出。正常启动的窗口位置和尺寸保持不变。桌面或窗口位置校验失败时，脚本会报错停止。

## 工程结构

| 目录 | 内容 |
| --- | --- |
| [src](src/) | 取帧、标注、滚动拼接、音视频、OCR 与本地存储 |
| [src/ui/launcher](src/ui/launcher/) | 主窗口、插件市场、内置插件、引导和设置 |
| [market](market/) | 独立插件源码、在线目录和版本化的 WebAssembly 包 |
| [src/ui/overlay](src/ui/overlay/) | 选区、工具栏、录制控制和预览 |
| [assets](assets/) | 图标、界面资源及 Windows 版本信息 |
| [scripts](scripts/) | 插件构建、测试桌面与启动检查 |
| [mcp](mcp/) | 可选的 GPUI 界面自动化工作区 |
| [docs](docs/) | 使用指南、界面示例与验证记录 |

### 插件开发与发布

独立插件的第一个接口支持文本输入和文本输出。参考[文本去重示例](market/src/unique-lines/)，执行 `powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-plugins.ps1 -Stage` 即可生成市场目录、插件包、完整的版本日志和本地离线副本。将插件包、[版本日志](market/history/)和目录发布到项目的 `main` 分支后，用户即可刷新下载。构建插件无需重新编译 DeskTwill。详见[插件开发与发布指南](docs/plugins.md)。

便签、剪贴板和字数统计仍为[内置工具](src/ui/launcher/plugins.rs)。它们可以离线启停，代码随主程序编译。停用保留已有数据，重新启用剪贴板后需单独开启记录。

为内置工具新增敏感操作时，在 `Consent` 中提供有版本的权限标识、用途说明、当前状态和保存回调。引导按顺序询问用户，`reviewed` 只记录已作出选择的权限版本。服务启动仍需检查具体的授权状态。扩大访问范围时应更换权限版本并再次询问。旧版用户主动开启的剪贴板记录沿用原配置。

## 版本更新

更新来自 [aarbbs/DeskTwill 的 GitHub Releases](https://github.com/aarbbs/DeskTwill/releases)。发布时使用高于当前版本的正式版标签（例如 `v0.7.1`），上传名为 `DeskTwill.exe` 的 Windows x64 文件。程序通过系统自带的 `curl.exe` 请求最近 30 条发布记录，跳过草稿和预发布版本。核对文件大小及 GitHub 提供的 SHA-256 摘要后在程序目录替换，并保留上一版 `.exe.previous`。更新需要程序目录的写权限，下载请求不携带本地便签或剪贴板数据。
