# DeskTwill 0.7.0 界面修复与回归

2026-12-29 · Windows x64 · [原始审计](unslop-audit.md) · [验证记录](verification.md)

在 27e3dcc 与已有本地改动上完成 4 项 P1、19 项 P2 和 13 项 P3。先在原有逻辑上复现四项 P1，再完成修复与回归。

延续原有双主题、两列工具入口、取景笔标志和薄荷色选区。截图展示合成场景。涉及输入、权限和保存的行为请同时查阅测试依据。

## 设计方向

- **产品**　让 Windows 用户截取、识别、标注、录制和复用屏幕内容。
- **气质**　利落、精确、克制。
- **场景**　短暂出现在工作中的桌面工具，中性面板给原始内容留空间。
- **视觉重点**　选区与像素，原图与校对文字，录制画面与音频状态。
- **标志细节**　保留取景笔标志，薄荷色边线标识采集范围。

## 九项检查

| 维度 | 改动 |
| --- | --- |
| 间距 | 统一导航与常用控件的尺寸和组距。 |
| 颜色 | 中性功能入口，保留有状态意义的颜色。 |
| 图标 | 独立插件统一图标与身份信息，归并操作图标尺寸。 |
| 文案 | 动作写清对象与结果，尤其是删除数量、录音与重试。 |
| 字体 | 中英文共用回退体系，编辑与输出使用同一排版。 |
| 布局 | 小工作区滚动，搜索显示回车目标，详情保留完整说明。 |
| 细节 | 保护输入、退出和重试，补足键盘路径与焦点对比。 |
| 视觉 | 降低截图入口背景强调，保留选区示意，刷新真实构建插图。 |
| 动效 | 开关位移在绘制时完成，保留原有临界阻尼。 |

## 修复清单

图片用于定位界面，行为依据见最后一列。编号与原审计一致。

### P1

| 编号 | 界面 | 已做调整 | 核对方式 |
| --- | --- | --- | --- |
| [01](../src/ui/overlay/live.rs) | [录屏](screenshots/restricted-live.png) | 把画面受限、取帧重试移至计时区。第二行始终显示麦克风或设备状态，长消息可悬停读全。 | 交叉测试 6 种画面与 4 种音频状态，后台模拟录制 |
| [02](../src/ui/launcher/editor.rs) | [插件](screenshots/plugin-tool.png) | 原文框 Ctrl+Enter 运行当前插件。重复按键和输入法组词期间不执行。主动离开仍清理临时内容。 | 按键分派单测、插件运行与切换测试 |
| [03](../src/ui/overlay/product.rs) | [文字识别](screenshots/ocr.png) | 以最近一次成功识别为基线。编辑后按 Esc、重选、关闭、重试均先确认。取消不重置选区和光标。撤销回原文可直接离开。 | 脏状态单测、四条退出路径与复制接收端 |
| [04](../src/annotation/text.rs) | [文本工具](screenshots/plugin-tool.png) | 保留制表符，规范化换行。粘贴和转便签不再把 Tab 写成四个空格。 | 缓冲区和 Wasm 回显用例 |

### P2

| 编号 | 界面 | 已做调整 | 核对方式 |
| --- | --- | --- | --- |
| [05](../src/ui/launcher/navigation.rs) | 插件 | 统一独立插件图标。同名侧栏保留名称，另列短 ID，冲突时按 ID 排序编号。市场、日志、工具标题和卸载确认提供 ID。 | 重名和排序单测、同名插件切换 |
| [06](../src/ui/mod.rs) | [主窗](screenshots/launcher-light.png) | 用主屏工作区及系统 DPI 限定首启大小，保留边距。小窗口可滚动查看原尺寸内容。 | 工作区坐标、任务栏偏移及 125%、200% 尺寸单测 |
| [07](../src/ui/theme.rs) | [焦点](screenshots/plugin-tool.png) | 主操作用前景色画 2 px 内框，浅深主题与主按钮底色对比约 6.20∶1 和 8.66∶1。侧栏选中态仍单独显示。 | 主题对比度单测、MCP 焦点与选中分离 |
| [08](../src/ui/overlay/input.rs) | [键盘](screenshots/video-review.png) | 结果页、回放及采集条使用局部 Tab 顺序。Shift+Tab 反向移动，聚焦按钮时 Enter 和空格只激活该按钮。 | MCP 长图焦点往返和合成结果页测试 |
| [09](../src/hotkey.rs) | [快捷键](screenshots/settings-keys.png) | 保留 Ctrl+Shift+Z 与 Ctrl+Y，设置页明确提示重做冲突。迁移旧配置时只修复冲突项。 | 快捷键保留、旧配置迁移单测和设置页回归 |
| [10](../src/annotation/text.rs) | [字符统计](screenshots/note-edit.png) | OCR 和便签均以扩展字素簇为单位。 | 组合音标和多码点字符单测 |
| [11](../src/annotation/text.rs) | [输入上限](screenshots/note-edit.png) | 用户编辑超出 16 KiB 时拒绝整次变更并提示，恢复输入法组词前的文字。过长的 OCR 结果提示缩小选区。 | 边界替换、输入法回滚、字节长度单测 |
| [12](../src/ui/launcher/market.rs) | [市场](screenshots/market.png) | 筛选项写明“已装独立插件”，页脚说明启用数量包括内置工具。首页入口改为“插件市场”。 | 市场筛选与离线启停 |
| [13](../src/ui/launcher/market.rs) | [更新说明](screenshots/market-available.png) | 为操作组和版本信息留出空间，限制说明行数，悬停可看完整说明和 ID。确认卸载时单独保留身份信息。 | 升级、卸载与日志页回归 |
| [14](../src/ui/launcher/settings.rs) | [历史记录](screenshots/limit-confirm.png) | 下调上限时，最终按钮显示要删除的记录数，沿用提交时对实际删除量的复核。 | 27 条降到 25 条、取消和确认 |
| [15](../src/ui/overlay/product.rs) | [文字识别](screenshots/ocr-ready.png) | 区分本次语言和下次识别模式，语言代码移入提示，提醒核对数字和标点。 | 9 组识别样例与结果页 |
| [16](../src/ui/overlay/live.rs) | [录音](screenshots/recording-panel.png) | 区分静音、恢复和本段停麦，说明之前的声音保留。“停止示键”说明本段内的作用范围。 | 模拟暂停、恢复、停麦和示键 |
| [17](../src/ui/overlay/recovery.rs) | [截图](screenshots/partial.png) | 按全区受限、部分斜纹和普通刷新失败分别提示调整范围、导出结果和原图保留。 | 受限窗口、实际导出像素及 F5 重试 |
| [18](../src/ui/theme.rs) | [禁用态](screenshots/plugin-tool.png) | 共用按钮按可用状态决定能否 Tab 聚焦，补充“当前不可用”描述。无结果不绑定复制，市场忙碌时再次检查动作。 | 控件状态复核、市场命令测试 |
| [19](../src/ui/launcher/navigation.rs) | [搜索](screenshots/home-search.png) | 输入框右侧显示回车会打开的实际目标，翻页保持首项语义。长目标可悬停查看。 | 空结果、分页和搜索回车 |
| [20](../src/ui/launcher/navigation.rs) | [便签](screenshots/launcher-light.png) | 首页和回车目标使用“新建便签”，侧栏仍进入便签列表。旧名称和 ID 继续可搜索。 | 入口名称和搜索单测、MCP 搜索 |
| [21](../src/ui/launcher/library.rs) | [剪贴板](screenshots/history.png) | 关闭时统一写“记录已关闭”，不暗示已经采集过。插件启用和记录授权独立。 | 首次选择、暂停、撤销授权回归 |
| [22](../src/ui/launcher/tool.rs) | [文字排版](screenshots/plugin-tool.png) | 插件原文与结果共用 GPUI 字形排版、15 px 字号和 24 px 行高，保留中文回退及字素边界。 | 同文对照与四档局部缩放样例 |
| [23](../docs/guide.md) | [文档插图](screenshots/launcher-light.png) | 按当前构建更新指南和说明引用图。按本轮生成时间、图像解码及逐文件哈希核对。 | 文档链接和 PNG 校验 |

### P3

| 编号 | 界面 | 已做调整 | 核对方式 |
| --- | --- | --- | --- |
| [24](../src/ui/launcher/navigation.rs) | [首页](screenshots/launcher-dark.png) | 少量工具时顶部间距为 24 px，搜索和长列表为 16 px。管理入口降低强调度。 | 浅深主题与长列表 |
| [25](../src/ui/launcher.rs) | [导航](screenshots/settings.png) | 72 px 侧栏统一 60 px 行高、4 px 图文距，二级导航为 36 px 行高和 4 px 间距。 | MCP 相邻命中区、焦点和悬停边界 |
| [26](../src/ui/launcher.rs) | [间距](screenshots/settings-sidebar.png) | 抽取 24 px 内容边距与 32、36 px 控件高度。搜索框 44 px，组距 16 px。 | 设置、插件、市场与便签样例 |
| [27](../src/ui/launcher/plugins.rs) | [语义色](screenshots/note-edit.png) | 功能图标使用中性色。警告、录制、记录与错误各自表达实际状态。 | 浅深主题及便签页 |
| [28](../src/ui/overlay/toolbar.rs) | [图标](screenshots/selection.png) | 统一 18 px 标注操作图标，带文字的小图标用 16 px，侧栏和主要入口分别用 20、24 px。 | 标注工具和侧栏样例 |
| [29](../src/ui/launcher/prompts.rs) | [首次引导](screenshots/welcome.png) | 标题改为“启动与剪贴板设置”，说明之后可修改。保留稍后设置、默认关闭及敏感内容提示。 | 未自动授权测试与首次引导样例 |
| [30](../src/ui/launcher.rs) | [字体](screenshots/note-edit.png) | 页标题统一 20 px，元数据 12 px，主要标题用半粗体。 | 市场、设置、便签和首页 |
| [31](../src/ui/launcher.rs) | [键帽](screenshots/shortcuts.png) | 宽区逐键显示，窄区用紧凑组合，辅助名称统一 Control。快捷键可跟随用户设置和系统回退。 | 速查表和设置按键改写 |
| [32](../src/ui/theme.rs) | [细节](screenshots/capture.png) | 收敛小键帽、按钮、卡片和对话框圆角。去掉按钮悬停阴影，深色主题用表面明度反馈。 | 浅深主题与确认操作 |
| [33](../src/ui/launcher.rs) | [截图入口](screenshots/capture.png) | 保留完整点击区域与原有选框示意图，改为中性底，去掉重复大图标，保留取景笔标志。 | 点击、回车、取景及快捷键 |
| [34](../src/ui/overlay/live/long.rs) | 长图 | 区分上限、取消保存和复制失败。失败时使用警告色，显示“长图已保留，可重试”和“重新复制”。 | 取消保存、模拟占用、重试成功 |
| [35](../src/ui/launcher/prompts.rs) | [动效](screenshots/settings.png) | 保留原有临界阻尼的开关反馈，在固定轨道上绘制滑块。动画值只改变绘制坐标，不再逐帧修改布局属性。 | 设置页切换和绘制路径复核，未做帧率基准 |
| [36](../docs/verification.md) | [文档](screenshots/settings-keys.png) | 注明 Alt+← 的设置页范围，区分附加字距和光标预留，分开记录常规、后台、左上角色卡和联网结果。 | 文档、源码和测试日志交叉检查 |

## 回归结果

- **复现**　4 个新用例在修复前均失败，原有 110 项通过。修复后首轮常规测试 114 项通过。
- **完整回归**　最终 build.ps1 -Previews 通过格式、两组严格 Clippy、120 项常规、13 项后台扩展和 1 项左上角自绘色卡，合计 134 项。未报 SKIPPED，不重复计算 ignored 和 filtered。
- **独立验证**　插件构建、线上插件升级与离线重开、左上角及后台成品启动、MCP 控件交互均通过。联网用例单列。
- **媒体**　合成场景覆盖录音状态、长图重试、四种 OCR 放弃路径、录屏回放与标注。音轨为模拟静音。
- **文档**　本轮生成 72 张 PNG，原指南与验证页引用的 53 张图全部与预览逐文件核对。
- **范围**　未对用户真实麦克风、登录项、托盘交互、在线安装更新和读屏器进行实机验收。高缩放使用工作区单测和局部模拟。未进行逐帧性能基准。

本轮构建 SHA-256 为 `A1D505F40E68941E00A2AEC112F22E7BB6D87FE6DFD95EE77331FBE1BED2F10C`。测试与复现日志保存在本地 `.local/repair/`。

---

审计方法采用 Damir Sokolovsky（@heydamir）的 [unslop](https://github.com/heydamir/unslop/tree/main/skills/unslop)，依 [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) 授权。针对中文 Windows 桌面应用调整了网页侧栏、字号和首屏建议。
