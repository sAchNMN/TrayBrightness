param(
    [Parameter(Mandatory)][string] $Executable,
    [Parameter(Mandatory)][string] $Evidence
)
$ErrorActionPreference = 'Stop'
Add-Type -Path (Join-Path $PSScriptRoot 'DesktopNative.cs')
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
[void][DesktopNative]::SetThreadDpiAwarenessContext([IntPtr](-4))
$Executable = (Resolve-Path -LiteralPath $Executable).Path
if ([DesktopNative]::IsSimulator($Executable)) { throw 'Use the production Release executable.' }
$zero = [IntPtr]::Zero
if ([DesktopNative]::FindWindow('TrayBrightness.Receiver', $null) -ne $zero) { throw 'A production instance is already running.' }
$Evidence = [IO.Path]::GetFullPath($Evidence)
[void][IO.Directory]::CreateDirectory($Evidence)
$cursor = [DesktopNative+Point]::new(0, 0)
[void][DesktopNative]::GetCursorPos([ref]$cursor)
$process = Start-Process -FilePath $Executable -PassThru
$window = $zero
try {
    [DesktopNative]::Move(100, 160)
    Start-Sleep -Milliseconds 800
    $window = [DesktopNative]::FindProcessWindow('TrayBrightness.Receiver', $process.Id)
    $panel = [DesktopNative]::FindProcessWindow('TrayBrightness.Panel', $process.Id)
    $osd = [DesktopNative]::FindProcessWindow('TrayBrightness.Osd', $process.Id)
    if ($window -eq $zero -or [DesktopNative]::IconResult($window) -ne 0) { throw 'The production tray icon did not register.' }
    # Simulate only the Shell's selection notification. This opens the slider without moving it.
    [void][DesktopNative]::PostMessage($window, 0x8001, $zero, [IntPtr]0x10400)
    Start-Sleep -Milliseconds 250
    if (![DesktopNative]::IsWindowVisible($panel)) { throw 'The production slider did not open.' }
    [void][DesktopNative]::PostMessage($window, 0x8006, [IntPtr]1, $zero)
    Start-Sleep -Milliseconds 150
    if ([DesktopNative]::IsWindowVisible($panel) -or [DesktopNative]::IsWindowVisible($osd)) { throw 'A production window is still visible.' }
    $taskbar = [DesktopNative]::FindWindow('Shell_TrayWnd', $null)
    $root = [Windows.Automation.AutomationElement]::FromHandle($taskbar)
    $filter = [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ControlTypeProperty, [Windows.Automation.ControlType]::Button)
    $overflow = $root.FindAll([Windows.Automation.TreeScope]::Descendants, $filter) | Where-Object {
        $_.Current.Name -match 'hidden icons|隐藏.*图标|隱藏.*圖示'
    } | Select-Object -First 1
    $x = $y = -1
    if ($overflow) {
        $button = $overflow.Current.BoundingRectangle
        $x = [int]($button.X + $button.Width / 2)
        $y = [int]($button.Y + $button.Height / 2)
        $icon = [DesktopNative]::IconRect($window)
        if ([DesktopNative]::RootClass($icon.X, $icon.Y) -in 'TopLevelWindowForOverflowXamlIsland','NotifyIconOverflowWindow') {
            [DesktopNative]::Move($x, $y)
            [DesktopNative]::Click($false)
            Start-Sleep -Milliseconds 200
            $icon = [DesktopNative]::IconRect($window)
            if (!$button.Contains([double]$icon.X, [double]$icon.Y)) { throw 'The overflow did not collapse.' }
        }
    }
    [DesktopNative]::Move(100, 160)

    function Read-Io {
        $item = Get-CimInstance Win32_Process -Filter "ProcessId = $($process.Id)"
        $children = @(Get-CimInstance Win32_Process -Filter "ParentProcessId = $($process.Id)")
        return [pscustomobject]@{
            At = Get-Date -Format o
            ProcessId = $process.Id
            Threads = $item.ThreadCount
            ChildProcesses = $children.Count
            WriteOperations = $item.WriteOperationCount
            WriteBytes = $item.WriteTransferCount
            PanelVisible = [DesktopNative]::IsWindowVisible($panel)
            OsdVisible = [DesktopNative]::IsWindowVisible($osd)
        }
    }

    $before = Read-Io
    $before | ConvertTo-Json | Set-Content -Encoding utf8 (Join-Path $Evidence 'io-before.json')
    Write-Host "PID $($process.Id) slider opened and closed. Start 60 s settling, then 300 s sampling."
    pwsh -NoProfile -File (Join-Path $PSScriptRoot 'Measure-Idle.ps1') -ProcessId $process.Id -Output (Join-Path $Evidence 'idle.csv') `
        -TrayWindow ($window.ToInt64()) -PanelWindow ($panel.ToInt64()) -OsdWindow ($osd.ToInt64()) -ChevronX $x -ChevronY $y
    if ($LASTEXITCODE -ne 0) { throw 'Production sampling failed.' }
    $after = Read-Io
    $after | ConvertTo-Json | Set-Content -Encoding utf8 (Join-Path $Evidence 'io-after.json')
    if ($after.PanelVisible -or $after.OsdVisible) { throw 'Production UI became visible during sampling.' }
    Get-FileHash -Algorithm SHA256 -LiteralPath $Executable | ConvertTo-Json | Set-Content -Encoding utf8 (Join-Path $Evidence 'executable.json')
} finally {
    if ($window -ne $zero -and !$process.HasExited) {
        [void][DesktopNative]::PostMessage($window, 0x10, $zero, $zero)
        if (!$process.WaitForExit(15000)) { Write-Warning 'The driver did not return within 15 s of graceful exit.' }
    }
    [DesktopNative]::Move($cursor.X, $cursor.Y)
}
