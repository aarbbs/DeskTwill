# DeskTwill 0.7.0 界面与交互审计

> 这是修改前的审计快照，行号、风险说明和验证数量对应当时的工作区。后续改动见[36 项修复与回归](unslop-fixes.md)。

2026-12-29 · Windows x64 · Rust / GPUI · 工作区 `27e3dcc` 及未提交修改

建议在现有设计上做局部打磨，保留双主题、取景笔标志、两列插件入口和原生选区。优先让用户随时看清录音状态，并保护刚输入、校对或粘贴的文字。

以 27e3dcc 为基线，包含审计开始时工作区未提交的修改。按 unslop 的九项检查及中文排版规则审阅 Rust / GPUI，覆盖桌面界面、交互、输出、文档和测试证据。本次仅审计，没有修改产品实现。

**36 项发现与建议**　**P1** 4 项　·　**P2** 19 项　·　**P3** 13 项

P1 优先复核可能造成内容损失或录音误判的路径。P2 影响理解、可达性和操作准确性。P3 适合随组件维护一起打磨。编号表示定位顺序。截图指示控件位置，源码推演与尺寸推算均待专门测试。

## 优先核验的四条路径

| 编号 | 使用情境 | 建议的用户可见结果 |
| --- | --- | --- |
| 01 | 已授权录音，画面突然受限 | 仍能分别看清画面和麦克风的状态 |
| 02 | 在独立插件原文框按 Ctrl+Enter | 留在插件内，原文仍在 |
| 03 | 改过 OCR 结果后按 Esc、重选或关闭 | 能取消离开，继续校对 |
| 04 | 同时输入含制表符和含四个空格的两行 | 两行保持可区分 |

## 五项设计方向

- **产品**　让 Windows 用户随手截取、标注、识别和复用屏幕内容，也能用便签、剪贴板和插件整理文字。
- **气质**　利落、精确、克制。
- **场景**　用户在别的应用上工作，DeskTwill 短暂出现。中性工具面板给原始像素、文字与实时状态留空间。
- **视觉重点**　截图时看清选区与放大镜中心像素，识别或回放时直接对照原图和结果。
- **标志细节**　沿用薄荷色选框与四角控制点，只在表达真实范围或取景示意时出现。

## 九项检查

| 维度 | 判断与重点 | 编号 |
| --- | --- | --- |
| 间距 | 保留 72 px 主栏和 12 px 卡间距。先统一同类按钮、导航行高与组距，不强改像素工具和命中补偿。 | 25、26 |
| 颜色 | 双主题常用按钮文字对比充足。优先修正实心按钮焦点色，区分装饰色、语义色及输出画笔色。 | 07、27 |
| 图标 | 沿用自绘线图。重点统一独立插件身份、操作图标尺寸和可读名称。 | 05、28 |
| 文案 | 先说操作对象和结果。下调历史上限时明确要删除的条数，分别说明录音和画面状态，区分开启插件与允许记录。 | 11、12、14、15、16、17、20、21、29、34、36 |
| 字体 | 保留中文字体回退和 15/24 正文。先在原文与结果对照页验证字距，统一字符计数。 | 10、22、30 |
| 布局 | 首要约束是固定桌面窗口与高缩放。短列表要明确入口，长列表要让键盘操作目标可见。 | 06、13、19、24 |
| 细节 | 保护未带走的编辑结果，统一禁用、焦点、确认、键帽和剪贴板输入语义。 | 01、02、03、04、08、09、18、31、32 |
| 视觉 | 真实选区、色值和录制样例已能表达产品用途。减少截图入口的重复图形，更新版本不一致的文档图。 | 23、33 |
| 动效 | 光标、点击环、按键演示均有用途。应先测量开关动画的布局开销，目前没有证据表明动画卡顿。 | 35 |

主窗是紧凑型桌面工具，垂直图标栏无需扩为网页仪表盘的宽侧栏。首页两列工具有同等启动用途。浅色与深色主题中都没有发现大面积炫光、渐变文字、装饰表情、无来源背书、无目的循环或虚构图表。测试场景里的海岸图、英文装饰字和标注色属于样例内容。图表、营销落地页、移动断点和从右至左排版未作为本次判分项。

## 颜色和尺寸依据

| 比较项 | 浅色 | 深色 | 角色 |
| --- | --- | --- | --- |
| 主按钮文字 | 6.20∶1 | 8.66∶1 | `primary.fg / primary.fill` |
| 面板正文 | 17.02∶1 | 13.96∶1 | `text / panel` |
| 面板辅助文字 | 5.97∶1 | 8.13∶1 | `muted / panel` |
| 侧栏辅助文字 | 5.28∶1 | 8.94∶1 | `muted / rail` |
| 焦点线与主按钮底色 | 1.11∶1 | 1.03∶1 | `accent / primary.fill` |
| 禁用按钮文字 | 3.15∶1 | 3.77∶1 | `disabled.fg / disabled.fill` |

按 src/ui/theme.rs 的常态色值转线性 sRGB，取 (较亮亮度 + 0.05) / (较暗亮度 + 0.05)。普通文字参考 unslop 的 4.5∶1。焦点环单独评估变化可见性，禁用文字仅作参考。这些数值不含抗锯齿、悬停和背景混合。

- 浅色焦点线与底色为 `#4946CE` 和 `#514BDC`，深色为 `#ADAFFF` 和 `#AFB2FF`。现有 [主题文字测试](../src/ui/theme.rs#L324) 检查了文字色与按钮状态，本次另验了焦点变化。
- 第二轮浅色首页按左闭右开裁取内容区 (72, 60) 到 (880, 580)。最后 302 行全部等于底色。面积统计用于定位信息分布，留白本身不算错误。
- 静态扫描 `src/ui` 中固定的 `.text_size(px(N.))`、`.gap(px(N.))` 和 `.rounded(px(N.))`，排除 smoke、sample、proof、desktop、updates 文件和末尾测试模块，分别出现 13、16、15 种取值。动态尺寸及常量未计入。不同字号是整个界面系列的统计。

## 页面覆盖

| 场景 | 已核对的内容 |
| --- | --- |
| 主窗 | 首次引导、关闭选择、浅深色首页、搜索、空结果、零至多插件、同名项、侧栏排序和恢复 |
| 设置 | 常规、快捷键、截图与录屏、内容与隐私、侧栏、更新与关于、降低上限确认 |
| 插件 | 本地目录、筛选、升级、首次安装与历史、禁用、卸载、运行与复制 |
| 资料 | 便签编辑和置顶、50 条滚动、历史暂停、图文预览、选段复制与转便签 |
| 截图 | 截图入口、速查、选区、放大镜、工具条、马赛克模式、遮挡、重试、导出 |
| 实时与结果 | 长图采集与重试、录制准备与效果、暂停与停麦、受限提示、回放和保存、OCR 核对与编辑 |
| 说明与验证 | 文档插图、快捷键与字距说明、四档缩放样例、窗口测试和 GPUI 控件树 |

以下各项均为审计建议。验证步骤是后续验收条件，不表示已实施或逐项实测。示例文件名指本轮 `.local/previews/` 的合成帧，复跑会刷新该目录。

## P1　先复核录音和文字保留（4 项）

| 编号 | 页面 | 发现 | 依据 |
| --- | --- | --- | --- |
| 01 | 录屏 | [画面受限提示会覆盖麦克风状态](#issue-01) | 图像与源码 |
| 02 | 插件 | [Ctrl+Enter 可能让插件退出并清空临时内容](#issue-02) | 源码推演 |
| 03 | 文字识别 | [退出识别页可能丢失校对后的文字](#issue-03) | 源码推演 |
| 04 | 文本工具 | [文本插件处理前，制表符已被展开为四个空格](#issue-04) | 源码推演 |

<a id="issue-01"></a>

### 01　画面受限提示会覆盖麦克风状态

录屏 · 细节 · 图像与源码 · `restricted-live.png`

受限样例把“P2 · 全区受限，未录入”放在麦克风图标旁。麦克风线程独立工作，画面异常可以覆盖“正在录音”或设备错误。图中的 P2 是采集状态码。截图证明了状态位复用，未对真实麦克风采样。

- **建议**　状态条分别保留“画面受限”和“正在录音／已静音／已关闭”。设备故障用文字直说。把诊断码移入详情，避免“未录入”被理解为音画都停了。
- **验收**　在 416×92 控制条用模拟音源交叉测试正常、受限、恢复和静音、录音、设备断开。每次都能读到两路状态，且停止键不移位。
- **定位**　[src/ui/overlay/live.rs:300-364](../src/ui/overlay/live.rs#L300-L364) · [src/ui/overlay/live.rs:574-618](../src/ui/overlay/live.rs#L574-L618) · [src/mic.rs:63-65](../src/mic.rs#L63-L65) · [src/mic.rs:276-294](../src/mic.rs#L276-L294) · [src/capture.rs:455-459](../src/capture.rs#L455-L459)

<a id="issue-02"></a>

### 02　Ctrl+Enter 可能让插件退出并清空临时内容

插件 · 细节 · 源码推演 · `plugin-tool.png`

独立文本插件页的原文框有焦点，输入完成后按 Ctrl+Enter。通用编辑器把这个组合交给 Back，离开 Tool 会重置整份输入和结果。页面只给“运行”按钮，用户看不到这条退出路径。

- **建议**　只在便签里把 Ctrl+Enter 绑定为完成。独立插件里把它绑定到现有运行操作并显示键帽，或先忽略该组合。保留显式返回时的清理策略。
- **验收**　输入两行后按组合键，仍停留在同一插件且原文完整。再次运行、主动返回、切到另一插件分别验证结果和清理边界。输入法组词时不执行。
- **定位**　[src/ui/launcher/editor.rs:104-149](../src/ui/launcher/editor.rs#L104-L149) · [src/ui/launcher/library.rs:419-432](../src/ui/launcher/library.rs#L419-L432) · [src/ui/launcher/library.rs:537-563](../src/ui/launcher/library.rs#L537-L563) · [src/ui/launcher/library.rs:789-794](../src/ui/launcher/library.rs#L789-L794) · [src/ui/launcher/tool.rs:198-211](../src/ui/launcher/tool.rs#L198-L211)

<a id="issue-03"></a>

### 03　退出识别页可能丢失校对后的文字

文字识别 · 细节 · 源码推演 · `ocr.png`

退出放大视图和输入法组词另有处理。普通编辑状态中，Esc、重选和关闭都能离开结果页。现有二次确认只保护录屏，重选还会重置选区。结果行“Ctrl + Z 撤销修改”在离开后也无法帮助恢复。

- **建议**　用最后一次识别结果作比较基线，仅在人工修改尚未带走时提供“继续编辑／放弃修改”。先确认再重置选区。原样浏览、退出放大图和已复制完成的流程保持轻量。
- **验收**　分别编辑后 Esc、重选、点关闭。取消时文字、选区和光标仍在，明确放弃后才离开。未改内容直接退出。
- **定位**　[src/ui/overlay/input.rs:83-101](../src/ui/overlay/input.rs#L83-L101) · [src/ui/overlay/input.rs:186-211](../src/ui/overlay/input.rs#L186-L211) · [src/ui/overlay/product.rs:112-149](../src/ui/overlay/product.rs#L112-L149) · [src/ui/overlay/product.rs:441-457](../src/ui/overlay/product.rs#L441-L457)

<a id="issue-04"></a>

### 04　文本插件处理前，制表符已被展开为四个空格

文本工具 · 细节 · 源码推演 · `plugin-tool.png`

共享编辑缓冲区和 Ctrl+V 路径都会展开 Tab。两行分别为 A⟨Tab⟩B 和 A⟨四空格⟩B 时，插件收到的两行已经相同，无法区分两行。转便签也做了同类转换。只读历史预览保留原文。

- **建议**　为原文处理保留制表符，显示宽度由排版层负责。若便签继续展开，应在转换前说清。换行归一化单独定义，不改写历史源记录。
- **验收**　用上述两行、表格数据、纯空格行和末尾换行跑合成输入。插件收到两种行，单行 A⟨Tab⟩B 的 UTF-8 长度为 3，复制结果可回读。
- **定位**　[src/ui/text_field.rs:260-275](../src/ui/text_field.rs#L260-L275) · [src/annotation/text.rs:119-125](../src/annotation/text.rs#L119-L125) · [src/ui/launcher/tool.rs:62-81](../src/ui/launcher/tool.rs#L62-L81) · [src/ui/launcher/library.rs:656-669](../src/ui/launcher/library.rs#L656-L669)

## P2　操作准确性、可达性与反馈（19 项）

| 编号 | 页面 | 发现 | 依据 |
| --- | --- | --- | --- |
| 05 | 插件 | [同名插件在侧栏和卸载确认里难以区分](#issue-05) | 图像与源码 |
| 06 | 全局 | [高缩放下主窗口可能超出工作区](#issue-06) | 尺寸推算 |
| 07 | 全局 | [实心主按钮的键盘焦点几乎融入底色](#issue-07) | 数值复算 |
| 08 | 全局 | [结果页和采集条缺少完整的键盘路径](#issue-08) | 源码推演 |
| 09 | 设置 | [可把编辑器的重做键分配给其他命令](#issue-09) | 源码推演 |
| 10 | 文本工具 | [便签与 OCR 的字符计数需要覆盖组合字符](#issue-10) | 源码推演 |
| 11 | 文本工具 | [达到 16 KiB 后，继续输入缺少明确结果](#issue-11) | 源码推演 |
| 12 | 插件 | [“已安装 0”和“已启用 2”统计口径不同](#issue-12) | 图像与源码 |
| 13 | 插件 | [更新行的五个操作挤占版本说明](#issue-13) | 尺寸推算 |
| 14 | 设置 | [删除历史时，最终按钮仍写“确认调整”](#issue-14) | 图像与源码 |
| 15 | 文字识别 | [识别页把引擎代码放在首位，校对提示偏弱](#issue-15) | 图像与测试 |
| 16 | 录屏 | [“静音”和“停用”挨在一起，后果不同](#issue-16) | 图像与源码 |
| 17 | 截图 | [截图受限和普通取帧失败给出相近建议](#issue-17) | 图像与源码 |
| 18 | 全局 | [禁用外观与可操作状态分开维护](#issue-18) | 源码推演 |
| 19 | 首页 | [页面滚动后，“打开首项”仍指向列表开头](#issue-19) | 图像与源码 |
| 20 | 首页 | [“便签”卡片和侧栏同名，动作不同](#issue-20) | 图像与源码 |
| 21 | 首页 | [首次未授权也显示“记录已暂停”](#issue-21) | 图像与源码 |
| 22 | 文本工具 | [同一段文字在输入框和输出框的密度不同](#issue-22) | 图像与源码 |
| 23 | 文档 | [指南里的主窗侧栏已经落后于本轮构建](#issue-23) | 像素比对 |

<a id="issue-05"></a>

### 05　同名插件在侧栏和卸载确认里难以区分

插件 · 图标 · 图像与源码 · `home-overflow.png`

压力样例的两个同名工具在侧栏都显示 T，悬停才有 ID。首页有 ID，市场改用四格图标，卡片、确认卸载、工具标题均不显式列 ID。操作按 ID 分发，视觉和朗读名称却可能相同。

- **建议**　首页、市场、侧栏、日志统一独立插件图标。重名时显示可区分的短 ID，详情和确认操作给出完整 ID，并纳入控件名称。保留已有内部 ID。
- **验收**　安装同名、同版本、不同 ID 的两份样例。只看文字或只读控件名称，都能准确打开、更新或卸载目标项。
- **定位**　[src/ui/launcher/navigation.rs:14-21](../src/ui/launcher/navigation.rs#L14-L21) · [src/ui/launcher/navigation.rs:352-355](../src/ui/launcher/navigation.rs#L352-L355) · [src/ui/launcher.rs:869-890](../src/ui/launcher.rs#L869-L890) · [src/ui/launcher/market.rs:591-621](../src/ui/launcher/market.rs#L591-L621) · [src/ui/launcher/market.rs:697-730](../src/ui/launcher/market.rs#L697-L730) · [src/ui/launcher/tool.rs:149-162](../src/ui/launcher/tool.rs#L149-L162)

<a id="issue-06"></a>

### 06　高缩放下主窗口可能超出工作区

全局 · 布局 · 尺寸推算 · `launcher-light.png`

主窗固定 880×580 逻辑像素且不可调整。按 200% 换算需 1760×1160 物理像素，高于 1920×1080 屏幕整高 80 px。现有 DPI 样例只检验局部排版。此处未实测 Windows 或 GPUI 的最终限幅。

- **建议**　按当前显示器工作区限制初始尺寸，保留主操作和退出入口，内容区可滚动。先验证实际窗口边界，再决定是否需要紧凑布局。
- **验收**　离屏模拟 1366×768 的 125%、1920×1080 的 200% 及侧边任务栏。首启确认、设置底部、关闭和焦点项均可见可达。
- **定位**　[src/ui/mod.rs:120-121](../src/ui/mod.rs#L120-L121) · [src/ui/mod.rs:149-160](../src/ui/mod.rs#L149-L160) · [src/ui/overlay/proof.rs:151-179](../src/ui/overlay/proof.rs#L151-L179)

<a id="issue-07"></a>

### 07　实心主按钮的键盘焦点几乎融入底色

全局 · 颜色 · 数值复算 · `plugin-tool.png`

“运行”“启用”“完成”等用 accent 绘制 2 px 焦点边框。浅色和深色下，它与主按钮填色的对比分别约 1.11∶1 和 1.03∶1。相对外侧面板仍清楚，主要问题是获得焦点前后的变化太小。图示为控件位置，未模拟焦点。

- **建议**　用 2 px 外环和 2 px 面板色间隔，或用 primary.fg 画内环。预留边框空间，避免键盘移动时文本偏移。普通卡片可继续用 accent。
- **验收**　浅深两套主题逐项 Tab 和 Shift+Tab。建议变化区域与原像素至少 3∶1，焦点、选中、按下三种状态可分别识别。
- **定位**　[src/ui/theme.rs:200-255](../src/ui/theme.rs#L200-L255) · [src/ui/launcher/tool.rs:106-118](../src/ui/launcher/tool.rs#L106-L118) · [src/ui/launcher/market.rs:592-608](../src/ui/launcher/market.rs#L592-L608) · [src/ui/launcher/library.rs:928-944](../src/ui/launcher/library.rs#L928-L944) · [src/ui/launcher/library.rs:1369](../src/ui/launcher/library.rs#L1369)

<a id="issue-08"></a>

### 08　结果页和采集条缺少完整的键盘路径

全局 · 细节 · 源码推演 · `ocr-ready.png`

主窗口有明确的 Tab 次序，录制准备区也处理 Tab。OCR 结果页把按键转给文字框，回放页处理播放与保存，采集条单独处理 Esc 和长图 Enter。未找到与主窗等价的焦点遍历，重试、重选和静音等操作尤其需要核实。

- **建议**　为已获焦点的窗口增加局部焦点组、可见焦点环及 Enter／空格激活。保留编辑器、选区 Tab 及按键台各自语义，采集条不主动抢焦点。
- **验收**　在隔离环境只用键盘走完语言切换、重试、复制、暂停、静音、回放和保存。反向 Tab 可返回。读屏器另验。
- **定位**　[src/ui/overlay/input.rs:146-180](../src/ui/overlay/input.rs#L146-L180) · [src/ui/overlay/input.rs:186-211](../src/ui/overlay/input.rs#L186-L211) · [src/ui/overlay/product.rs:258-269](../src/ui/overlay/product.rs#L258-L269) · [src/ui/overlay/live.rs:176-184](../src/ui/overlay/live.rs#L176-L184) · [src/ui/overlay/review.rs:57-77](../src/ui/overlay/review.rs#L57-L77)

<a id="issue-09"></a>

### 09　可把编辑器的重做键分配给其他命令

设置 · 细节 · 源码推演 · `settings-keys.png`

快捷键校验排除了 Ctrl+Y 和 Ctrl+Z，仍接受 Ctrl+Shift+Z。主窗先分派已配置命令，随后才处理编辑器的重做。若给新建便签分配该组合，在工具里重做就可能离开原页面。

- **建议**　把编辑器全部保留组合纳入冲突校验，说明“已用于重做”。保留现有 Ctrl+Y 兼容键和选区内的切换键。
- **验收**　在设置尝试绑定 Ctrl+Shift+Z，旧值应保留。验证撤销、两种重做、输入法组词、全局键冲突和自定义键帽同步。
- **定位**　[src/hotkey.rs:41-59](../src/hotkey.rs#L41-L59) · [src/ui/launcher/settings.rs:310-326](../src/ui/launcher/settings.rs#L310-L326) · [src/ui/launcher.rs:1013-1040](../src/ui/launcher.rs#L1013-L1040) · [src/ui/text_field.rs:244-246](../src/ui/text_field.rs#L244-L246)

<a id="issue-10"></a>

### 10　便签与 OCR 的字符计数需要覆盖组合字符

编辑器 · 字体 · 源码推演

便签和 OCR 使用 Rust chars 计 Unicode 标量。字母 e 后接组合重音 U+0301 会被计为 2，用户只看到一个字符。

- **建议**　复用按字素簇计数的函数。另列 UTF-8 字节数和 16 KiB 限额，避免用字符数推断剩余字节。
- **验收**　把组合重音、扩展汉字、复合表情和末尾换行送进两处。同一文本的字符数一致，字节数仍以实际缓冲区为准。
- **定位**　[src/ui/launcher/editor.rs:241-244](../src/ui/launcher/editor.rs#L241-L244) · [src/ui/overlay/product.rs:383-398](../src/ui/overlay/product.rs#L383-L398)

<a id="issue-11"></a>

### 11　达到 16 KiB 后，继续输入缺少明确结果

文本工具 · 文案 · 源码推演 · `note-edit.png`

粘贴超限会提示。常规输入与输入法替换走另一条路径，会按剩余字节截断到 UTF-8 边界。便签只显示“已接近 16 KiB 上限”，插件页也缺少本次输入被拒绝的反馈。

- **建议**　统一返回写入结果。整次无法容纳时保留原文和选区，明确提示“已达 16 KiB，本次未插入”。不要在组合字符中间截断。
- **验收**　以 16,382 个 ASCII 字节为底稿，单次提交一个三字节汉字，再测替换选段、IME 和撤销。结果可见且不同输入路径一致。
- **定位**　[src/annotation/text.rs:108-138](../src/annotation/text.rs#L108-L138) · [src/ui/launcher/editor.rs:196-209](../src/ui/launcher/editor.rs#L196-L209) · [src/ui/launcher/editor.rs:303-326](../src/ui/launcher/editor.rs#L303-L326) · [src/ui/text_field.rs:260-275](../src/ui/text_field.rs#L260-L275)

<a id="issue-12"></a>

### 12　“已安装 0”和“已启用 2”统计口径不同

插件 · 文案 · 图像与源码 · `market.png`

“已安装”只算独立插件，“已启用”包括内置项。这使首次启动像是统计错误。首页“管理插件”调用默认市场入口，实际落在“全部”。

- **建议**　将筛选改为“已装独立插件”，并让首页“管理插件”落到与文案相符的筛选。如果要管理全部工具，入口可直接写“插件市场”。
- **验收**　仅内置、加一个独立插件、停用后重开三种状态，数量含义明确，首页点击后的筛选与指南一致。
- **定位**　[src/ui/launcher/market.rs:53-61](../src/ui/launcher/market.rs#L53-L61) · [src/ui/launcher/market.rs:175-181](../src/ui/launcher/market.rs#L175-L181) · [src/ui/launcher/market.rs:407-425](../src/ui/launcher/market.rs#L407-L425) · [src/ui/launcher/navigation.rs:514-525](../src/ui/launcher/navigation.rs#L514-L525) · [docs/guide.md:32](../docs/guide.md#L32)

<a id="issue-13"></a>

### 13　更新行的五个操作挤占版本说明

插件 · 布局 · 尺寸推算 · `market-available.png`

示例每行同时放更新日志、更新、打开、停用、卸载。列表有四项及以上时，行高从 98 px 降至 77 px。名称最多 24 字，说明或更新记录最多 80 字，正文被硬裁至 40 px。长文本可能无省略提示，样例短文未发生裁切。

- **建议**　首行保留“更新”和“打开”。管理动作收进有明确名称的菜单，日志链接保持可见。为两行摘要加省略号和键盘可读的完整内容。
- **验收**　用 24 个汉字的名称、80 字更新说明和多位版本号，在三项与四项之间切换。关键动作不换行，不遮名称，能读完整说明。
- **定位**　[src/ui/launcher/market.rs:431-447](../src/ui/launcher/market.rs#L431-L447) · [src/ui/launcher/market.rs:623-667](../src/ui/launcher/market.rs#L623-L667) · [src/ui/launcher/market.rs:689-694](../src/ui/launcher/market.rs#L689-L694) · [src/ui/launcher/market.rs:762-770](../src/ui/launcher/market.rs#L762-L770) · [src/ui/launcher/packages.rs:27-34](../src/ui/launcher/packages.rs#L27-L34) · [src/ui/launcher/packages.rs:74-94](../src/ui/launcher/packages.rs#L74-L94)

<a id="issue-14"></a>

### 14　删除历史时，最终按钮仍写“确认调整”

设置 · 文案 · 图像与源码 · `limit-confirm.png`

从 27 条改到 25 条，正文明确会移除 2 条，主按钮只说调整。新记录可能在确认期间进入，按钮需要跟随本次影响数量。

- **建议**　用“删除 2 条并调整”，保留取消和已有重新核对逻辑。只在确实删除记录时提示，继续说明便签不受影响。
- **验收**　分别用 25、27 条及确认中新增一条测试。数量改变时再次说明影响，取消不删，确认后保留条数符合选择。
- **定位**　[src/ui/launcher/settings.rs:195-206](../src/ui/launcher/settings.rs#L195-L206) · [src/ui/launcher/settings.rs:445-450](../src/ui/launcher/settings.rs#L445-L450) · [src/ui/launcher/settings.rs:488-498](../src/ui/launcher/settings.rs#L488-L498)

<a id="issue-15"></a>

### 15　识别页把引擎代码放在首位，校对提示偏弱

文字识别 · 文案 · 图像与测试 · `ocr-ready.png`

标题旁显示 zh-Hans-CN，右侧显示“自动”。9 组本机合成样例中，小字、版本号和时间仍有误读，12 px 的 09:30 变成 0930。默认提示只讲如何定位光标。

- **建议**　把当前结果标为“本次识别 · 中文”，技术标记留在详情。语言按钮标明下次使用的模式。校对提示可写“请核对数字和标点，点击结果可编辑”。
- **验收**　中文、英文及自动识别后更换语言但暂不重试。界面能分清当前结果与下次语言，不把样例误差当作置信度。
- **定位**　[src/ui/overlay/product.rs:286-315](../src/ui/overlay/product.rs#L286-L315) · [src/ui/overlay/product.rs:441-449](../src/ui/overlay/product.rs#L441-L449) · [src/ocr/benchmark.rs:138](../src/ocr/benchmark.rs#L138) · [src/ocr/benchmark.rs:200](../src/ocr/benchmark.rs#L200)

<a id="issue-16"></a>

### 16　“静音”和“停用”挨在一起，后果不同

录屏 · 文案 · 图像与源码 · `recording-panel.png`

“静音”可以恢复，“停用”在这段录制内不可逆。按钮没有对象，“关示键”也未说明本段范围。停用后图标和按钮变化很大，已录音轨仍保留。

- **建议**　写成“静音／恢复”和“本段停麦”，为不可逆动作补上“本段不能重新开启，之前的声音会保留”。“关示键”改成“停止示键”。
- **验收**　在最窄控制条核验开麦、静音、暂停、恢复、停麦和停示键。关闭前能区分可逆性，停止录制主键保持同一位置。
- **定位**　[src/ui/overlay/live.rs:366-415](../src/ui/overlay/live.rs#L366-L415) · [src/ui/overlay/studio.rs:256-265](../src/ui/overlay/studio.rs#L256-L265)

<a id="issue-17"></a>

### 17　截图受限和普通取帧失败给出相近建议

截图 · 文案 · 图像与源码 · `partial.png`

全区受限、部分受限与合成失败都出现让用户临时允许截图的提示。部分截图实际导出斜纹，合成失败只说明保留原图。三种结果的下一步不同。

- **建议**　分别提示“此区域无法截图，请调整选区或使用原应用导出”“斜纹会保留在图片中”“刷新失败，仍为原图”。把操作与实际导出结果对应。
- **验收**　逐一检查全受限、局部遮挡、普通黑图、刷新失败和恢复。复制及保存可用性与文字一致，受限部分始终保持遮挡。
- **定位**　[src/ui/overlay/recovery.rs:124-147](../src/ui/overlay/recovery.rs#L124-L147) · [src/ui/launcher.rs:567-572](../src/ui/launcher.rs#L567-L572) · [docs/guide.md:66-71](../docs/guide.md#L66-L71)

<a id="issue-18"></a>

### 18　禁用外观与可操作状态分开维护

全局 · 细节 · 源码推演 · `plugin-tool.png`

共用 ButtonStyle 给所有按钮标注 Button，禁用仅控制颜色和鼠标指针。插件尚无结果时，“复制结果”不绑定点击却仍设 tab_index。市场忙碌时由命令层再阻止操作。图示为可用位置对照。

- **建议**　统一传递 enabled 和对应的无障碍状态，按场景跳过失效焦点项或说明原因。保持异步二次检查。
- **验收**　对比无结果、处理中、有结果、暂停、受限五种状态的控件树。键盘与鼠标均不能触发禁用操作，读屏名称能区分状态。
- **定位**　[src/ui/theme.rs:149-173](../src/ui/theme.rs#L149-L173) · [src/ui/launcher/tool.rs:106-118](../src/ui/launcher/tool.rs#L106-L118) · [src/ui/launcher/tool.rs:216-235](../src/ui/launcher/tool.rs#L216-L235) · [src/ui/launcher/market.rs:351-360](../src/ui/launcher/market.rs#L351-L360) · [src/ui/launcher/market.rs:591-609](../src/ui/launcher/market.rs#L591-L609)

<a id="issue-19"></a>

### 19　页面滚动后，“打开首项”仍指向列表开头

首页 · 布局 · 图像与源码 · `home-overflow.png`

八项样例出现第四行与滚动条。Page Down 改变滚动偏移，搜索框保持焦点时 Enter 仍会取完整结果集 first。没有行高亮指向屏外的第一项，可能与用户正在看的项目不同。

- **建议**　保留“打开首项”逻辑时，在提示中同时显示目标名，如“Enter 新建便签”。也可以增加结果光标并随翻页移动，确保高亮目标可见。
- **验收**　在 1、8、256 项和零匹配下测试翻页、回车、清空和返回。实际打开项与提示或可见高亮一致。
- **定位**　[src/ui/launcher/library.rs:845-859](../src/ui/launcher/library.rs#L845-L859) · [src/ui/launcher/editor.rs:120-131](../src/ui/launcher/editor.rs#L120-L131) · [src/ui/launcher/navigation.rs:530-559](../src/ui/launcher/navigation.rs#L530-L559)

<a id="issue-20"></a>

### 20　“便签”卡片和侧栏同名，动作不同

首页 · 文案 · 图像与源码 · `launcher-light.png`

首页卡片与搜索首项执行 New，侧栏走 Go(Notes) 打开列表。卡片朗读名却用“打开 便签”，说明主要描述保存、搜索和置顶。

- **建议**　首页明确写“新建便签”，侧栏保留“便签”，朗读名称同步。搜索仍接受原名称与 ID。
- **验收**　已有两条便签时，分别从首页、搜索、侧栏和 Ctrl+N 进入。用户能预知打开空白编辑器还是列表。
- **定位**　[src/ui/launcher/plugins.rs:59-70](../src/ui/launcher/plugins.rs#L59-L70) · [src/ui/launcher/navigation.rs:250-265](../src/ui/launcher/navigation.rs#L250-L265) · [src/ui/launcher/navigation.rs:351-354](../src/ui/launcher/navigation.rs#L351-L354) · [src/ui/launcher/market.rs:339-344](../src/ui/launcher/market.rs#L339-L344)

<a id="issue-21"></a>

### 21　首次未授权也显示“记录已暂停”

首页 · 文案 · 图像与源码 · `launcher-light.png`

新用户默认未启用，首页和历史页把所有未记录状态写成“已暂停”。“已启用”的插件数又包含剪贴板，容易让人以为此前已在采集。

- **建议**　对所有关闭状态用“记录已关闭”，开启时写“正在记录”。若确实掌握历史授权状态，再区分“从未开启”和“已暂停”。保留首页不展示历史正文。
- **验收**　核对首次拒绝、稍后设置、开启后暂停、停用后重新启用四种路径。插件可用性与记录状态各自明确。
- **定位**　[src/ui/launcher/navigation.rs:306-324](../src/ui/launcher/navigation.rs#L306-L324) · [src/ui/launcher/library.rs:1252-1262](../src/ui/launcher/library.rs#L1252-L1262) · [src/ui/launcher/plugins.rs:72-86](../src/ui/launcher/plugins.rs#L72-L86) · [src/ui/launcher/market.rs:368-379](../src/ui/launcher/market.rs#L368-L379)

<a id="issue-22"></a>

### 22　同一段文字在输入框和输出框的密度不同

文本工具 · 字体 · 图像与源码 · `plugin-tool.png`

15 px 正文与 24 px 行高为 1.6 倍，适合中文。额外字距为汉字 1.5、ASCII 1 逻辑像素。插件结果另用普通 Div，继承 14/21。样例“上海”“杭州”在上下两栏有明显疏密差。

- **建议**　先让插件原文和结果共用 15/24 排版，正文及搜索用原生字距 0 做对照。保留中文字体回退、字素边界和 ICU 换行。截图标注属于输出内容，单独评估。
- **验收**　同宽同文比较中英文、路径、版本和标点。四档 DPI 下验证光标、选择、行尾标点、换行位置和复制内容。
- **定位**　[src/fonts.rs:5-28](../src/fonts.rs#L5-L28) · [src/ui/text_field.rs:310](../src/ui/text_field.rs#L310) · [src/ui/text_field.rs:377-379](../src/ui/text_field.rs#L377-L379) · [src/ui/text_field/layout.rs:64-113](../src/ui/text_field/layout.rs#L64-L113) · [src/ui/launcher/tool.rs:238-254](../src/ui/launcher/tool.rs#L238-L254) · [src/ui/launcher.rs:919-921](../src/ui/launcher.rs#L919-L921)

<a id="issue-23"></a>

### 23　指南里的主窗侧栏已经落后于本轮构建

文档 · 视觉 · 像素比对 · `launcher-light.png`

对照本轮生成且文档同名的 29 张 880×580 主窗图，左侧 72×520 区域均有像素差异。浅色首页差异只在侧栏，文档用圆底高亮，当前为整行浅底和 2 px 竖线。其他帧也可能有数据与时间差。

- **建议**　定稿后从同一版预览更新引用图。将取样界面和示例数据列为清单，排除旧缓存。文档中与字距、返回和测试数量相关的说明也需校准。
- **验收**　重新取帧后比较同状态侧栏，过滤时间等动态区域。README 与指南首图都使用实际版本的选中样式。
- **定位**　[src/ui/launcher.rs:806-823](../src/ui/launcher.rs#L806-L823) · [README.md:7-10](../README.md#L7-L10) · [docs/guide.md:7-15](../docs/guide.md#L7-L15) · [docs/guide.md:182](../docs/guide.md#L182) · [docs/verification.md:7](../docs/verification.md#L7)

## P3　界面一致性与打磨（13 项）

| 编号 | 页面 | 发现 | 依据 |
| --- | --- | --- | --- |
| 24 | 首页 | [默认首页所有内容集中在上方](#issue-24) | 像素比对 |
| 25 | 设置 | [侧栏有两套行距，设置列表又用一套](#issue-25) | 图像与源码 |
| 26 | 全局 | [同类按钮和内容边距缺少共用尺寸](#issue-26) | 源码统计 |
| 27 | 全局 | [功能类别借用了成功、错误和警告色](#issue-27) | 图像与源码 |
| 28 | 全局 | [同一套线图在相邻操作中粗细不一](#issue-28) | 源码统计 |
| 29 | 引导 | [首次引导标题没有说出用户正在决定什么](#issue-29) | 图像与源码 |
| 30 | 全局 | [页标题、数字和元数据使用相邻字号](#issue-30) | 源码统计 |
| 31 | 截图 | [组合键在不同页面有三种写法](#issue-31) | 图像与源码 |
| 32 | 全局 | [相同层级的圆角和阴影有细小分歧](#issue-32) | 源码统计 |
| 33 | 截图 | [截图页的整块强调色和三个取景框同时吸引视线](#issue-33) | 图像与源码 |
| 34 | 长图 | [长图复制失败后，“已停止”和绿色圆点并列](#issue-34) | 图像与源码 |
| 35 | 设置 | [开关逐帧改 left，值得先测布局成本](#issue-35) | 源码推演 |
| 36 | 文档 | [返回范围、附加字距和测试数需要注明条件](#issue-36) | 源码核对 |

<a id="issue-24"></a>

### 24　默认首页所有内容集中在上方

首页 · 布局 · 像素比对 · `launcher-light.png`

扣除 60 px 标题和 72 px 侧栏，内容区高 520。两个默认工具的最后一个非底色像素在 y=277，下方连续 302 px 留白，占内容区高 58.1%。标题旁却有动态、管理、侧栏设置三项。

- **建议**　少量工具时让现有搜索与卡片组整体略下移，先试 24 px 顶距。次要管理入口减弱，避免为填空新增信息。多项时保持搜索位置稳定。
- **验收**　对照 0、1、2、3、8 项。首行动作清楚，输入过滤时搜索框不跳动，更多工具仍有滚动提示。
- **定位**　[src/ui/launcher/navigation.rs:385-414](../src/ui/launcher/navigation.rs#L385-L414) · [src/ui/launcher/navigation.rs:461-525](../src/ui/launcher/navigation.rs#L461-L525) · [src/ui/mod.rs:120-121](../src/ui/mod.rs#L120-L121)

<a id="issue-25"></a>

### 25　侧栏有两套行距，设置列表又用一套

设置 · 间距 · 图像与源码 · `settings.png`

主导航常规行 66、满四插件后部分行 57，图文间距 5 或 3。二级设置为行 39、间隔 5。固定窗口下主栏最多八项，密度切换会移动熟悉的点击位置。

- **建议**　主栏试 60 px 统一行高、图文距 4，8 行共 480 px，仍有空间留给分组。二级列表试 36+4。保留 72 px 宽和连续命中区。
- **验收**　从第三个到第四个工具时，已有导航起点不漂移。MCP 检查相邻区无空隙，悬停和聚焦不改尺寸。
- **定位**　[src/ui/launcher.rs:785-824](../src/ui/launcher.rs#L785-L824) · [src/ui/launcher.rs:851-866](../src/ui/launcher.rs#L851-L866) · [src/ui/launcher/settings.rs:769-797](../src/ui/launcher/settings.rs#L769-L797) · [mcp/smoke.ps1:144-156](../mcp/smoke.ps1#L144-L156)

<a id="issue-26"></a>

### 26　同类按钮和内容边距缺少共用尺寸

全局 · 间距 · 源码统计 · `settings-sidebar.png`

便签工具按钮高 30、插件高 32、市场高 34。首页内容侧距 22，主卡内部间距 9，搜索高 42，设置组间留白 15。多个近似值让跨页对齐难维护。

- **建议**　优先统一同功能控件，建议紧凑 32、常规 36、搜索 40 或 44，内容边距 24，组内 8、组间 16。保留 1 px 边线和居中补偿。
- **验收**　从首页到市场、设置、工具来回切换，同层级标题和内容左边对齐。小窗口按钮不挤字，原有可点击范围不缩小。
- **定位**　[src/ui/launcher/navigation.rs:362-371](../src/ui/launcher/navigation.rs#L362-L371) · [src/ui/launcher/navigation.rs:462-470](../src/ui/launcher/navigation.rs#L462-L470) · [src/ui/launcher/navigation.rs:529-541](../src/ui/launcher/navigation.rs#L529-L541) · [src/ui/launcher/library.rs:935-942](../src/ui/launcher/library.rs#L935-L942) · [src/ui/launcher/tool.rs:110-117](../src/ui/launcher/tool.rs#L110-L117) · [src/ui/launcher/market.rs:597-607](../src/ui/launcher/market.rs#L597-L607) · [src/ui/launcher/settings.rs:347-356](../src/ui/launcher/settings.rs#L347-L356)

<a id="issue-27"></a>

### 27　功能类别借用了成功、错误和警告色

全局 · 颜色 · 图像与源码 · `launcher-light.png`

便签用 warning，剪贴板用 success，截图页三种模式各用绿、红、紫。关闭记录时历史图标仍然是绿色。

- **建议**　保留靛色选择态。导航入口先用同一中性色，绿色留给“正在记录”等真实状态。保留录制红、遮挡提示和画笔色盘的功能含义。
- **验收**　比较关闭与开启记录、待录与录制、成功与失败。去掉颜色后仍能靠名称、图形和状态字分辨。
- **定位**　[src/ui/launcher/plugins.rs:43-48](../src/ui/launcher/plugins.rs#L43-L48) · [src/ui/launcher.rs:475-495](../src/ui/launcher.rs#L475-L495) · [src/ui/theme.rs:200-256](../src/ui/theme.rs#L200-L256)

<a id="issue-28"></a>

### 28　同一套线图在相邻操作中粗细不一

全局 · 图标 · 源码统计 · `selection.png`

图标是自绘 24 单位、1.8 描边的同一套路径。工具栏普通图形 19、复制 16，侧栏 21、市场 25。缩放使名义线宽从 1.20 到 1.88 px。身份图和操作图不需要完全等大。

- **建议**　常规操作先归并到 18，配文字小图 16，功能入口 20 或 24。为同组保留等宽图标盒及固定间距，单独保留截图主符号。
- **验收**　在 100% 和 150% 对照撤销、保存、复制与文字基线，验证视觉重量和按钮热区各自统一。
- **定位**　[src/ui/icons.rs:47-48](../src/ui/icons.rs#L47-L48) · [src/ui/icons.rs:112-116](../src/ui/icons.rs#L112-L116) · [src/ui/overlay/toolbar.rs:252-271](../src/ui/overlay/toolbar.rs#L252-L271) · [src/ui/launcher.rs:821-832](../src/ui/launcher.rs#L821-L832) · [src/ui/launcher/market.rs:699-707](../src/ui/launcher/market.rs#L699-L707)

<a id="issue-29"></a>

### 29　首次引导标题没有说出用户正在决定什么

引导 · 文案 · 图像与源码 · `welcome.png`

“欢迎使用 DeskTwill”重复了窗口品牌。需要仔细阅读的是登录启动、剪贴板记录和保留上限。即使记录关闭，100 条与确认动作也用相近的实色强调。

- **建议**　标题改为“启动与剪贴板设置”，补充“以后可在设置中更改”。上限用较轻的选中态。保留默认关闭、敏感内容说明和稍后设置。
- **验收**　不读说明也能看出正在设置哪些权限。跳过、确认、再次启动和键盘焦点循环行为不变。
- **定位**　[src/ui/launcher/prompts.rs:430-466](../src/ui/launcher/prompts.rs#L430-L466) · [src/ui/launcher/prompts.rs:475-520](../src/ui/launcher/prompts.rs#L475-L520) · [src/ui/launcher/plugins.rs:15-21](../src/ui/launcher/plugins.rs#L15-L21)

<a id="issue-30"></a>

### 30　页标题、数字和元数据使用相邻字号

全局 · 字体 · 源码统计 · `market.png`

首页标题 20，市场 21，版本和部分 ID 为 11。静态扫描到 13 个固定字号值。小字号的独立插件 ID 在重名时承担关键识别任务。

- **建议**　保留微软雅黑 UI 和中文标题的 600–700 字重。建议用 12 元数据、13 辅文、14 控件、15 正文、16 小标题、20 页标题。计时优先等宽数字。
- **验收**　标准字号下看清版本和 ID，测试长 ID 与 99→100、09 分 59 秒到 10 分，不让邻近按钮随数字晃动。
- **定位**　[src/ui/launcher.rs:328-336](../src/ui/launcher.rs#L328-L336) · [src/ui/launcher/navigation.rs:226-241](../src/ui/launcher/navigation.rs#L226-L241) · [src/ui/launcher/navigation.rs:477-484](../src/ui/launcher/navigation.rs#L477-L484) · [src/ui/launcher/market.rs:475-484](../src/ui/launcher/market.rs#L475-L484)

<a id="issue-31"></a>

### 31　组合键在不同页面有三种写法

截图 · 细节 · 图像与源码 · `shortcuts.png`

截图主操作把组合键拆成独立键帽，首页写 Ctrl+N，速查表与设置写 Ctrl + S 一类整组键帽。快捷键的无障碍值也混用 Ctrl 和 Control。

- **建议**　复用一套组合键解析和显示规则。宽区逐键分隔，窄区用紧凑整组。朗读值统一，保留特殊按键和系统回退键。
- **验收**　自定义较长组合后看首页、截图、速查、设置和放大镜。视觉文字、控件名称和实际生效键一致。
- **定位**　[src/ui/launcher.rs:355-367](../src/ui/launcher.rs#L355-L367) · [src/ui/launcher.rs:499-505](../src/ui/launcher.rs#L499-L505) · [src/ui/launcher.rs:658-681](../src/ui/launcher.rs#L658-L681) · [src/ui/launcher/navigation.rs:269-275](../src/ui/launcher/navigation.rs#L269-L275) · [src/ui/launcher/navigation.rs:352-354](../src/ui/launcher/navigation.rs#L352-L354) · [src/ui/overlay/loupe.rs:299-313](../src/ui/overlay/loupe.rs#L299-L313)

<a id="issue-32"></a>

### 32　相同层级的圆角和阴影有细小分歧

全局 · 细节 · 源码统计 · `capture.png`

截图大块和内图标都用 8，首页卡片 12，市场卡片与内图标都用 13。所有有填充的按钮悬停都叠小阴影，深色主题也如此。分段控件的外 10、内 7、间隔 3 已经协调。

- **建议**　优先收敛到小键帽 4、按钮 8、卡片 12、弹窗 16。深色按钮用表面明度反馈，保留浮在复杂截图上的中性阴影。
- **验收**　浅深主题比较普通、悬停、按下和聚焦。检验嵌套控件四角留白，避免因为改圆角缩小选中范围。
- **定位**　[src/ui/launcher.rs:35-37](../src/ui/launcher.rs#L35-L37) · [src/ui/launcher.rs:375-392](../src/ui/launcher.rs#L375-L392) · [src/ui/launcher/navigation.rs:355-364](../src/ui/launcher/navigation.rs#L355-L364) · [src/ui/launcher/market.rs:691-706](../src/ui/launcher/market.rs#L691-L706) · [src/ui/launcher/prompts.rs:65-89](../src/ui/launcher/prompts.rs#L65-L89) · [src/ui/theme.rs:152-171](../src/ui/theme.rs#L152-L171)

<a id="issue-33"></a>

### 33　截图页的整块强调色和三个取景框同时吸引视线

截图 · 视觉 · 图像与源码 · `capture.png`

截图主区约 764×296，浅紫背景上有 56 px 图标底和右侧示意图，侧栏也有取景框。真正独特的是选区、准星、色值和贴近选区的工具栏。

- **建议**　保留大点击区与现有截图示意。先试中性面板，把强调色留给一次选框和动作。保留标题栏已识别的取景笔标志，同色明暗过渡可用实色做小范围对照。
- **验收**　常规与重截两态主动作一眼可辨，键帽保持可读。示意图只用合成素材，不引入私人屏幕或新的装饰图。
- **定位**　[src/ui/launcher.rs:314-324](../src/ui/launcher.rs#L314-L324) · [src/ui/launcher.rs:347-419](../src/ui/launcher.rs#L347-L419) · [src/ui/overlay/loupe.rs:220-260](../src/ui/overlay/loupe.rs#L220-L260) · [assets/capture.svg:1](../assets/capture.svg#L1)

<a id="issue-34"></a>

### 34　长图复制失败后，“已停止”和绿色圆点并列

长图 · 文案 · 图像与源码 · `scroll-panel.png`

控制条已经显示已停止、累计高度和失败提示，状态点仍取长图默认成功色。按钮仍写“复制”，用户须自行判断长图有没有保留。

- **建议**　失败时改为“长图已保留，可重试”，用警示色标明失败，重试按钮写“重新复制”。达到上限、取消保存与复制失败分别给出结果。
- **验收**　模拟剪贴板忙、取消保存及达到上限。无需重新采集便可导出，重试得到的高度和像素一致，正常滚动状态不变。
- **定位**　[src/ui/overlay/live.rs:195-206](../src/ui/overlay/live.rs#L195-L206) · [src/ui/overlay/live.rs:418-428](../src/ui/overlay/live.rs#L418-L428) · [src/ui/overlay/live/long.rs:223-247](../src/ui/overlay/live/long.rs#L223-L247)

<a id="issue-35"></a>

### 35　开关逐帧改 left，值得先测布局成本

设置 · 动效 · 源码推演 · `settings.png`

开关用参数 1600、80、1 的弹簧把滑块从 0 移到 20 px，回调更新 left。参数对应临界阻尼，未看到弹跳证据。控制条另有 160 ms 淡入。静态截图无法判断掉帧。

- **建议**　先量重排和重绘次数，若有额外布局开销，改绘制偏移或约 140 ms 缓出。保留系统光标节奏、用户主动开启的点击环和示键反馈。
- **验收**　连续切换、系统关闭动画、低刷新率三种情形对照轨迹与耗时。终点准确、无溢出，导出效果与预览仍一致。
- **定位**　[src/ui/launcher/prompts.rs:31-60](../src/ui/launcher/prompts.rs#L31-L60) · [src/ui/overlay/live.rs:158-167](../src/ui/overlay/live.rs#L158-L167) · [src/ui/overlay/studio.rs:94-129](../src/ui/overlay/studio.rs#L94-L129)

<a id="issue-36"></a>

### 36　返回范围、附加字距和测试数需要注明条件

文档 · 文案 · 源码核对 · `settings-keys.png`

README 容易让人把 Alt+← 理解成全局返回，源码仅设置页处理。指南称 15 px 正文汉字加 2、拉丁加 1.5，当前公式为 1.5 和 1。验证记录合计写为 14 项扩展，本轮可拆为后台 13 项和左上角的色卡 1 项。

- **建议**　把 Alt+← 注明为设置页返回，给出字距公式的当前示例。历史验证附提交号与日期，按常规、后台扩展、前台色卡和联网检查分开计数。
- **验收**　逐项把快捷键对回处理入口，把字距对回 15 px 公式。按本轮日志独立统计，不跨轮或跨阶段重复相加。
- **定位**　[README.md:25](../README.md#L25) · [docs/guide.md:15](../docs/guide.md#L15) · [docs/guide.md:182](../docs/guide.md#L182) · [src/ui/launcher/settings.rs:285-291](../src/ui/launcher/settings.rs#L285-L291) · [src/fonts.rs:16-28](../src/fonts.rs#L16-L28) · [docs/verification.md:7](../docs/verification.md#L7) · [build.ps1:72-105](../build.ps1#L72-L105)

## 实施与回归顺序

1. 先为 01–04 建立不依赖真人输入的合成用例。把画面和音频状态拆开，给临时内容增加退出保护，明确各工具的文本转换规则。
2. 统一焦点、禁用和冲突处理，再测小工作区与长内容。保留现有快捷键与状态恢复语义。
3. 视觉打磨按间距、颜色、图标、文案、字体、布局、细节、视觉、动效依次实施。每次检查小样本和极端样本，最后同批刷新文档图。
4. 涉及位置的变更应同步检查 [坐标驱动的测试](../src/ui/smoke.rs#L771) 和 [MCP 边界断言](../mcp/smoke.ps1#L144)，避免把坐标变化误认为功能失败。

## 运行记录与限制

- **常规与扩展**　第二轮 build.ps1 -Previews 退出码 0。格式检查和两组严格 Clippy 通过，110 项常规、13 项后台扩展、1 项前台自绘色卡通过，按这轮计 124 项。色卡首次显示在 (8, 8)，320×180，未激活。
- **首轮异常**　第一次后台扩展为 12 通过、1 失败。src/ui/smoke.rs 第 1006 行读到系统剪贴板序列号从 1551 变为 1559。该信号只能说明期间有变化，来源无法归因。保留断言、原脚本重跑通过。建议在测试接收端另记本进程写入事件，不采集内容。
- **成品与交互**　scripts/check-launch.ps1 -Background 和 -Mcp 分别通过。前者在临时目录启动、响应、关闭，退出码 0，剪贴板序列号未变。后者验证搜索与空态、侧栏、市场、焦点与选中分离、取色、标注、窗口切换及长图。二者单列。
- **导出与缩放**　第二轮生成 72 张 PNG，包括 UI、合成源图、色卡及视频帧，另有 5 个 MP4。标注预览和导出内部 RGB 不一致像素数为 0。100%、125%、150%、200% 样本光标宽度为 2、3、3、4 物理像素。后三档是局部模拟缩放。
- **音视频**　用本机 ffprobe 复核 5 个 MP4，均为 H.264、30 fps。含测试音轨的样例为 360×200、94 帧、48 kHz 单声道 AAC，来源为模拟静音。240 帧效果样例测试最大单帧 RGB 平均绝对误差为 1.676。
- **本地识别**　本轮 9 组合成图片中，现用算法对 158 个非空白字符的编辑距离合计 19，含空白为 23。混排 17 px、中文 12 px、路径 9 px 的非空白距离依次为 4、4、11。限于这批输入，不代表总体准确率。
- **未运行与边界**　第二轮日志未报 SKIPPED。常规阶段的 ignored 与扩展阶段的过滤项不计通过。联网发布验证 -CheckMarket 未运行。未操作真实托盘、登录项、线上升级、用户剪贴板内容、真实麦克风或读屏器。未做完整多屏实机与性能测量。

成品 SHA-256 在审计前后均为 `E7AF9983E7BF482097A57FEBB2654392818249EB3E7BCCA6B141740DF347EE31`。本地复核日志位于 `.local/unslop-20261229/` 下的 `previews.log`、`previews2.log`、`launch.log` 和 `mcp.log`。

---

审计方法采用 Damir Sokolovsky（@heydamir）的 [unslop](https://github.com/heydamir/unslop/tree/main/skills/unslop)，依 [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) 授权。针对中文 Windows 桌面应用调整了网页侧栏、字号和首屏建议。
