# 开发 DeskTwill 插件

[本地插件市场](guide.md#插件市场) · [插件注册表](../src/ui/launcher/plugins.rs) · [工具架构与容量规划](tool-architecture.md)

插件是项目内可独立开发、由用户按需启用的 Rust 功能模块。主程序静态链接所有插件，发布时只交付 `DeskTwill.exe`。市场、首页搜索、侧栏、快捷键和设置共用同一份注册表。用户在市场中通过开关独立控制每个插件。

## 新增功能

先判断用户是否需要单独关闭整个功能。需要时新增插件。只服务于一个已有工具的选项可以放进该插件的设置页。短小的功能可直接写在插件模块中，复杂的计算和系统服务单独放在业务模块，便于脱离界面测试。

1. 在 [plugins/](../src/ui/launcher/plugins/) 新建模块，参照[便签](../src/ui/launcher/plugins/notes.rs)声明静态 `Plugin`。需要授权或后台监听时参考[剪贴板](../src/ui/launcher/plugins/clipboard.rs)，全局快捷键参考[截图](../src/ui/launcher/plugins/capture.rs)。
2. 在 [launcher.rs](../src/ui/launcher.rs) 为插件增加一个 `Section`。在插件自己的模块中通过 `render` 提供页面，复用 `app.plugin_frame(plugin, actions, cx)`。普通工具会自动接入导航，返回按钮回到进入时的页面。主页卡片可通过 `home_label` 和 `shortcut` 指向常用操作。侧栏和市场的「打开」进入插件主页。
3. 在 [plugins.rs](../src/ui/launcher/plugins.rs) 声明模块，将插件引用加入 `CATALOG`。使用唯一、稳定的 `id`，显示名称和页面也应唯一。将 `enabled_by_default` 设为 `false`，让用户按需启用。`defaults()` 只决定全新配置的开关初值。已有配置中缺少的插件默认关闭。
4. 用 `pages` 声明插件设置页，`keys` 指定快捷键槽位范围。没有对应设置或按键时分别使用 `&[]` 和 `0..0`。新增页面在 [settings.rs](../src/ui/launcher/settings.rs) 实现内容，新增按键在 [hotkey.rs](../src/hotkey.rs) 和偏好结构中登记。快捷键和按钮共用可用条件。系统托盘、全局快捷键等入口也必须检查启用状态。
5. 使用三段式 `version`，有用户可见变化时填写 `Change` 的发布日期和说明。首页按插件 ID 和版本显示未读动态。本机按插件 ID 和版本保存更新说明，停用后仍可查看。跨版本升级不会联网补齐跳过的版本。

没有独立设置或快捷键的工具，只需增加 `Section` 枚举项、声明并注册模块、实现工具自己的页面。下面是最小页面示例，假设已增加 `Section::Example`。`Plugin` 的其他字段可以对照[实际定义](../src/ui/launcher/plugins.rs)。

```rust
use super::*;

pub(super) static EXAMPLE: Plugin = Plugin {
    id: "example",
    version: "1.0.0",
    title: "示例",
    description: "演示本地插件页面。",
    change: None,
    icon: Icon::Grid,
    section: Section::Example,
    enabled_by_default: false,
    render: |app, plugin, _, cx| {
        app.plugin_frame(plugin, div(), cx).child("示例内容")
    },
    home_label: None,
    pages: &[],
    keys: 0..0,
    shortcut: None,
    consent: None,
    load: |_, _| Ok(()),
};
```

在 `plugins.rs` 中声明 `mod example;`，并将 `&example::EXAMPLE` 追加到 `CATALOG`。接入后检查首页、市场、侧栏和全部停用的情况。不要为示例单独添加下载器、构建脚本或动态库。

## 生命周期和授权

| 插件开关 | 市场行为 | 运行行为 |
| --- | --- | --- |
| 关闭 | 可查看日志、启用 | 停止服务和快捷键，保留用户数据和偏好 |
| 开启 | 可查看日志、打开或停用 | 按授权提供功能 |

`plugins::active` 只返回已启用的注册项。隐藏侧栏只是排列偏好。启动时由 `plugins::load` 恢复服务，运行中经 `Launcher::set_plugin_enabled` 切换状态。停用时应停止监听，取消后台任务或丢弃过期回包。涉及系统快捷键和托盘时参照 [apply_options](../src/ui/launcher/prompts.rs)。清空用户内容必须单独确认。

敏感操作用 `Consent` 声明带版本的权限范围、用途、读取当前授权的方法和保存回调。`reviewed` 只表示用户已作出选择。启动服务还要核对实际授权。扩大权限时更换范围版本并再次询问。剪贴板停用时关闭记录，重新启用后仍需用户主动开启。

## Windows 文件打开入口

[图片工具](../src/ui/launcher/plugins/viewer.rs)把系统关联和解码分开处理。未来为播放器等工具增加入口时，在 [associations.rs](../src/ui/associations.rs) 中声明独立的 `Handler`，分配专用 ProgID、参数开关和扩展名列表。只把稳定支持的类型放入 `extensions`，需要额外解码器的可选格式放入 `optional`。文件选择框可显示两组格式。系统登记包含稳定支持的格式和本机解码器报告支持的可选格式。再次配置时清除本插件已失去解码支持的可选候选项，保留其他处理器及用户选择。多个处理器共享当前用户的 DeskTwill 应用信息和能力表。

目前启动和单实例转发只处理图片。新工具还需在[启动入口](../src/ui/mod.rs)、[实例转发](../src/ui/desktop.rs)和主窗口分发中添加对应类型并校验路径。用带中文与空格的文件名分别验证首启、已在运行和停用三种状态。停用后收到请求只显示启用提示。用户主动选择系统关联后才登记候选，再打开 [Windows 默认应用设置](https://learn.microsoft.com/en-us/windows/apps/develop/launch/launch-default-apps-settings)由用户确认。系统关联可能继续指向停用的工具，不能借此重新启用插件。

## 验收和发布

- 运行 `./build.ps1 -Check` 检查注册信息、快捷键、设置、全部停用的情况和状态持久化。为新模块补充业务测试。
- 运行 `./scripts/check-launch.ps1 -Mcp` 验证入口、禁用后的快捷键和市场开关。需要更新界面示例时使用 `./build.ps1 -Previews`，遵循[项目测试规则](../AGENTS.md)。
- 修改性能关键路径前后运行 `./build.ps1 -Benchmark`，并补充对应功能的最坏输入测试。发布前核对工具链，随[主程序版本](../README.md#版本更新)一起发布。
