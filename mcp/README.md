# 在隔离桌面使用 gpui-mcp

在 DeskTwill 根目录运行以下命令。首次运行需要 Git 和项目的 Rust 构建环境。

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\scripts\check-launch.ps1 -Mcp
```

脚本验证 MCP 握手、首次引导、首页初始焦点与搜索、侧栏排序和边距、主设置和插件设置分离、市场启停开关、全部停用后恢复与插件快捷键、快捷键速查表、拖选、方向键微调、六个标注快捷键、PNG 预览和滚动截图控制条，再逐层退出并检查正式版文件哈希。退出码为零表示这条链路通过。原版 GPUI 的回归测试仍用根目录的 `build.ps1 -Smoke`。

## 在 Codex 中调试

[项目配置](../.codex/config.toml) 注册了 `desktwill_gpui`。在信任此项目且已重新加载配置的 Codex 会话中，从仓库根目录使用。可用 `codex mcp get desktwill_gpui` 查看配置。其他 stdio 客户端可以用相同的启动参数，工作目录设为仓库根目录。

1. 调用 `list_apps`。首次调用工具时才构建并打开测试程序。主窗口名为 `launcher`。
2. 调用 `get_ui_tree` 读取当前控件。初次打开时向 `click_element` 传入 `{"id":"确认并开始"}` 以接受默认关闭选项。在首页点击 `{"id":"截图"}`，等待 `capture` 控件出现，再传入 `{"id":"capture"}` 打开合成场景。
3. 每次打开或关闭窗口后重新调用 `list_apps`。使用 `select_app` 传入新窗口的 `target_id`。选区窗口名为 `overlay`，滚动截图和录屏控制条名为 `panel`。父窗口隐藏时仍可被发现。
4. 向 `pointer_drag` 传入 `{"from_x":40,"from_y":90,"to_x":280,"to_y":185,"steps":5}`，再读取标注工具栏。坐标是相对所选窗口的逻辑像素。
5. 要看界面，先调用 `list_app_commands`，再向 `execute_app_command` 传入 `{"name":"render_preview","arguments":{}}`。返回值中的 `result.output.path` 指向 `.local/mcp-artifacts/` 下的 PNG。它只渲染当前 GPUI 场景，不含系统窗口边框、原生对话框或其他窗口。后台桌面上的 Windows.Graphics.Capture 可能返回 0×0，不能据此认定系统取帧测试通过。
6. 向 `keyboard` 传入 `{"keystroke":"escape"}` 逐层返回。关闭窗口时，桥接有时会在回复前断开。遇到该提示，先用 `list_apps` 确认目标已消失，再检查父窗口。结束调试时关闭测试程序或断开 MCP 连接。修改代码后，关闭测试程序再调用 `list_apps` 会重新构建。

## 在 DeepSeek Harness 中使用

[配置型 bundle](dsh-bundle/) 在 DSH 的 `desktop` profile 中注册同名服务 `desktwill_gpui`，工具名形如 `mcp__desktwill_gpui__list_apps`。先构建供 DSH 使用的宿主：

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File .\mcp\build-dsh-host.ps1
```

构建脚本使用当前项目路径生成本地 `cordis.patch.yml`。移动项目后，加 `-Force` 可重新生成并覆盖本地配置。

bundle 通过 [编译宿主](TestDesktopHost.cs) 调用 `scripts/check-launch.ps1 -McpStdio`。宿主仍由 `TestDesktop.cs` 创建并校验专用桌面，再把 worker 和 `gpui-mcp` 放入该桌面。DSH 的 PowerShell 进程内直接创建桌面时，Windows 可能让链接 `user32` 的子进程以 `0xC0000142` 退出，因此这里使用编译宿主规避。修改 [TestDesktop.cs](../scripts/TestDesktop.cs) 或宿主后重新运行上面的构建命令。首次 `tools/call` 才会构建并启动测试程序；断开 MCP 连接时清理本次会话。

## 构建和桌面边界

- `scripts/check-launch.ps1 -McpStdio` 由客户端调用。`scripts/TestDesktop.cs` 先创建并校验专用 Win32 后台桌面。服务和应用显式绑定到该桌面，每个连接有独立的会话目录。应用在创建界面前再次校验桌面，并在安装桥接时检查窗口线程。隔离失败即停止。遵守 [AGENTS.md](../AGENTS.md)，不要直接运行测试程序。
- 测试使用主程序的界面源码和 `cfg(test)` 合成数据。桌面、滚动内容和麦克风输入均使用样例，图片复制和保存走测试回调，主题设置写入临时目录。服务只发现本次连接的 DeskTwill 窗口。断开连接时清理本次进程、端点和临时设置，保留显式生成的预览。
- [独立清单](Cargo.toml) 将 [gpui-mcp](https://github.com/themixednuts/gpui-mcp)、GPUI 和 D3D11 补丁固定到同一提交。服务端使用该提交的上游锁文件安装到 `.local/mcp-tools/`。测试程序使用 [自己的锁文件](Cargo.lock) 和 `.local/mcp-target/`。正式版继续使用根目录的清单和锁文件。
- 升级依赖时同步核对两个清单中的应用依赖。更新 MCP 时同时更新独立清单中的三个提交号及独立锁文件。仅 MCP 测试用的 D3D11 渲染器关闭了调试断言，以兼容后台桌面上拒绝调试工厂标志的 DXGI 环境。
