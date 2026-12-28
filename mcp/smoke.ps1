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
    if ($reply.result.isError) { throw "$($Params.name) failed: $($reply.result.content.text)" }
    $reply.result
}
function Invoke-DeskTwillTool([string]$Name, [hashtable]$Arguments = @{}) {
    $result = Invoke-DeskTwillRpc 'tools/call' @{ name = $Name; arguments = $Arguments }
    $result.structuredContent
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
    Invoke-DeskTwillTool 'wait_for_element' @{ query = '开始截图'; timeout_ms = 5000 } | Out-Null
    $tree = Invoke-DeskTwillTool 'get_ui_tree'
    $nodes = $tree.nodes.PSObject.Properties.Value
    $capture = $nodes | Where-Object { $_.id -eq 'capture' }
    if (-not $capture.bounds -or -not $capture.state.enabled) {
        throw "Missing capture control in $($nodes.id -join ', ')"
    }
    "Launcher PID $($launcher.pid), $($nodes.Count) nodes, capture control enabled"
    Invoke-DeskTwillTool 'click_element' @{ id = 'settings' } | Out-Null
    Invoke-DeskTwillTool 'wait_for_element' @{ query = '常规'; timeout_ms = 5000 } | Out-Null
    $settings = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if ($settings.capture -or $settings.'返回工具' -or $settings.'返回截图' -or -not $settings.'常规') { throw 'Unexpected settings navigation' }
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'escape' } | Out-Null
    if (-not (Invoke-DeskTwillTool 'get_ui_tree').nodes.capture) { throw 'Escape did not return to capture' }
    $homeNodes = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if (-not $homeNodes.'首页' -or -not $homeNodes.'home-notes' -or -not $homeNodes.'home-clipboard' -or $homeNodes.'home-text-count') { throw 'Unexpected tools on home' }
    Invoke-DeskTwillTool 'click_element' @{ id = 'home-tools' } | Out-Null
    $tools = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if (-not $tools.'全部工具'.state.selected -or -not $tools.'tool-notes' -or -not $tools.'tool-clipboard' -or $tools.'tool-text-count') { throw 'Unexpected enabled tool list' }
    Invoke-DeskTwillTool 'click_element' @{ id = 'tools-sidebar' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = 'sidebar-notes-下移' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = 'sidebar-notes-隐藏' } | Out-Null
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'escape' } | Out-Null
    $tools = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if ($tools.'便签' -or -not $tools.'tool-notes' -or -not $tools.'全部工具'.state.selected) { throw "Hiding a shortcut should preserve its tool. Found $($tools.PSObject.Properties.Name -join ', ')" }
    Invoke-DeskTwillTool 'click_element' @{ id = 'tools-sidebar' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = 'sidebar-notes-移到首位' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = '首页' } | Out-Null
    if (-not (Invoke-DeskTwillTool 'get_ui_tree').nodes.'便签') { throw 'Missing restored shortcut' }
    "All tools, sidebar reorder, hide and restore verified"
    Invoke-DeskTwillTool 'click_element' @{ id = 'home-plugin-news' } | Out-Null
    $news = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if ($news.'最近更新' -or -not $news.'全部'.state.selected -or -not $news.'history-text-count' -or -not $news.'history-clipboard') { throw 'Unexpected plugin filters or history links' }
    Invoke-DeskTwillTool 'click_element' @{ id = 'history-clipboard' } | Out-Null
    $log = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if (-not $log.'history-back' -or $log.'market-update' -or -not $log.'open-clipboard' -or $log.'open-notes') { throw 'Unexpected plugin history' }
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'escape' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = '首页' } | Out-Null
    if (-not (Invoke-DeskTwillTool 'get_ui_tree').nodes.'home-plugin-news') { throw 'Read one plugin but cleared all announcements' }
    Invoke-DeskTwillTool 'click_element' @{ id = 'home-plugin-news' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = 'history-text-count' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = 'history-back' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = 'market-update' } | Out-Null
    if ((Invoke-DeskTwillTool 'get_ui_tree').nodes.'market-update'.label -ne '刷新市场') { throw 'Isolated market refresh did not offer retry' }
    Invoke-DeskTwillTool 'click_element' @{ id = '首页' } | Out-Null
    if ((Invoke-DeskTwillTool 'get_ui_tree').nodes.'home-plugin-news') { throw 'Plugin changes still unread' }
    Invoke-DeskTwillTool 'click_element' @{ id = 'home-market' } | Out-Null
    $market = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if ($market.capture -or $market.'工具' -or -not $market.'首页' -or -not $market.'open-notes' -or $market.'字数统计') { throw 'Unexpected plugin catalog' }
    Invoke-DeskTwillTool 'click_element' @{ id = 'toggle-notes' } | Out-Null
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'ctrl-n' } | Out-Null
    $market = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if ($market.'便签' -or $market.'open-notes' -or -not $market.'toggle-notes') { throw 'Disabled notes plugin is still reachable' }
    Invoke-DeskTwillTool 'click_element' @{ id = 'toggle-notes' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = 'toggle-clipboard' } | Out-Null
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'ctrl-h' } | Out-Null
    $market = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if ($market.'剪贴板' -or $market.'open-clipboard' -or -not $market.'toggle-clipboard') { throw 'Disabled history plugin is still reachable' }
    Invoke-DeskTwillTool 'click_element' @{ id = 'settings' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = '内容与隐私' } | Out-Null
    $privacy = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if ($privacy.'记录剪贴板历史' -or -not $privacy.'清空历史') { throw 'History controls did not respect disabled plugin' }
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'alt-left' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = 'toggle-clipboard' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = 'toggle-text-count' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = '首页' } | Out-Null
    Invoke-DeskTwillTool 'click_element' @{ id = 'home-text-count' } | Out-Null
    if (-not (Invoke-DeskTwillTool 'get_ui_tree').nodes.'clear-counter') { throw 'Counter did not open' }
    Invoke-DeskTwillTool 'click_element' @{ id = '首页' } | Out-Null
    "Plugin catalog, disabled shortcut and capture navigation verified"
    Invoke-DeskTwillTool 'click_element' @{ id = 'shortcuts' } | Out-Null
    $guide = (Invoke-DeskTwillTool 'get_ui_tree').nodes
    if (-not $guide.shortcuts.state.expanded -or $guide.capture) { throw 'Shortcut guide did not open' }
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'escape' } | Out-Null
    if (-not (Invoke-DeskTwillTool 'get_ui_tree').nodes.capture) { throw 'Shortcut guide did not close' }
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
    foreach ($value in @('#FFFCF2', 'rgb(255, 252, 242)')) {
        $picker = (Invoke-DeskTwillTool 'get_ui_tree').nodes.loupe
        if ($picker.label -ne "X: 330, Y: 235  $value") { throw "Unexpected loupe: $($picker.label)" }
        Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'ctrl-c' } | Out-Null
        $copied = (Invoke-DeskTwillTool 'get_ui_tree').nodes
        if ($copied.'loupe-feedback'.label -ne '已复制' -or $copied.loupe.label -ne $picker.label) {
            throw 'Color copy did not preserve the sampled value and selection'
        }
        Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'f' } | Out-Null
    }
    'Physical coordinates, HEX/RGB switching and color copy feedback passed'
    $size = (Invoke-DeskTwillTool 'get_ui_tree').nodes.'selection-size'
    if ($size.label -ne '240 × 95 px') { throw "Unexpected drag size: $($size.label)" }
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'down' } | Out-Null
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'shift-down' } | Out-Null
    $moved = (Invoke-DeskTwillTool 'get_ui_tree').nodes.'selection-size'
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
    'Shortcut guide, selection adjustment and all six annotation shortcuts passed'
    $commands = (Invoke-DeskTwillTool 'list_app_commands').commands
    if ($commands.name -notcontains 'render_preview') { throw 'Missing preview command' }
    $preview = (Invoke-DeskTwillTool 'execute_app_command' @{ name = 'render_preview'; arguments = @{} }).result.output
    if ($preview.width -ne 1000 -or $preview.height -ne 680 -or
        (Get-Item -LiteralPath $preview.path).Length -lt 1024) { throw 'Invalid GPUI preview' }
    "GPUI preview $($preview.path)"
    Invoke-DeskTwillTool 'keyboard' @{ keystroke = 'f2' } | Out-Null
    if ((Invoke-DeskTwillTool 'get_ui_tree').nodes.loupe) { throw 'Loupe remained in scroll mode' }
    $manual = (Invoke-DeskTwillTool 'wait_for_element' @{ query = '手动滚动'; exact = $true; timeout_ms = 3000 }).element
    Invoke-DeskTwillTool 'click_element' @{ id = $manual.id } | Out-Null
    $panel = Wait-DeskTwillWindow 'panel' $true
    if ($panel.pid -ne $launcher.pid) { throw 'Unexpected panel owner' }
    Invoke-DeskTwillTool 'select_app' @{ target_id = $panel.target_id } | Out-Null
    if (-not (Invoke-DeskTwillTool 'get_ui_tree').nodes.'toggle-scroll') { throw 'No scroll controls' }
    'Scroll panel attached to the same process'
    Close-DeskTwillPopup 'panel'
    Invoke-DeskTwillTool 'select_app' @{ target_id = $overlay.target_id } | Out-Null
    Close-DeskTwillPopup 'overlay'
    $back = Wait-DeskTwillWindow 'launcher' $true
    if ($back.target_id -ne $launcher.target_id) { throw 'Launcher was replaced' }
    if (-not (Invoke-DeskTwillTool 'get_ui_tree').nodes.capture) { throw 'No launcher controls after Escape' }
    'MCP click, window selection, drag and Escape passed'
} finally {
    $requests.Close()
    if (-not $worker.WaitForExit(15000)) { $worker.Kill(); throw 'Worker did not exit' }
    $exit = $worker.ExitCode
    $worker.Dispose()
}
if ($exit) { throw "MCP worker failed with exit code $exit" }
if (Get-Process -Id $launcher.pid -ErrorAction SilentlyContinue) { throw 'Fixture still running' }
