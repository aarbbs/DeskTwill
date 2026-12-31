# Exercise the same stdio entry point as Codex. The client, server and
# application all start behind the repository's desktop checks.
param([Parameter(Mandatory)][string]$TestDesktop)
$ErrorActionPreference = 'Stop'
[DeskTwillTestDesktop]::Verify($TestDesktop)
$entry = (Resolve-Path 'scripts\check-launch.ps1').Path
$start = [Diagnostics.ProcessStartInfo]::new((Get-Command powershell.exe).Source,
    "-NoProfile -NonInteractive -ExecutionPolicy Bypass -File `"$entry`" -McpStdio")
$start.UseShellExecute = $false
$start.CreateNoWindow = $true
$start.RedirectStandardInput = $true
$start.RedirectStandardOutput = $true
$start.StandardOutputEncoding = [Text.UTF8Encoding]::new($false)
$worker = [Diagnostics.Process]::Start($start)
$requests = [IO.StreamWriter]::new($worker.StandardInput.BaseStream, [Text.UTF8Encoding]::new($false))
$requests.AutoFlush = $true
$script:seq = 0
function Invoke-DeskTwillRpc([string]$Method, [hashtable]$Params) {
    $script:seq++
    $request = @{ jsonrpc = '2.0'; id = $script:seq; method = $Method; params = $Params }
    $requests.WriteLine(($request | ConvertTo-Json -Depth 10 -Compress))
    do {
        $read = $worker.StandardOutput.ReadLineAsync()
        if (-not $read.Wait(180000)) { throw "Timeout in $Method" }
        if ($null -eq $read.Result) { throw "MCP stream closed during $Method" }
        $reply = ConvertFrom-Json $read.Result
    } while ($reply.id -ne $script:seq)
    if ($reply.error) { throw $reply.error.message }
    if ($reply.result.isError) { throw "$($Params.name) $($Params.arguments.query) failed: $($reply.result.content.text)" }
    $reply.result
}
function Invoke-DeskTwillTool([string]$Name, [hashtable]$Arguments = @{}) {
    $result = Invoke-DeskTwillRpc 'tools/call' @{ name = $Name; arguments = $Arguments }
    $result.structuredContent
}
function Test-DeskTwillHover([string]$Id, $Bounds, [bool]$ExpectTip) {
    # On a static scene only a delayed tooltip should change the hovered frame.
    if (-not $Bounds) { throw "Missing hover target $Id" }
    Invoke-DeskTwillTool 'pointer_move' @{
        x = $Bounds.x + [Math]::Min(16, $Bounds.width / 2)
        y = $Bounds.y + [Math]::Min(10, $Bounds.height / 2)
    } | Out-Null
    Start-Sleep -Milliseconds 90
    $before = (Invoke-DeskTwillTool 'execute_app_command' @{ name = 'render_preview'; arguments = @{} }).result.output
    Start-Sleep -Milliseconds 1100
    $after = (Invoke-DeskTwillTool 'execute_app_command' @{ name = 'render_preview'; arguments = @{} }).result.output
    $changed = (Get-FileHash -LiteralPath $before.path).Hash -ne (Get-FileHash -LiteralPath $after.path).Hash
    if ($changed -ne $ExpectTip) { throw "Unexpected delayed hover for $Id. Compare $($before.path) and $($after.path)" }
    "Verified hover for $Id, delayed tip = $changed"
}
function Wait-DeskTwillWindow([string]$Role, [bool]$Present) {
    for ($i = 0; $i -lt 50; $i++) {
        $apps = (Invoke-DeskTwillTool 'list_apps').apps
        $match = $apps | Where-Object { $_.app_id -eq 'desktwill' -and $_.app_name -eq $Role }
        if ([bool]$match -eq $Present) { return $match }
        Start-Sleep -Milliseconds 100
    }
    throw "Unexpected window state for $Role"
}
function Close-DeskTwillPopup([string]$Role) {
    # The bridge belongs to the view. Escape can drop it before the final
    # frame acknowledgement, so independently require it to disappear.
    try { Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'escape' } | Out-Null }
    catch {
        if ($_.Exception.Message -notmatch 'closed the connection|no longer available') { throw }
    }
    Wait-DeskTwillWindow $Role $false
}
try {
    $info = Invoke-DeskTwillRpc 'initialize' @{
        protocolVersion = '2025-11-25'; capabilities = @{}
        clientInfo = @{ name = 'desktwill-smoke'; version = '1' }
    }
    $requests.WriteLine('{"jsonrpc":"2.0","method":"notifications/initialized"}')
    $tools = (Invoke-DeskTwillRpc 'tools/list' @{}).tools
    if ($tools.name -notcontains 'get_ui_tree') { throw 'Missing GPUI tools' }
    "MCP $($info.serverInfo.name) on isolated desktop, $($tools.Count) tools"
    $launcher = Wait-DeskTwillWindow 'launcher' $true
    Invoke-DeskTwillTool 'wait_for_element' @{ query = '确认并开始'; timeout_ms = 5000 } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = '确认并开始' } | Out-Null
    Invoke-DeskTwillTool 'wait_for_element' @{ query = '搜索插件'; timeout_ms = 5000 } | Out-Null
    $homeNodes = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if (-not $homeNodes.'首页'.state.selected -or $homeNodes.'全部工具' -or $homeNodes.capture -or -not $homeNodes.'截图' -or
        -not $homeNodes.'home-capture' -or -not $homeNodes.'tool-search' -or $homeNodes.'enter-destination' -or -not $homeNodes.'home-notes' -or -not $homeNodes.'home-clipboard') { throw 'Unexpected tools on home' }
    if (-not $homeNodes.'便签' -or -not $homeNodes.'剪贴板' -or
        $homeNodes.'截图'.bounds.y -ge $homeNodes.'便签'.bounds.y -or
        $homeNodes.'便签'.bounds.y -ge $homeNodes.'剪贴板'.bounds.y) { throw 'Fresh sidebar must show capture, notes and clipboard in order' }
    if (-not $homeNodes.'host-version' -or -not $homeNodes.'host-updates') { throw 'Missing host status bar' }
    Test-DeskTwillHover 'settings' $homeNodes.settings.bounds $false
    Invoke-DeskTwillTool 'click_element' @{ id = 'host-version' } | Out-Null
    Invoke-DeskTwillTool 'wait_for_element' @{ query = '知道了'; timeout_ms = 3000 } | Out-Null
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'escape' } | Out-Null
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'z' } | Out-Null
    if ((Invoke-DeskTwillTool 'get_ui_tree').nodes.'home-clear') { throw 'Home accepted input before focus' }
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'ctrl-f' } | Out-Null
    if (-not (Invoke-DeskTwillTool 'get_ui_tree').nodes.'enter-destination') { throw 'Find shortcut did not activate home search' }
    "Launcher PID $($launcher.pid), searchable plugins on home"
    Invoke-DeskTwillTool 'click_element' @{ id = 'settings' } | Out-Null
    Invoke-DeskTwillTool 'wait_for_element' @{ query = '常规'; timeout_ms = 5000 } | Out-Null
    $settings = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if ($settings.'home-notes' -or $settings.'返回工具' -or $settings.'返回截图' -or $settings.'快捷键' -or $settings.'截图与录屏' -or $settings.'内容与隐私' -or -not $settings.'常规') { throw 'Unexpected settings navigation' }
    Invoke-DeskTwillTool 'click_element' @{ id = '更新与关于' } | Out-Null
    $about = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if (-not $about.'检查更新' -or -not $about.'自动检查更新' -or $about.'安装更新') { throw 'Host release controls missing or premature install offered' }
    if (-not $about.'有新版本时发送通知' -or -not $about.'更新后显示更新内容' -or -not $about.'稳定版'.state.selected -or $settings.'网络代理') { throw 'Unexpected host update settings' }
    Invoke-DeskTwillTool 'click_element' @{ id = '查看本版本更新' } | Out-Null
    Invoke-DeskTwillTool 'wait_for_element' @{ query = '知道了'; timeout_ms = 3000 } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = '知道了' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = '下载与代理' } | Out-Null
    $network = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if (-not $network.'proxy-address' -or -not $network.'仅直连' -or -not $network.'仅指定代理' -or -not $network.'自动') { throw 'Missing proxy modes or editor' }
    if (-not $network.'自动选择'.state.selected -or -not $network.'gh-proxy.com'.state.selected -or $network.'accelerator-prefix') { throw 'Unexpected default download route' }
    Invoke-DeskTwillTool 'click_element' @{ id = '自定义' } | Out-Null
    $custom = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if (-not $custom.'proxy-address' -or -not $custom.'accelerator-prefix' -or -not $custom.'自定义'.state.selected) { throw "Missing custom prefix or proxy editor. Found $($custom.PSObject.Properties.Name -join ', ')" }
    Invoke-DeskTwillTool 'click_element' @{ id = '仅 GitHub' } | Out-Null
    $direct = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if (-not $direct.'仅 GitHub'.state.selected -or $direct.'accelerator-prefix' -or $direct.'gh-proxy.org') { throw 'GitHub only must omit the accelerator controls' }
    Invoke-DeskTwillTool 'click_element' @{ id = '常规' } | Out-Null
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'escape' } | Out-Null
    if (-not (Invoke-DeskTwillTool 'get_ui_tree').nodes.'tool-search') { throw 'Escape did not return to home' }
    Invoke-DeskTwillTool 'click_element' @{ id = 'tools-sidebar' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = 'sidebar-notes-下移' } | Out-Null
    Start-Sleep -Milliseconds 300
    Invoke-DeskTwillTool 'click_element' @{ id = 'sidebar-notes-隐藏' } | Out-Null
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'escape' } | Out-Null
    $tools = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if ($tools.'便签' -or -not $tools.'home-notes' -or -not $tools.'首页'.state.selected -or $tools.'pin-notes') { throw "Hiding a shortcut should preserve its tool without a pin. Found $($tools.PSObject.Properties.Name -join ', ')" }
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'ctrl-f' } | Out-Null
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'n' } | Out-Null
    $tools = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if ($tools.'home-clipboard' -or -not $tools.'home-notes') { throw 'Home search should include hidden notes by ID' }
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'z' } | Out-Null
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'enter' } | Out-Null
    $empty = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if (-not $empty.'首页'.state.selected -or $empty.'home-notes' -or $empty.'home-clipboard' -or -not $empty.'home-clear') { throw 'Unexpected empty search results' }
    Invoke-DeskTwillTool 'click_element' @{ id = 'home-clear' } | Out-Null
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'ctrl-f' } | Out-Null
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'n' } | Out-Null
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'escape' } | Out-Null
    $cleared = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if (-not $cleared.'home-clipboard') { throw "Escape did not clear home search. Found $($cleared.PSObject.Properties.Name -join ', ')" }
    Invoke-DeskTwillTool 'click_element' @{ id = 'tools-sidebar' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = 'sidebar-notes-取消隐藏' } | Out-Null
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'escape' } | Out-Null
    if (-not (Invoke-DeskTwillTool 'get_ui_tree').nodes.'便签') { throw 'Missing restored shortcut' }
    "Home cards and search, sidebar reorder, hide and restore verified"
    Invoke-DeskTwillTool 'click_element' @{ id = 'home-plugin-news' } | Out-Null
    $news = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if ($news.'market-auto' -or $news.'最近更新' -or $news.'全部' -or -not $news.'history-clipboard') { throw 'Unexpected plugin filters or history links' }
    Invoke-DeskTwillTool 'click_element' @{ id = 'history-clipboard' } | Out-Null
    $log = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if (-not $log.'history-back' -or $log.'market-update' -or -not $log.'open-clipboard' -or $log.'open-notes') { throw 'Unexpected plugin history' }
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'escape' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = '首页' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = 'home-plugin-news' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = 'history-capture' } | Out-Null
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'escape' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = 'history-viewer' } | Out-Null
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'escape' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = '首页' } | Out-Null
    if ((Invoke-DeskTwillTool 'get_ui_tree').nodes.'home-plugin-news') { throw 'Read announcement remains visible' }
    Invoke-DeskTwillTool 'click_element' @{ id = 'home-market' } | Out-Null
    $market = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    foreach ($obsolete in 'market-update','market-status','可更新','已安装','未安装','已启用','已停用','install-capture','remove-capture') {
        if ($market.$obsolete) { throw "Unexpected catalog control $obsolete" }
    }
    foreach ($id in 'capture','notes','clipboard') {
        if (-not $market."toggle-$id" -or -not $market."open-$id") { throw "Missing catalog controls for $id" }
    }
    if (-not $market.'toggle-viewer' -or -not $market.'open-viewer') { throw 'Viewer should start enabled' }
    Invoke-DeskTwillTool 'click_element' @{ id = 'open-viewer' } | Out-Null
    $viewer = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if (-not $viewer.'viewer-open' -or -not $viewer.'viewer-defaults' -or -not $viewer.'图片工具' -or -not $viewer.'picture-window' -or -not $viewer.'conversion-select' -or -not $viewer.'conversion-save') { throw 'Missing viewer controls' }
    Invoke-DeskTwillTool 'click_element' @{ id = 'viewer-skip-defaults' } | Out-Null
    $viewer = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if ($viewer.'viewer-skip-defaults' -or -not $viewer.'viewer-defaults') { throw 'Viewer guide should be dismissible' }
    Invoke-DeskTwillTool 'click_element' @{ id = 'plugin-back' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = 'toggle-viewer' } | Out-Null
    $market = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if ($market.'图片工具' -or $market.'open-viewer') { throw 'Disabled viewer is still reachable' }
    Test-DeskTwillHover 'detail-capture' $market.'detail-capture'.bounds $false
    if ($market.capture -or $market.'工具' -or -not $market.'首页' -or -not $market.'open-notes') { throw 'Unexpected plugin catalog' }
    Invoke-DeskTwillTool 'click_element' @{ id = 'toggle-notes' } | Out-Null
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'ctrl-n' } | Out-Null
    $market = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if ($market.'便签' -or $market.'open-notes' -or -not $market.'toggle-notes') { throw 'Disabled notes plugin is still reachable' }
    Invoke-DeskTwillTool 'click_element' @{ id = 'toggle-clipboard' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = 'toggle-capture' } | Out-Null
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'f2' } | Out-Null
    $disabled = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if ($disabled.'open-capture' -or $disabled.'截图' -or $disabled.'确认操作') { throw 'Capture is still available or requires confirmation' }
    foreach ($id in 'capture','notes','clipboard') {
        if (-not $disabled."toggle-$id" -or $disabled."open-$id") { throw "Disabled plugin must keep its switch only: $id" }
    }
    Invoke-DeskTwillTool 'click_element' @{ id = 'history-clipboard' } | Out-Null
    $log = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if (-not $log.'history-back' -or $log.'open-clipboard' -or -not $log.'toggle-clipboard') { throw 'History changed plugin state' }
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'escape' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = '首页' } | Out-Null
    $empty = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if ($empty.'home-notes' -or $empty.'home-clipboard' -or -not $empty.'home-enable' -or $empty.'截图' -or $empty.'home-capture') { throw 'No plugins enabled should leave a market action' }
    Invoke-DeskTwillTool 'click_element' @{ id = 'home-enable' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = 'toggle-notes' } | Out-Null
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'ctrl-h' } | Out-Null
    $market = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if ($market.'剪贴板' -or $market.'open-clipboard' -or -not $market.'toggle-clipboard') { throw 'Disabled history plugin is still reachable' }
    Invoke-DeskTwillTool 'click_element' @{ id = 'toggle-capture' } | Out-Null
    $restored = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if (-not $restored.'open-capture' -or -not $restored.'open-notes' -or $restored.'open-clipboard') { throw 'Plugin switches are not independent' }
    Invoke-DeskTwillTool 'click_element' @{ id = 'toggle-clipboard' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = 'open-clipboard' } | Out-Null
    $clipPage = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    $rail = $clipPage.'首页'.bounds
    $inset = $clipPage.'plugin-back'.bounds.x - ($rail.x + $rail.width)
    if (-not $rail -or $inset -lt 0 -or $inset -gt 48 -or
        $clipPage.'plugin-settings'.bounds.x - $clipPage.'plugin-back'.bounds.x -lt 420) {
        throw 'Plugin navigation and actions not on opposite sides'
    }
    Invoke-DeskTwillTool 'click_element' @{ id = 'plugin-settings' } | Out-Null
    $privacy = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if (-not $privacy.'记录剪贴板历史' -or -not $privacy.'清空历史' -or $privacy.'截图与录屏' -or $privacy.'常规') { throw 'Clipboard preferences must be local to the plugin' }
    Invoke-DeskTwillTool 'click_element' @{ id = '记录剪贴板历史' } | Out-Null
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'tab' } | Out-Null
    $dialog = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if (-not $dialog.'取消操作'.state.focused -or -not $dialog.'记录与隐私' -or $dialog.'确认操作'.label -ne '开启记录') { throw 'Modal lost page context or failed to trap focus on cancel' }
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'shift-tab' } | Out-Null
    if (-not (Invoke-DeskTwillTool 'get_ui_tree').nodes.'取消'.state.focused) {throw 'Reverse traversal escaped modal'}
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'escape' } | Out-Null
    if ((Invoke-DeskTwillTool 'get_ui_tree').nodes.'确认操作') {throw 'Escape did not cancel plugin confirmation'}
    "Host release controls, route choices, left-side back button and modal navigation verified"
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'alt-left' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = 'plugin-back' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = '剪贴板' } | Out-Null
    $initialPage = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if (-not $initialPage.'剪贴板'.state.selected) { throw 'Clipboard did not open' }
    Invoke-DeskTwillTool 'hover_element' @{ id = '插件市场' } | Out-Null
    # The reorder test moved notes below clipboard. Tab from the last tool reaches the market.
    Invoke-DeskTwillTool 'focus_element' @{ id = '便签' } | Out-Null
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'tab' } | Out-Null
    $focused = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if (-not $focused.'插件市场'.state.focused -or -not $focused.'剪贴板'.state.selected) { throw 'Tab should move focus without selecting another page' }
    $marketRow = $focused.'插件市场'.bounds
    if ($marketRow.x -lt 6 -or $marketRow.y + $marketRow.height -ge $focused.settings.bounds.y) { throw 'Missing inset or gap between sidebar hit areas' }
    foreach ($id in '剪贴板', '插件市场') {
        $row = $focused.$id.bounds
        $initial = $initialPage.$id.bounds
        if ($focused.$id.actions -notcontains 'hover' -or $row.x -ne $initial.x -or $row.y -ne $initial.y -or
            $row.width -ne $initial.width -or $row.height -ne $initial.height) { throw "Unstable sidebar hover or focus for $id" }
    }
    Invoke-DeskTwillTool 'click_element' @{ id = '首页' } | Out-Null
    "Plugin catalog, disabled shortcut and capture navigation verified"
    Invoke-DeskTwillTool 'click_element' @{ id = '截图' } | Out-Null
    $tools = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    $capture = $tools.capture
    foreach ($id in 'capture-screen','双击复制','自动裁剪','滚动长图','录屏','提取文字') {
        if (-not $tools.$id.state.enabled) { throw "Missing capture action $id" }
    }
    if (-not $tools.'截图'.state.selected -or $tools.'tool-search' -or -not $capture.bounds -or -not $capture.state.enabled) { throw 'Unexpected capture section' }
    Invoke-DeskTwillTool 'click_element' @{ id = 'shortcuts' } | Out-Null
    $guide = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if (-not $guide.shortcuts.state.expanded -or $guide.capture) { throw 'Shortcut guide did not open' }
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'escape' } | Out-Null
    if (-not (Invoke-DeskTwillTool 'get_ui_tree').nodes.capture) { throw 'Shortcut guide did not close' }
    Invoke-DeskTwillTool 'click_element' @{ id = 'capture-delay-10' } | Out-Null
    if (-not (Invoke-DeskTwillTool 'get_ui_tree').nodes.'capture-delay-10'.state.selected) { throw 'Delay was not selected' }
    Invoke-DeskTwillTool 'click_element' @{ id = $capture.id } | Out-Null
    $timer = Wait-DeskTwillWindow 'countdown' $true
    Invoke-DeskTwillTool 'select_app' @{ target_id = $timer.target_id } | Out-Null
    $cancel = (Invoke-DeskTwillTool 'get_ui_tree').nodes.'cancel-countdown'
    $clock = (Invoke-DeskTwillTool 'execute_app_command' @{ name = 'render_preview'; arguments = @{} }).result.output
    "Countdown $($clock.path) $($clock.width)x$($clock.height) cancel at $($cancel.bounds | ConvertTo-Json -Compress)"
    if (-not $cancel.state.enabled -or $cancel.bounds.x -lt 0 -or $cancel.bounds.y -lt 0 -or
        ($cancel.bounds.x + $cancel.bounds.width) -gt $clock.width -or
        ($cancel.bounds.y + $cancel.bounds.height) -gt $clock.height) { throw 'Countdown cancel action outside the window' }
    try { Invoke-DeskTwillTool 'click_element' @{ id = $cancel.id } | Out-Null }
    catch {
        if ($_.Exception.Message -notmatch 'closed the connection|no longer available') { throw }
    }
    Wait-DeskTwillWindow 'countdown' $false
    Invoke-DeskTwillTool 'select_app' @{ target_id = $launcher.target_id } | Out-Null
    if (-not (Invoke-DeskTwillTool 'get_ui_tree').nodes.'capture-delay-0'.state.selected) { throw 'Delay was not reset' }
    Invoke-DeskTwillTool 'click_element' @{ id = $capture.id } | Out-Null
    $overlay = Wait-DeskTwillWindow 'overlay' $true
    if ($overlay.pid -ne $launcher.pid) { throw 'Unexpected overlay owner' }
    Invoke-DeskTwillTool 'select_app' @{ target_id = $overlay.target_id } | Out-Null
    $nodes = (Invoke-DeskTwillTool 'get_ui_tree').nodes.PSObject.Properties.Value
    if ($nodes.Count -lt 4) { throw "Missing overlay controls: $($nodes.id -join ', ')" }
    "Synthetic overlay, $($nodes.Count) nodes"
    Invoke-DeskTwillTool 'pointer_drag' @{ from_x = 40; from_y = 90; to_x = 280; to_y = 185; steps = 5 } | Out-Null
    $toolbar = (Invoke-DeskTwillTool 'get_ui_tree').nodes.PSObject.Properties.Value
    if ($toolbar.Count -le $nodes.Count) { throw 'Drag did not open the annotation toolbar' }
    "Drag selected an area, $($toolbar.Count) nodes with annotation tools"
    # The fixture's desktop begins at (50, 50). The drag ends over plain paper.
    $hints = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if ($hints.'loupe-format'.label -ne 'Shift 切换 HEX / RGB' -or $hints.'loupe-copy'.label -ne 'Ctrl + C 复制颜色值' -or
        $hints.'loupe-format'.bounds.y -le $hints.loupe.bounds.y -or $hints.'loupe-copy'.bounds.y -le $hints.'loupe-format'.bounds.y) {
        throw 'Missing shortcut hints below the sampled color'
    }
    foreach ($value in @('#FFFCF2', 'rgb(255, 252, 242)')) {
        $picker = (Invoke-DeskTwillTool 'get_ui_tree').nodes.loupe
        if ($picker.label -ne "X: 330, Y: 235  $value") { throw "Unexpected loupe: $($picker.label)" }
        Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'ctrl-c' } | Out-Null
        $copied = (Invoke-DeskTwillTool 'get_ui_tree').nodes
        if ($copied.'loupe-feedback'.label -ne '已复制' -or $copied.loupe.label -ne $picker.label) {
            throw 'Color copy did not preserve the sampled value and selection'
        }
        Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'shift' } | Out-Null
    }
    'Physical coordinates, HEX/RGB switching and color copy feedback passed'
    if ((Invoke-DeskTwillTool 'get_ui_tree').nodes.loupe.label -notmatch '#FFFCF2$') { throw 'A second Shift tap did not restore HEX' }
    $size = (Invoke-DeskTwillTool 'get_ui_tree').nodes.'selection-size'
    if ($size.label -ne '240 × 95 px') { throw "Unexpected drag size: $($size.label)" }
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'down' } | Out-Null
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'shift-down' } | Out-Null
    $afterShift = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if ($afterShift.loupe.label -notmatch '#[0-9A-F]{6}$') { throw 'Shift+Arrow unexpectedly changed the color format' }
    $moved = $afterShift.'selection-size'
    if ($moved.label -ne $size.label -or $moved.bounds.y -ne ($size.bounds.y + 11)) {
        throw 'Arrow and Shift+Arrow did not move by 1 and 10 pixels'
    }
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'shift-up' } | Out-Null
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'ctrl-right' } | Out-Null
    if ((Invoke-DeskTwillTool 'get_ui_tree').nodes.'selection-size'.label -ne '241 × 95 px') {
        throw 'Ctrl+Arrow did not resize by 1 pixel'
    }
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'ctrl-left' } | Out-Null
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'ctrl-shift-right' } | Out-Null
    $adjusted = (Invoke-DeskTwillTool 'get_ui_tree').nodes.'selection-size'
    if ($adjusted.label -ne '250 × 95 px' -or $adjusted.bounds.y -ne ($size.bounds.y + 1)) {
        throw 'Keyboard movement or resize failed'
    }
    foreach ($tool in @('r','矩形'), @('a','箭头'), @('t','文字'), @('p','画笔'), @('m','马赛克'), @('v','调整选区')) {
        Invoke-DeskTwillTool 'keyboard' @{ keystroke = $tool[0] } | Out-Null
        $controls = (Invoke-DeskTwillTool 'get_ui_tree').nodes.PSObject.Properties.Value
        if (-not ($controls | Where-Object { $_.label -eq $tool[1] -and $_.state.selected })) {
            throw "Shortcut failed for $($tool[1])"
        }
    }
    if ((Invoke-DeskTwillTool 'get_ui_tree').nodes.loupe.label -notmatch '#[0-9A-F]{6}$') { throw 'Shift combinations should preserve color format' }
    'Shortcut guide, selection adjustment and all six annotation shortcuts passed'
    $commands = (Invoke-DeskTwillTool 'list_app_commands').commands
    if ($commands.name -notcontains 'render_preview') { throw 'Missing preview command' }
    $preview = (Invoke-DeskTwillTool 'execute_app_command' @{ name = 'render_preview'; arguments = @{} }).result.output
    if ($preview.width -ne 1000 -or $preview.height -ne 680 -or
        (Get-Item -LiteralPath $preview.path).Length -lt 1024) { throw 'Invalid GPUI preview' }
    "GPUI preview $($preview.path)"
    $rectangle = $controls | Where-Object { $_.label -eq '矩形' }
    Test-DeskTwillHover '矩形' $rectangle.bounds $true
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'f2' } | Out-Null
    if ((Invoke-DeskTwillTool 'get_ui_tree').nodes.loupe) { throw 'Loupe remained in scroll mode' }
    $manual = (Invoke-DeskTwillTool 'wait_for_element' @{ query = '手动滚动'; exact = $true; timeout_ms = 3000 }).element
    Invoke-DeskTwillTool 'click_element' @{ id = $manual.id } | Out-Null
    $panel = Wait-DeskTwillWindow 'panel' $true
    if ($panel.pid -ne $launcher.pid) { throw 'Unexpected panel owner' }
    Invoke-DeskTwillTool 'select_app' @{ target_id = $panel.target_id } | Out-Null
    if (-not (Invoke-DeskTwillTool 'get_ui_tree').nodes.'toggle-scroll') { throw 'No scroll controls' }
    # Exercise native Tab dispatch without moving focus to another application.
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'tab' } | Out-Null
    $firstFocus = (Invoke-DeskTwillTool 'get_ui_tree').nodes.PSObject.Properties |
        Where-Object { $_.Value.state.focused } | Select-Object -ExpandProperty Name
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'tab' } | Out-Null
    $secondFocus = (Invoke-DeskTwillTool 'get_ui_tree').nodes.PSObject.Properties |
        Where-Object { $_.Value.state.focused } | Select-Object -ExpandProperty Name
    if (-not $firstFocus -or -not $secondFocus -or $firstFocus -eq $secondFocus) { throw "Scroll focus did not advance ($firstFocus, $secondFocus)" }
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'shift-tab' } | Out-Null
    if (-not (Invoke-DeskTwillTool 'get_ui_tree').nodes.$firstFocus.state.focused) { throw 'Reverse Tab did not restore scroll focus' }
    'Scroll panel attached to the same process, Tab and Shift+Tab verified'
    Close-DeskTwillPopup 'panel'
    Invoke-DeskTwillTool 'select_app' @{ target_id = $overlay.target_id } | Out-Null
    Close-DeskTwillPopup 'overlay'
    $back = Wait-DeskTwillWindow 'launcher' $true
    if ($back.target_id -ne $launcher.target_id) { throw 'Launcher was replaced' }
    if (-not (Invoke-DeskTwillTool 'get_ui_tree').nodes.capture) { throw 'No launcher controls after Escape' }
    Invoke-DeskTwillTool 'click_element' @{ id = 'capture' } | Out-Null
    $overlay = Wait-DeskTwillWindow 'overlay' $true
    Invoke-DeskTwillTool 'select_app' @{ target_id = $overlay.target_id } | Out-Null
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'ctrl-a' } | Out-Null
    if ((Invoke-DeskTwillTool 'get_ui_tree').nodes.'selection-size'.label -ne '1000 × 680 px') {
        throw 'Ctrl+A did not select the whole synthetic monitor'
    }
    Close-DeskTwillPopup 'overlay'
    'MCP click, window selection, drag, Escape and full monitor passed'
} finally {
    $requests.Close()
    if (-not $worker.WaitForExit(15000)) { $worker.Kill(); throw 'Worker did not exit' }
    $exit = $worker.ExitCode
    $worker.Dispose()
}
if ($exit) { throw "MCP worker failed with exit code $exit" }
if (Get-Process -Id $launcher.pid -ErrorAction SilentlyContinue) { throw 'Fixture still running' }
