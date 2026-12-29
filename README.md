# DeskTwill

Windows x64 桌面效率工具，使用 Rust 和 GPUI 构建。支持截图标注、滚动长图、录屏和本地文字识别，首次安装按截图、便签、剪贴板的顺序启用三个插件，均可卸载和重装。

**当前处于测试开发阶段。** Release 用于分发可测试的构建，后续版本可能更改数据格式和插件接口，不保证向后兼容。

[使用指南](docs/guide.md) · [构建和测试](#构建和测试) · [验证记录](docs/verification.md) · [版本发布](https://github.com/aarbbs/DeskTwill/releases)

| 首页 | 设置 |
| --- | --- |
| ![浅色首页](docs/screenshots/launcher-light.png) | ![主窗口中的设置](docs/screenshots/settings.png) |

## 快速上手

构建后运行 `dist\DeskTwill.exe`。首次启动会询问是否随 Windows 启动、是否记录剪贴板以及保留条数。登录启动和剪贴板记录默认关闭。程序启动时注册托盘图标，右键可打开便签、剪贴板历史、设置或退出程序。

| 操作 | 默认快捷键 |
| --- | --- |
| 搜索首页插件、打开首项 | `Ctrl+F`、`Enter` |
| 开始截图 | `Ctrl+Shift+A`，也可在[截图页](docs/screenshots/capture.png)按 `Enter` |
| 截图取色 | 单按 `Shift` 切换 HEX / RGB，`Ctrl+C` 复制颜色值 |
| 滚动长图、录屏、提取文字 | 主窗口 `F2`、`F3`、`F4` |
| 新建便签、剪贴板历史 | `Ctrl+N`、`Ctrl+H` |
| 设置 | `Ctrl+,` |
| 快捷键速查 | 截图页 `?` |

主窗口首次打开时根据主屏工作区和 Windows 缩放比例居中显示。可拖动边框调整大小，或用右上角按钮最大化、还原。下次启动会恢复上次的位置、大小和最大化状态。原显示器断开时会回到主屏。

点击底栏左侧版本号可离线查看[本版本更新](docs/screenshots/release-notes.png)。底栏还显示插件启用数量、剪贴板记录状态和更新通道。点击左下角「设置」进入设置页，在「常规」中切换[深色主题](docs/screenshots/launcher-dark.png)。点击左侧导航切换页面。在设置页可按 `Esc` 或 `Alt+←` 返回原页面。

[首页](docs/screenshots/launcher-light.png)以小卡片显示全部已启用的插件，键帽旁标明「全局」或「应用内」。点击搜索框或按 `Ctrl+F` 后可按名称或用途[搜索](docs/screenshots/home-search.png)。左侧「截图」集中提供截图、长图、录屏和提取文字。侧栏显示前 4 个未隐藏的插件。在[设置 → 侧栏](docs/screenshots/settings-sidebar.png)拖动手柄或点击箭头排序，拖动时越靠近列表上下边缘，滚动越快。各插件的快捷键和偏好在插件页右上角「插件设置」中调整。

[插件市场](docs/guide.md#插件市场)自动检查目录更新，也可点击「刷新市场」立即检查。安装和升级插件需要手动确认。首页显示插件动态和可更新数量。每个插件都有自己的版本号和[更新日志](docs/screenshots/plugin-history-fresh.png)。首次安装保存截至当前版本的所有发布说明，跨版本更新自动补齐跳过的版本，断网后也能回看。主程序在[设置 → 更新与关于](docs/screenshots/settings-update.png)中管理更新。默认每天检查稳定版，后台下载并校验，手动确认安装。点击该页的[下载与代理](docs/screenshots/settings-network.png)可选主程序下载来源，并设置与市场共用的网络代理。

便签、剪贴板历史和偏好保存在 `%LOCALAPPDATA%\DeskTwill`。剪贴板历史只在用户同意后记录，文字默认 500 条，图片默认 100 条，两类可独立设置 1–10000 条。历史仅按条数保留，实际占用随内容大小变化。再次复制相同内容会将原记录移到最前。详见[本机存储与隐私](docs/guide.md#便签与剪贴板历史)。

## 构建和测试

[工具选型与容量规则](docs/tool-architecture.md) · [本机性能对照与自查库](docs/performance.md)

使用 `./build.ps1 -Benchmark` 复测剪贴板和插件宿主。开发时可用 `./build.ps1 -SeedPreview` 创建独立的 10000 条自查库，已有同名库时拒绝覆盖。退出程序后运行 `./dist/DeskTwill.exe --preview` 可进入自查库。直接启动使用常规配置。

> 常规检查直接在当前桌面运行，无可见测试窗口。成品启动和自绘色卡在首次显示前定位到主屏工作区左上角，距左、上边缘各 8 个物理像素，宽高均控制在工作区的 40% 以内，不抢焦点。全程避开屏幕中间区域。详见[项目开发规则](AGENTS.md)。

项目使用 Rust 和 Cargo 1.101.0、rustup 1.29.4、GPUI 和 gpui_platform 0.3.0。需要 MSVC x64 C++ 构建工具和 Windows SDK。脚本在项目目录准备 rustup，不修改系统安装。录屏使用内嵌的 FFmpeg 9.1，构建时校验下载包的 SHA-256，使用时无需安装或联网。详见[构建来源和分发说明](docs/ffmpeg.md)。首次构建需下载依赖。脚本将 Cargo、rustup 和临时文件放在项目内 `.local`，结束后恢复进程环境。

```powershell
# 在线核对工具链与最新稳定版，更新和发布前运行
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\check-toolchains.ps1

# 在项目根目录执行，按需选一项
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\build.ps1
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\build.ps1 -Check
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\build.ps1 -Smoke
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\build.ps1 -Previews

# 在隔离桌面直接验证录屏工具条、暂停、音轨、键帽、回放和另存对话框
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\build.ps1 -VideoPreview

# 单独验证左上角的自绘色卡取帧
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\build.ps1 -Foreground

# 比较产物哈希，在左上角启动并关闭主窗口，或显式选用后台
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\check-launch.ps1
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\check-launch.ps1 -Background

# 通过 MCP 操作隔离桌面上的合成场景，验证控件、预览和窗口切换
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\check-launch.ps1 -Mcp
```

可选的 [gpui-mcp 接入说明](mcp/README.md) 包含 Codex 配置、控件操作和离屏预览方法。MCP 使用独立的 Cargo 工作区、锁文件和编译目录，正式版不需要安装 MCP。

`-Check` 增加格式、严格 Clippy 和常规测试。`-Smoke` 还会打开真实 GPUI 测试窗口，运行 OCR 和视频编解码测试。`-Previews` 包含上述验证，并在 `.local/previews/` 生成合成样例，不会覆盖文档插图。交互测试坐标基于 96 DPI，需要已登录的 Windows 会话、中英文 OCR 语言包。全屏、全局快捷键和界面自动化（含 MCP）始终在后台桌面运行。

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

独立插件的第一个接口支持文本输入和文本输出。执行 `powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-plugins.ps1 -Stage` 即可生成市场目录、插件包、完整的版本日志和本地离线副本。将插件包、版本日志和目录发布到项目的 `main` 分支后，用户即可刷新下载。构建插件无需重新编译 DeskTwill。详见[插件开发与发布指南](docs/plugins.md)。

截图、便签和剪贴板是[原生插件](src/ui/launcher/plugins.rs)。原生实现随主程序编译，安装和卸载在本机完成。卸载保留本机数据，重新启用或安装剪贴板后需单独开启记录。

为原生插件新增敏感操作时，在 `Consent` 中提供有版本的权限标识、用途说明、当前状态和保存回调。引导按顺序询问用户，`reviewed` 只记录已作出选择的权限版本。服务启动仍需检查具体的授权状态。扩大访问范围时应更换权限版本并再次询问。旧版用户主动开启的剪贴板记录沿用原配置。

## 版本更新

更新来自 [aarbbs/DeskTwill 的 GitHub Releases](https://github.com/aarbbs/DeskTwill/releases)。发布时使用高于当前版本的语义化版本标签（例如 `v0.8.1`），同步更新版本日志、程序版本和 Windows 文件版本，上传名为 `DeskTwill.exe` 的 Windows x64 文件。程序通过系统 `curl.exe` 请求最近 30 条发布记录，跳过草稿。稳定通道跳过预发布版，测试通道接受稳定和预发布版，两者均只接受更高版本。下载后核对文件大小、GitHub 提供的 SHA-256 摘要和文件版本的主、次、修订号。确认安装后再次校验摘要，在程序目录替换，并保留上一版 `.exe.previous`。更新需要程序目录的写权限，下载请求不携带本地便签或剪贴板数据。
