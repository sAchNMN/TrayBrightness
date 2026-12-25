param(
    [Parameter(Mandatory)][string] $Executable,
    [Parameter(Mandatory)][string] $Evidence
)
$ErrorActionPreference = 'Stop'
Add-Type -Path (Join-Path $PSScriptRoot 'DesktopNative.cs')
if (![DesktopNative]::IsSimulator((Resolve-Path $Executable).Path)) { throw 'Use the desktop-test build. This script must not launch the physical monitor backend.' }
[void][DesktopNative]::SetThreadDpiAwarenessContext([IntPtr](-4))
$zero = [IntPtr]::Zero
$Evidence = [IO.Path]::GetFullPath($Evidence)
New-Item -ItemType Directory -Force $Evidence | Out-Null
$work = Join-Path $env:TEMP ('traybrightness-browser-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
$profile = Join-Path $work 'profile'
$page = Join-Path $work 'wheel.html'
$trace = Join-Path $Evidence 'browser-trace.tsv'
@'
<!doctype html><meta charset="utf-8"><title>TrayBrightness wheel verification</title>
<body style="height:400vh"><h1>TrayBrightness wheel verification</h1><script>
window.wheels = 0;
addEventListener('wheel', () => ++window.wheels, {passive: true});
</script>
'@ | Set-Content -Encoding utf8 -LiteralPath $page

function Wait-For([scriptblock] $condition) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    do {
        if (& $condition) { return $true }
        Start-Sleep -Milliseconds 30
    } while ($clock.ElapsedMilliseconds -lt 4000)
    return $false
}

function Page-Sample {
    ++$script:requestId
    $payload = '{"id":' + $script:requestId + ',"method":"Runtime.evaluate","params":{"expression":"JSON.stringify({y:scrollY,wheels:window.wheels})","returnByValue":true}}'
    $cancel = [Threading.CancellationTokenSource]::new(5000)
    try {
        $send = [ArraySegment[byte]]::new([Text.Encoding]::UTF8.GetBytes($payload))
        [void]$socket.SendAsync($send, [Net.WebSockets.WebSocketMessageType]::Text, $true, $cancel.Token).GetAwaiter().GetResult()
        $bytes = [byte[]]::new(8192)
        $segment = [ArraySegment[byte]]::new($bytes)
        do {
            $message = $socket.ReceiveAsync($segment, $cancel.Token).GetAwaiter().GetResult()
            $response = [Text.Encoding]::UTF8.GetString($bytes, 0, $message.Count) | ConvertFrom-Json
        } while ($response.id -ne $script:requestId)
        return ($response.result.result.value | ConvertFrom-Json)
    } finally { $cancel.Dispose() }
}

$edgePath = Join-Path ${env:ProgramFiles(x86)} 'Microsoft/Edge/Application/msedge.exe'
$url = [Uri]::new($page).AbsoluteUri
$cursor = [DesktopNative+Point]::new(0, 0)
[void][DesktopNative]::GetCursorPos([ref]$cursor)
$edge = $null
$app = $null
$socket = $null
$script:requestId = 0
try {
    $edge = Start-Process -FilePath $edgePath -ArgumentList @('--no-first-run','--disable-background-networking','--disable-extensions','--remote-debugging-port=0',('--user-data-dir="' + $profile + '"'),('--app="' + $url + '"')) -PassThru
    $app = Start-Process -FilePath (Resolve-Path $Executable) -ArgumentList ('"' + $trace + '"') -PassThru
    $portFile = Join-Path $profile 'DevToolsActivePort'
    if (!(Wait-For { Test-Path $portFile })) { throw 'The disposable Edge profile did not start its local test endpoint.' }
    $port = (Get-Content -LiteralPath $portFile)[0]
    $pageInfo = (Invoke-RestMethod -Uri "http://127.0.0.1:$port/json/list" -TimeoutSec 5) | Where-Object url -eq $url | Select-Object -First 1
    if (!$pageInfo) { throw 'The local test page was not found.' }
    $socket = [Net.WebSockets.ClientWebSocket]::new()
    $cancel = [Threading.CancellationTokenSource]::new(5000)
    try { [void]$socket.ConnectAsync([Uri]$pageInfo.webSocketDebuggerUrl, $cancel.Token).GetAwaiter().GetResult() } finally { $cancel.Dispose() }
    $receiver = [DesktopNative]::FindProcessWindow('TrayBrightness.Test.Receiver', $app.Id)
    $browser = [DesktopNative]::FindProcessWindow('Chrome_WidgetWin_1', $edge.Id)
    if ($receiver -eq $zero -or $browser -eq $zero) { throw 'The isolated browser or test application window was not found.' }
    $osd = [DesktopNative]::FindProcessWindow('TrayBrightness.Osd', $app.Id)
    $panel = [DesktopNative]::FindProcessWindow('TrayBrightness.Panel', $app.Id)
    $icon = [DesktopNative]::IconRect($receiver)
    if ([DesktopNative]::RootClass($icon.X, $icon.Y) -ne 'Shell_TrayWnd') { throw 'This test requires the simulated icon visible on the main tray.' }
    [void][DesktopNative]::SetForegroundWindow($browser)
    $bounds = [DesktopNative]::Bounds($browser)
    [DesktopNative]::Move($bounds.X, $bounds.Y)
    [DesktopNative]::Click($false)
    if (![DesktopNative]::IsWindowVisible($browser)) { throw 'The browser did not become visible.' }
    $baseline = Page-Sample
    [DesktopNative]::Wheel(-120, $false)
    Start-Sleep -Milliseconds 350
    $outside = Page-Sample
    if ($outside.y -le $baseline.y -or $outside.wheels -le $baseline.wheels) { throw 'The browser did not receive the off-icon wheel control sample.' }
    if ([DesktopNative]::IsWindowVisible($osd)) { throw 'The off-icon wheel opened the OSD.' }
    [DesktopNative]::Move($icon.X, $icon.Y)
    Start-Sleep -Milliseconds 170
    [DesktopNative]::Wheel(-120, $false)
    if (!(Wait-For { [DesktopNative]::IsWindowVisible($osd) })) { throw 'The main tray wheel missed the OSD.' }
    $foreground = [DesktopNative]::GetForegroundWindow() -eq $browser
    Start-Sleep -Milliseconds 300
    $inside = Page-Sample
    if (!$foreground -or $inside.y -ne $outside.y -or $inside.wheels -ne $outside.wheels) { throw 'In-icon wheel changed browser focus or page scroll.' }
    [DesktopNative]::Click($false)
    if (!(Wait-For { [DesktopNative]::IsWindowVisible($panel) })) { throw 'First icon click did not open the slider.' }
    Start-Sleep -Milliseconds 450
    [DesktopNative]::Click($false)
    if (!(Wait-For { ![DesktopNative]::IsWindowVisible($panel) })) { throw 'Second icon click did not close the slider.' }
    Start-Sleep -Milliseconds 450
    [DesktopNative]::Click($false)
    if (!(Wait-For { [DesktopNative]::IsWindowVisible($panel) })) { throw 'Third icon click did not open the slider.' }
    [DesktopNative]::Move($bounds.X, $bounds.Y)
    [DesktopNative]::Click($false)
    if (!(Wait-For { ![DesktopNative]::IsWindowVisible($panel) })) { throw 'Clicking another window did not close the slider.' }
    [pscustomobject]@{
        Baseline = $baseline; OutsideIcon = $outside; InsideIcon = $inside
        BrowserForegroundUnchanged = $foreground; ClickTogglePassed = $true; ExternalClickDismissed = $true
    } | ConvertTo-Json -Depth 4 | Tee-Object -FilePath (Join-Path $Evidence 'browser.json')
} finally {
    if ($socket) { $socket.Dispose() }
    if ($app -and !$app.HasExited) {
        $receiver = [DesktopNative]::FindProcessWindow('TrayBrightness.Test.Receiver', $app.Id)
        if ($receiver -ne $zero) { [void][DesktopNative]::PostMessage($receiver, 0x10, $zero, $zero); [void]$app.WaitForExit(4000) }
    }
    if ($edge -and !$edge.HasExited) {
        $browser = [DesktopNative]::FindProcessWindow('Chrome_WidgetWin_1', $edge.Id)
        if ($browser -ne $zero) { [void][DesktopNative]::PostMessage($browser, 0x10, $zero, $zero); [void]$edge.WaitForExit(4000) }
    }
    [DesktopNative]::Move($cursor.X, $cursor.Y)
    $resolved = (Resolve-Path -LiteralPath $work).Path
    $parent = (Resolve-Path -LiteralPath $env:TEMP).Path
    if ((Split-Path -Parent $resolved) -eq $parent -and (Split-Path -Leaf $resolved) -like 'traybrightness-browser-*' -and (!$edge -or $edge.HasExited)) {
        Remove-Item -LiteralPath $resolved -Recurse -ErrorAction SilentlyContinue
    }
}
