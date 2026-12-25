param(
    [Parameter(Mandatory)][string] $Executable,
    [Parameter(Mandatory)][string] $Evidence,
    [switch] $ConfirmHardware
)
$ErrorActionPreference = 'Stop'
if (!$ConfirmHardware) { throw 'This test requires authorization to write and restore physical brightness.' }
Add-Type -Path (Join-Path $PSScriptRoot 'DesktopNative.cs'), (Join-Path $PSScriptRoot 'HardwareGuard.cs')
if ([DesktopNative]::IsSimulator((Resolve-Path $Executable).Path)) { throw 'Use the production Release build for the hardware verification.' }
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing.Common
[void][DesktopNative]::SetThreadDpiAwarenessContext([IntPtr](-4))
$zero = [IntPtr]::Zero
$Evidence = [IO.Path]::GetFullPath($Evidence)
New-Item -ItemType Directory -Force $Evidence | Out-Null
if ([DesktopNative]::FindWindow('TrayBrightness.Receiver', $null) -ne $zero) { throw 'Close the existing TrayBrightness instance before this test.' }
if (Get-Process | Where-Object ProcessName -Match 'Twinkle|LumaTray|Monitorian|ClickMonitorDDC|BrightnessSlider') { throw 'Another brightness program appears to be running.' }
$displays = @(Get-CimInstance -Namespace root/wmi -ClassName WmiMonitorID | Where-Object Active | ForEach-Object {
    -join ($_.UserFriendlyName | Where-Object { $_ -ne 0 } | ForEach-Object { [char]$_ })
})
if ($displays.Count -ne 1 -or $displays[0] -ne 'N50PRO V') { throw 'The test is scoped to the single active N50PRO V.' }

$cursor = [DesktopNative+Point]::new(0, 0)
[void][DesktopNative]::GetCursorPos([ref]$cursor)
$guard = [HardwareGuard]::new()
$result = [ordered]@{ Device = $displays[0]; Started = (Get-Date -Format o); WheelSent = $false }
$process = $null
$main = $zero
$before = $null
$observed = $null
$expected = $null
try {
    $before = $guard.Read()
    $result.Baseline = $before
    if ($before.Maximum -ne 100 -or $before.Raw -lt 4 -or $before.Raw -gt 96) { throw 'The baseline or VCP range is outside the authorized small-step condition.' }
    $expected = if ($before.Raw -gt 90) { $before.Raw - 2 } else { $before.Raw + 2 }
    $result.Expected = $expected
    $process = Start-Process -FilePath (Resolve-Path $Executable) -PassThru
    Start-Sleep -Milliseconds 700
    $main = [DesktopNative]::FindProcessWindow('TrayBrightness.Receiver', $process.Id)
    if ($main -eq $zero) { throw 'The production receiver window did not start.' }
    $osd = [DesktopNative]::FindProcessWindow('TrayBrightness.Osd', $process.Id)
    if ($osd -eq $zero) { throw 'The production OSD window was not created.' }
    $icon = [DesktopNative]::IconRect($main)
    $tray = [DesktopNative]::FindWindow('Shell_TrayWnd', $null)
    $root = [Windows.Automation.AutomationElement]::FromHandle($tray)
    $filter = [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ControlTypeProperty, [Windows.Automation.ControlType]::Button)
    $overflow = $root.FindAll([Windows.Automation.TreeScope]::Descendants, $filter) |
        Where-Object { $_.Current.Name -match 'hidden icons|隐藏.*图标|隱藏.*圖示' } | Select-Object -First 1
    if ($overflow -and $overflow.Current.BoundingRectangle.Contains([double]$icon.X, [double]$icon.Y)) {
        [DesktopNative]::Move($icon.X, $icon.Y)
        [DesktopNative]::Click($false)
        Start-Sleep -Milliseconds 250
        $icon = [DesktopNative]::IconRect($main)
        if ($overflow.Current.BoundingRectangle.Contains([double]$icon.X, [double]$icon.Y)) { throw 'The icon is still hidden by the overflow button.' }
    }
    $result.IconRoot = [DesktopNative]::RootClass($icon.X, $icon.Y)
    $result.IconRect = $icon.ToString()
    if ($result.IconRoot -notin 'Shell_TrayWnd','Shell_SecondaryTrayWnd','NotifyIconOverflowWindow','TopLevelWindowForOverflowXamlIsland') { throw 'The icon is not visible on a Shell tray surface.' }
    [DesktopNative]::Move($icon.X, $icon.Y)
    Start-Sleep -Milliseconds 220
    $stable = $guard.Read()
    $result.BeforeInput = $stable
    if ($stable.Raw -ne $before.Raw -or $stable.Maximum -ne $before.Maximum) { throw 'Brightness changed before the wheel input.' }
    if (([DesktopNative]::IconRect($main)).ToString() -ne $icon.ToString()) { throw 'The icon moved before the test.' }
    $foreground = [DesktopNative]::GetForegroundWindow()
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $result.WheelSent = $true
    [DesktopNative]::Wheel($(if ($expected -gt $before.Raw) { 120 } else { -120 }), $false)
    do {
        if ([DesktopNative]::IsWindowVisible($osd)) {
            $result.OsdVisiblePollMs = $clock.Elapsed.TotalMilliseconds
            break
        }
        Start-Sleep -Milliseconds 5
    } while ($clock.ElapsedMilliseconds -lt 180)
    $result.ForegroundUnchanged = [DesktopNative]::GetForegroundWindow() -eq $foreground
    $remaining = 550 - $clock.ElapsedMilliseconds
    if ($remaining -gt 0) { Start-Sleep -Milliseconds $remaining }
    $observed = $guard.Read()
    $result.AfterInput = $observed
    $result.WheelToExternalReadMs = $clock.Elapsed.TotalMilliseconds
    if ([DesktopNative]::IsWindowVisible($osd)) {
        $bounds = [DesktopNative]::Bounds($osd)
        $bitmap = [Drawing.Bitmap]::new(($bounds.Right - $bounds.Left), ($bounds.Bottom - $bounds.Top))
        $graphics = [Drawing.Graphics]::FromImage($bitmap)
        try {
            $graphics.CopyFromScreen($bounds.Left, $bounds.Top, 0, 0, $bitmap.Size)
            $bitmap.Save((Join-Path $Evidence 'OSD-N50PRO.png'), [Drawing.Imaging.ImageFormat]::Png)
        } finally { $graphics.Dispose(); $bitmap.Dispose() }
    }
    if ($observed.Raw -ne $expected -or $observed.Maximum -ne $before.Maximum) { throw 'External read-back did not see the expected setting.' }
    if (!$result.OsdVisiblePollMs -or !$result.ForegroundUnchanged) { throw 'OSD visibility or foreground check failed.' }
} catch {
    $result.TestError = $_.Exception.Message
} finally {
    try {
        if ($main -ne $zero) {
            [void][DesktopNative]::PostMessage($main, 0x10, $zero, $zero)
            $result.AppExited = $process.WaitForExit(15000)
        }
        if ($result.WheelSent) {
            if (!$result.AppExited) { throw 'The application is still waiting on the driver; restoration was stopped.' }
            if ($observed -and ($observed.Raw -notin $before.Raw, $expected -or $observed.Maximum -ne $before.Maximum)) {
                throw 'The post-adjustment value was unexpected; restoration was stopped.'
            }
            $current = $guard.Read()
            $result.BeforeRestore = $current
            if ($current.Raw -eq $before.Raw -and $current.Maximum -eq $before.Maximum) {
                $result.Restore = 'Already at baseline'
            } else {
                $result.RestoreWriteMs = $guard.RestoreIfExpected($expected, $before)
                $result.Restore = 'Wrote original raw value'
            }
            $result.AfterRestore = $guard.Read()
            $result.Restored = $result.AfterRestore.Raw -eq $before.Raw -and $result.AfterRestore.Maximum -eq $before.Maximum
            if (!$result.Restored) { throw 'Restoration could not be verified.' }
        }
    } catch { $result.RestoreError = $_.Exception.Message }
    $guard.Dispose()
    [DesktopNative]::Move($cursor.X, $cursor.Y)
    $result | ConvertTo-Json -Depth 5 | Tee-Object -FilePath (Join-Path $Evidence 'hardware.json')
}
if ($result.TestError -or $result.RestoreError) { exit 1 }
