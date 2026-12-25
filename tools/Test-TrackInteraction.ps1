param(
    [string] $Executable,
    [string] $Evidence
)
$ErrorActionPreference = 'Stop'
Add-Type -Path (Join-Path $PSScriptRoot 'DesktopNative.cs'), (Join-Path $PSScriptRoot 'FirstWheelNative.cs')
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class TrackTest {
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr FindWindowEx(IntPtr parent, IntPtr child, string type, string title);
    public static IntPtr FindTrackbar(IntPtr parent) {
        return FindWindowEx(parent, IntPtr.Zero, "msctls_trackbar32", null);
    }
    [DllImport("user32.dll")] static extern int GetSystemMetrics(int index);
    [DllImport("user32.dll")] static extern void mouse_event(uint flags, uint x, uint y, uint data, UIntPtr extra);
    public static void Move(int x, int y) {
        uint nx = (uint)(((x - GetSystemMetrics(76)) * 65536L + 32768) / GetSystemMetrics(78));
        uint ny = (uint)(((y - GetSystemMetrics(77)) * 65536L + 32768) / GetSystemMetrics(79));
        mouse_event(0xe001, nx, ny, 0, UIntPtr.Zero);
    }
}
'@
[void][DesktopNative]::SetThreadDpiAwarenessContext([IntPtr](-4))
$exe = (Resolve-Path -LiteralPath $Executable).Path
if (![DesktopNative]::IsSimulator($exe)) { throw 'Use an independently built desktop-test executable.' }
$zero = [IntPtr]::Zero
foreach ($class in 'TrayBrightness.Receiver', 'TrayBrightness.Test.Receiver') {
    if ([DesktopNative]::FindWindow($class, $null) -ne $zero) { throw 'Another TrayBrightness instance is active.' }
}
$Evidence = [IO.Path]::GetFullPath($Evidence)
[void][IO.Directory]::CreateDirectory($Evidence)
$trace = Join-Path $Evidence 'desktop-test.tsv'
$cursor = [DesktopNative+Point]::new(0, 0)
[void][DesktopNative]::GetCursorPos([ref]$cursor)
$process = Start-Process -FilePath $exe -ArgumentList ('"' + $trace + '"') -PassThru
$owner = $zero
$buttonDown = $false
$results = [Collections.Generic.List[string]]::new()

function Wait-Until([scriptblock] $test, [int] $ms = 850) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    do {
        if (& $test) { return $true }
        Start-Sleep -Milliseconds 10
    } while ($clock.ElapsedMilliseconds -lt $ms)
    return $false
}

function Assert-Track($condition, [string] $description) {
    if (!$condition) { throw $description }
    $results.Add($description)
    Write-Host "PASS $description"
}

function Value {
    return [int]([FirstWheelNative]::Message($owner, 0x801f, 0) -band 255) - 1
}

function Assert-Value([int] $expected, [string] $description) {
    Assert-Track (Wait-Until { (Value) -eq $expected }) "$description ($expected%; observed $(Value)%)"
}

function Track-Bounds([IntPtr] $window, [int] $left, [int] $right) {
    $bounds = [DesktopNative]::Bounds($window)
    $dpi = [DesktopNative]::GetDpiForWindow($window)
    return @(
        ($bounds.Left + [int][Math]::Floor(($left * $dpi + 48) / 96)),
        ($bounds.Right - [int][Math]::Floor(($right * $dpi + 48) / 96)),
        $bounds.Y
    )
}

function Point-At($bounds, [int] $percent) {
    $x = $bounds[0] + [int][Math]::Round(($bounds[1] - $bounds[0]) * $percent / 100)
    $y = $bounds[2]
    [TrackTest]::Move($x, $y)
    Start-Sleep -Milliseconds 25
    $point = [DesktopNative+Point]::new(0, 0)
    [void][DesktopNative]::GetCursorPos([ref]$point)
    if ($point.X -ne $x -or $point.Y -ne $y) { throw "Cursor did not reach ($x, $y). Observed ($($point.X), $($point.Y))." }
}

function Button([bool] $pressed) {
    $script:buttonDown = $pressed
    [DesktopNative]::Button($false, $pressed)
}

function Go-ToIcon {
    $icon = [DesktopNative]::IconRect($owner)
    if ($chevron -and $chevron.Contains([double]$icon.X, [double]$icon.Y)) {
        [DesktopNative]::Move($icon.X, $icon.Y)
        [DesktopNative]::Click($false)
        Start-Sleep -Milliseconds 230
        $icon = [DesktopNative]::IconRect($owner)
    }
    if ($chevron -and $chevron.Contains([double]$icon.X, [double]$icon.Y)) { throw 'The simulator icon stayed hidden.' }
    [DesktopNative]::Move($icon.X, $icon.Y)
    Start-Sleep -Milliseconds 150
}

function Show-Osd {
    Go-ToIcon
    $foreground = [DesktopNative]::GetForegroundWindow()
    [DesktopNative]::Wheel($(if ((Value) -ge 99) { -120 } else { 120 }), $false)
    Assert-Track (Wait-Until { [DesktopNative]::IsWindowVisible($osd) }) 'Tray wheel opened the OSD'
    return $foreground
}

try {
    if (!(Wait-Until { [DesktopNative]::FindProcessWindow('TrayBrightness.Test.Receiver', $process.Id) -ne $zero } 3500)) {
        throw 'The test process did not create its own receiver.'
    }
    $owner = [DesktopNative]::FindProcessWindow('TrayBrightness.Test.Receiver', $process.Id)
    $osd = [DesktopNative]::FindProcessWindow('TrayBrightness.Osd', $process.Id)
    $track = [DesktopNative]::FindProcessWindow('TrayBrightness.OsdTrack', $process.Id)
    $panel = [DesktopNative]::FindProcessWindow('TrayBrightness.Panel', $process.Id)
    if ($osd -eq $zero -or $track -eq $zero -or $panel -eq $zero) { throw 'The test process did not create its own windows.' }
    $tray = [Windows.Automation.AutomationElement]::FromHandle([DesktopNative]::FindWindow('Shell_TrayWnd', $null))
    $filter = [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ControlTypeProperty, [Windows.Automation.ControlType]::Button)
    $overflow = $tray.FindAll([Windows.Automation.TreeScope]::Descendants, $filter) | Where-Object {
        $_.Current.Name -match 'hidden icons|隐藏.*图标|隱藏.*圖示'
    } | Select-Object -First 1
    $chevron = if ($overflow) { $overflow.Current.BoundingRectangle } else { $null }

    $foreground = Show-Osd
    $foregroundId = [uint32]0
    [void][DesktopNative]::GetWindowThreadProcessId($foreground, [ref]$foregroundId)
    Assert-Track ($foregroundId -ne 0 -and $foregroundId -ne $process.Id) 'OSD runs with another process in the foreground'
    $bounds = Track-Bounds $osd 48 68
    $window = [DesktopNative]::Bounds($osd)
    $center = [DesktopNative+Point]::new([int](($bounds[0] + $bounds[1]) / 2), $bounds[2])
    Assert-Track ([DesktopNative]::WindowFromPoint($center) -eq $track) 'OSD track receives hit tests'
    $outside = [DesktopNative]::WindowFromPoint([DesktopNative+Point]::new($window.Left + 5, $bounds[2]))
    Assert-Track ($outside -ne $osd -and $outside -ne $track) 'Outside OSD track passes hit tests through'
    foreach ($value in 0,25,50,75,100) {
        Point-At $bounds $value
        [DesktopNative]::Click($false)
        Assert-Value $value 'OSD click goes directly to the target'
    }
    Point-At $bounds 75
    Button $true
    Assert-Value 75 'OSD drag updates on press'
    Start-Sleep -Milliseconds 1350
    Assert-Track ([DesktopNative]::IsWindowVisible($osd)) 'OSD stays visible past the deadline while held'
    [DesktopNative]::Move(($window.Left - 55), ($bounds[2] - 55))
    Assert-Value 0 'OSD drag outside the window clamps to the left end'
    [DesktopNative]::Move(($window.Right + 55), ($bounds[2] - 55))
    Assert-Value 100 'Reversing OSD drag outside the window clamps to the right end'
    Point-At $bounds 50
    Button $false
    Assert-Value 50 'OSD release commits the last position'
    Assert-Track ([DesktopNative]::GetForegroundWindow() -eq $foreground) 'OSD press, drag and release keep foreground focus'
    Start-Sleep -Milliseconds 700
    Assert-Track ([DesktopNative]::IsWindowVisible($osd)) 'OSD resumes its timeout after release'
    Assert-Track (Wait-Until { ![DesktopNative]::IsWindowVisible($osd) } 700) 'OSD hides after the release timeout'

    $null = Show-Osd
    Point-At $bounds 25
    Button $true
    Assert-Value 25 'OSD starts a second drag'
    [void][FirstWheelNative]::Message($track, 0x1f, 0)
    Point-At $bounds 75
    Button $false
    Assert-Value 25 'Cancelled OSD drag ignores later movement and release'
    Assert-Track (Wait-Until { ![DesktopNative]::IsWindowVisible($osd) } 1700) 'OSD hides after cancellation'

    $null = Show-Osd
    Point-At $bounds 75
    Button $true
    Assert-Value 75 'OSD captures a third drag'
    [void][FirstWheelNative]::Message($track, 0x215, 0)
    Point-At $bounds 25
    Button $false
    Assert-Value 75 'OSD ignores follow-up input after an injected capture-loss notification'

    $null = Show-Osd
    Go-ToIcon
    [DesktopNative]::Click($false)
    Assert-Track (Wait-Until { [DesktopNative]::IsWindowVisible($panel) -and ![DesktopNative]::IsWindowVisible($osd) }) 'Opening the panel hides the OSD'
    $slider = [TrackTest]::FindTrackbar($panel)
    Assert-Track ($slider -ne $zero) 'Panel uses the native Trackbar class'
    $bounds = Track-Bounds $slider 12 12
    foreach ($value in 0,25,50,75,100) {
        Point-At $bounds $value
        [DesktopNative]::Click($false)
        Assert-Value $value 'Panel click goes directly to the target'
    }
    Point-At $bounds 75
    Button $true
    Point-At $bounds 25
    Assert-Value 25 'Panel drag tracks in reverse'
    Point-At $bounds 50
    Button $false
    Assert-Value 50 'Panel release commits the last position'
    [DesktopNative]::Key(0x27)
    Assert-Value 52 'Native Right key still moves two points'
    [DesktopNative]::Key(0x25)
    Assert-Value 50 'Native Left key still moves two points'
    [DesktopNative]::Wheel(120, $false)
    Assert-Track (Wait-Until { (Value) -ne 50 }) 'Wheel over the native Trackbar updates the panel'
    $value = Value
    Go-ToIcon
    [DesktopNative]::Wheel(120, $false)
    $expected = [Math]::Min(100, $value + 2)
    Assert-Value $expected 'Tray wheel while the panel is visible updates its value'
    Start-Sleep -Milliseconds 550
    Assert-Track (![DesktopNative]::IsWindowVisible($osd)) 'Panel actions and readback leave the OSD hidden'
    [DesktopNative]::Key(0x1b)
    Assert-Track (Wait-Until { ![DesktopNative]::IsWindowVisible($panel) }) 'Esc still dismisses the panel'
    [void][FirstWheelNative]::Message($owner, 0x801e, 0)
    $reads = @(Import-Csv -Delimiter "`t" -LiteralPath $trace | Where-Object event -eq 'ddc-read')
    Assert-Track ($reads[-1].value -eq $expected) 'Final simulated hardware readback matches the panel target'
} finally {
    if ($buttonDown) { Button $false }
    if ($owner -ne $zero -and !$process.HasExited) {
        [void][DesktopNative]::PostMessage($owner, 0x10, $zero, $zero)
        [void]$process.WaitForExit(5000)
    }
    [DesktopNative]::Move($cursor.X, $cursor.Y)
    $results | Set-Content -Encoding utf8 -LiteralPath (Join-Path $Evidence 'checks.txt')
}
