param(
    [Parameter(Mandatory)][string] $Executable,
    [Parameter(Mandatory)][string] $Evidence,
    [ValidateRange(0,100)][int] $CycleCount = 100,
    [ValidateRange(0,3)][int] $StartupFailedOpens = 0,
    [switch] $KeepRunning
)
$ErrorActionPreference = 'Stop'
$Evidence = [IO.Path]::GetFullPath($Evidence)
New-Item -ItemType Directory -Force $Evidence | Out-Null
$trace = Join-Path $Evidence 'desktop-test.tsv'
$cases = [Collections.Generic.List[object]]::new()
Add-Type -Path (Join-Path $PSScriptRoot 'DesktopNative.cs')
if (![DesktopNative]::IsSimulator((Resolve-Path $Executable).Path)) { throw 'Use the desktop-test build. This script must not launch the physical monitor backend.' }
Add-Type -AssemblyName System.Drawing.Common
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
[void][DesktopNative]::SetThreadDpiAwarenessContext([IntPtr](-4))

function Wait-For([scriptblock]$Condition, [int]$Milliseconds = 1000) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    do {
        if (& $Condition) { return $true }
        Start-Sleep -Milliseconds 10
    } while ($clock.ElapsedMilliseconds -lt $Milliseconds)
    return $false
}

function Assert-That($condition, [string]$message) {
    if (!$condition) { throw $message }
}

function Case([string]$name, [scriptblock]$steps) {
    try {
        $result = & $steps
        $cases.Add([pscustomobject]@{ Name = $name; Pass = $true; Result = $result })
        Write-Host "$name passed: $result"
    } catch {
        $cases.Add([pscustomobject]@{ Name = $name; Pass = $false; Result = $_.Exception.Message })
        Write-Host "$name failed: $($_.Exception.Message)"
    }
}

function Capture([IntPtr]$window, [string]$name) {
    $rect = [DesktopNative]::Bounds($window)
    $bitmap = [Drawing.Bitmap]::new(($rect.Right - $rect.Left), ($rect.Bottom - $rect.Top))
    $graphics = [Drawing.Graphics]::FromImage($bitmap)
    try {
        $graphics.CopyFromScreen($rect.Left, $rect.Top, 0, 0, $bitmap.Size)
        $bitmap.Save((Join-Path $Evidence $name), [Drawing.Imaging.ImageFormat]::Png)
    } finally { $graphics.Dispose(); $bitmap.Dispose() }
}

function Overflow-Button {
    $tray = [DesktopNative]::FindWindow('Shell_TrayWnd', $null)
    $root = [Windows.Automation.AutomationElement]::FromHandle($tray)
    $filter = [Windows.Automation.PropertyCondition]::new(
        [Windows.Automation.AutomationElement]::ControlTypeProperty, [Windows.Automation.ControlType]::Button)
    $buttons = $root.FindAll([Windows.Automation.TreeScope]::Descendants, $filter)
    return $buttons | Where-Object { $_.Current.Name -match 'hidden icons|隐藏.*图标|隱藏.*圖示' } | Select-Object -First 1
}

function Open-Overflow {
    if ($script:chevron) {
        Hover-At ([int]($script:chevron.X + $script:chevron.Width / 2)) ([int]($script:chevron.Y + $script:chevron.Height / 2))
        [DesktopNative]::Click($false)
        Start-Sleep -Milliseconds 160
    }
}

function Hover-At([int]$x, [int]$y) {
    [DesktopNative]::Move($x, $y)
}

function At-Icon {
    $rect = [DesktopNative]::IconRect($main)
    if ($script:chevron -and $script:chevron.Contains([double]$rect.X, [double]$rect.Y)) {
        Open-Overflow
    }
    $ready = Wait-For {
        $candidate = [DesktopNative]::IconRect($main)
        (!$script:chevron -or !$script:chevron.Contains([double]$candidate.X, [double]$candidate.Y)) -and
            [DesktopNative]::RootClass($candidate.X, $candidate.Y) -in @(
                'Shell_TrayWnd', 'Shell_SecondaryTrayWnd', 'NotifyIconOverflowWindow', 'TopLevelWindowForOverflowXamlIsland')
    }
    Assert-That $ready 'The simulator icon is obscured or the Shell surface did not settle.'
    $rect = [DesktopNative]::IconRect($main)
    Hover-At $rect.X $rect.Y
    return $rect
}

function Off-Icon {
    Hover-At $script:awayX $script:awayY
}

function Update-Trace {
    [void][DesktopNative]::PostMessage($main, 0x801e, [IntPtr]::Zero, [IntPtr]::Zero)
    Start-Sleep -Milliseconds 50
    return Import-Csv -Delimiter "`t" -LiteralPath $trace
}

function Resources {
    $process.Refresh()
    [pscustomobject]@{
        Handles = $process.HandleCount
        Gdi = [DesktopNative]::GetGuiResources($process.Handle, 0)
        User = [DesktopNative]::GetGuiResources($process.Handle, 1)
        Private = $process.PrivateMemorySize64
    }
}

function Menu-Window {
    $candidate = [DesktopNative]::FindWindow('#32768', $null)
    $ownerId = [uint32]0
    [void][DesktopNative]::GetWindowThreadProcessId($candidate, [ref]$ownerId)
    if ($ownerId -eq $process.Id -and [DesktopNative]::IsWindowVisible($candidate)) { return $candidate }
    return [IntPtr]::Zero
}

$original = [DesktopNative+Point]::new(0, 0)
[void][DesktopNative]::GetCursorPos([ref]$original)
$zero = [IntPtr]::Zero
foreach ($class in 'TrayBrightness.Receiver', 'TrayBrightness.Test.Receiver') {
    if ([DesktopNative]::FindWindow($class, $null) -ne $zero) { throw 'Another TrayBrightness instance is active.' }
}
$process = Start-Process -FilePath (Resolve-Path $Executable) -ArgumentList ('"' + $trace + '" ' + $StartupFailedOpens) -PassThru -WindowStyle Hidden
try {
    $main = $zero
    $exists = Wait-For {
        [DesktopNative]::FindProcessWindow('TrayBrightness.Test.Receiver', $process.Id) -ne $zero
    } 5000
    Assert-That $exists 'The receiver window did not open.'
    $main = [DesktopNative]::FindProcessWindow('TrayBrightness.Test.Receiver', $process.Id)
    Assert-That (Wait-For { [DesktopNative]::FindProcessWindow('TrayBrightness.OsdTrack', $process.Id) -ne $zero } 3000) 'The OSD track window was not created.'
    $osd = [DesktopNative]::FindProcessWindow('TrayBrightness.Osd', $process.Id)
    $panel = [DesktopNative]::FindProcessWindow('TrayBrightness.Panel', $process.Id)
    $script:awayX = 100
    $script:awayY = 160

    $overflow = Overflow-Button
    $script:chevron = if ($overflow) { $overflow.Current.BoundingRectangle } else { $null }
    if ($StartupFailedOpens -gt 0) {
        Case 'synthetic-monitor-not-ready-at-startup' {
            Assert-That (Wait-For { @(Update-Trace | Where-Object event -eq 'ddc-read').Count -ge 1 } 5000) 'The monitor did not recover at startup.'
            $rows = @(Update-Trace)
            Assert-That (@($rows | Where-Object event -eq 'open-failed').Count -eq $StartupFailedOpens) 'The configured startup failures did not occur.'
            Assert-That (@($rows | Where-Object event -eq 'open').Count -eq ($StartupFailedOpens + 1)) 'The startup probe did not stop at the first success.'
            "$StartupFailedOpens failed opens followed by one successful read"
        }
    }
    $icon = At-Icon
    $trayRoot = [DesktopNative]::RootClass($icon.X, $icon.Y)
    Write-Host "Icon rect $icon, root $trayRoot"
    $result = [ordered]@{
        ProcessId = $process.Id
        IconRectangle = $icon.ToString()
        IconRoot = [DesktopNative]::RootClass($icon.X, $icon.Y)
        Dpi = [DesktopNative]::GetDpiForWindow($main)
    }

    Case 'second-instance' {
        $other = Start-Process -FilePath (Resolve-Path $Executable) -PassThru -WindowStyle Hidden
        Assert-That ($other.WaitForExit(2000)) 'Second instance did not exit.'
        Assert-That ($other.ExitCode -eq 0) 'Second instance returned an error.'
    }

    Case 'wheel-osd-focus-and-track-hit-test' {
        Off-Icon
        [DesktopNative]::Wheel(120, $false)
        Start-Sleep -Milliseconds 80
        Assert-That (![DesktopNative]::IsWindowVisible($osd)) 'Off-icon wheel opened OSD.'
        $null = At-Icon
        Start-Sleep -Milliseconds 140
        [DesktopNative]::Wheel(120, $true)
        Start-Sleep -Milliseconds 80
        Assert-That (![DesktopNative]::IsWindowVisible($osd)) 'Horizontal wheel opened OSD.'
        Off-Icon
        Start-Sleep -Milliseconds 75
        $null = At-Icon
        Start-Sleep -Milliseconds 140
        $initial = [DesktopNative]::GetForegroundWindow()
        [DesktopNative]::Wheel(120, $false)
        Assert-That (Wait-For { [DesktopNative]::IsWindowVisible($osd) }) 'Vertical wheel did not open the OSD.'
        Assert-That ([DesktopNative]::GetForegroundWindow() -eq $initial) 'OSD activated another foreground window.'
        Capture $osd 'OSD.png'
        $bounds = [DesktopNative]::Bounds($osd)
        $dpi = [DesktopNative]::GetDpiForWindow($osd)
        $inset = [int][Math]::Floor((8 * $dpi + 48) / 96)
        $track = [DesktopNative]::FindProcessWindow('TrayBrightness.OsdTrack', $process.Id)
        Assert-That ($track -ne $zero -and [DesktopNative]::WindowFromPoint([DesktopNative+Point]::new($bounds.X, $bounds.Y)) -eq $track) 'The OSD track did not accept hit testing.'
        $outside = [DesktopNative]::WindowFromPoint([DesktopNative+Point]::new($bounds.Left + $inset, $bounds.Y))
        Assert-That ($outside -ne $osd -and $outside -ne $track) 'The OSD intercepted input outside the track.'
        Off-Icon
        Assert-That (Wait-For { ![DesktopNative]::IsWindowVisible($osd) } 1600) 'OSD did not hide.'
        $rows = @(Update-Trace)
        Assert-That (@($rows | Where-Object event -eq 'input').Count -eq 1) 'Unexpected wheel count.'
        Assert-That (@($rows | Where-Object event -like 'hook-*')[-1].event -eq 'hook-off') 'Hover hook was not removed.'
        "dpi=$([DesktopNative]::GetDpiForWindow($osd)); rect=$bounds"
    }

    Case 'rapid-entry-20' {
        $before = @(Update-Trace | Where-Object event -eq 'input').Count
        for ($i = 0; $i -lt 20; ++$i) {
            Off-Icon
            Start-Sleep -Milliseconds 40
            $null = At-Icon
            [DesktopNative]::Wheel($(if ($i % 2) { -120 } else { 120 }), $false)
            Start-Sleep -Milliseconds 55
        }
        Off-Icon
        $accepted = @(Update-Trace | Where-Object event -eq 'input').Count - $before
        Assert-That ($accepted -eq 20) "First wheel lost $([Math]::Max(0, 20 - $accepted))/20 with no programmed motion-to-wheel delay; accepted $accepted."
        "$accepted/20"
    }

    Case 'rapid-entry-with-16ms' {
        $before = @(Update-Trace | Where-Object event -eq 'input').Count
        $delays = for ($i = 0; $i -lt 20; ++$i) {
            Off-Icon
            Start-Sleep -Milliseconds 35
            $null = At-Icon
            $interval = [Diagnostics.Stopwatch]::StartNew()
            while ($interval.Elapsed.TotalMilliseconds -lt 16) { [Threading.Thread]::SpinWait(20) }
            $interval.Elapsed.TotalMilliseconds
            [DesktopNative]::Wheel($(if ($i % 2) { -120 } else { 120 }), $false)
            Start-Sleep -Milliseconds 50
        }
        Off-Icon
        $accepted = @(Update-Trace | Where-Object event -eq 'input').Count - $before
        $result.RapidWithDelay = [ordered]@{ Accepted = $accepted; Attempts = 20; IntervalMs = $delays }
        Assert-That ($accepted -eq 20) "Only $accepted/20 inputs were accepted with 16 ms programmed delay."
        "$accepted/20"
    }

    Case 'osd-new-input-extends-timeout' {
        $null = At-Icon
        Start-Sleep -Milliseconds 140
        [DesktopNative]::Wheel(120, $false)
        Assert-That (Wait-For { [DesktopNative]::IsWindowVisible($osd) }) 'First input did not open the OSD.'
        Start-Sleep -Milliseconds 800
        [DesktopNative]::Wheel(-120, $false)
        Off-Icon
        Start-Sleep -Milliseconds 520
        Assert-That ([DesktopNative]::IsWindowVisible($osd)) 'The first deadline hid the updated OSD.'
        Assert-That (Wait-For { ![DesktopNative]::IsWindowVisible($osd) } 1000) 'The updated OSD did not hide.'
    }

    Case 'warm-input-to-paint' {
        $null = At-Icon
        Start-Sleep -Milliseconds 170
        $before = @(Update-Trace | Where-Object event -eq 'paint').Count
        for ($i = 0; $i -lt 110; ++$i) {
            [DesktopNative]::Wheel($(if ($i % 2) { -120 } else { 120 }), $false)
            Start-Sleep -Milliseconds 32
        }
        Off-Icon
        $rows = @(Update-Trace | Where-Object event -eq 'paint')
        $warm = @($rows | Select-Object -Skip $before | ForEach-Object { [long]$_.duration_us / 1000.0 } | Sort-Object)
        Assert-That ($warm.Count -ge 100) "Only $($warm.Count) paint samples."
        $p95 = $warm[[Math]::Ceiling(0.95 * $warm.Count) - 1]
        $result.WarmSamples = $warm.Count
        $result.WarmP95Ms = $p95
        $result.ColdMs = [long]$rows[0].duration_us / 1000.0
        Assert-That ($p95 -le 16) "P95 $p95 ms exceeded 16 ms."
        "N=$($warm.Count); P95=$p95 ms; first=$($result.ColdMs) ms"
    }

    Case 'slider-click-key-drag-dismiss' {
        $null = At-Icon
        Start-Sleep -Milliseconds 100
        [DesktopNative]::Click($false)
        Assert-That (Wait-For { [DesktopNative]::IsWindowVisible($panel) }) 'Panel did not open.'
        $bounds = [DesktopNative]::Bounds($panel)
        Start-Sleep -Milliseconds 120
        Capture $panel '滑块.png'
        [DesktopNative]::Key(0x27)
        $dpi = [DesktopNative]::GetDpiForWindow($panel)
        $y = $bounds.Top + [int](44 * $dpi / 96)
        Hover-At ($bounds.Left + [int](67 * $dpi / 96)) $y
        [DesktopNative]::Button($false, $true)
        Hover-At ($bounds.Right - [int](35 * $dpi / 96)) $y
        Start-Sleep -Milliseconds 45
        [DesktopNative]::Button($false, $false)
        [DesktopNative]::Key(0x1b)
        Assert-That (Wait-For { ![DesktopNative]::IsWindowVisible($panel) }) 'Esc did not close the panel.'
        "dpi=$dpi; rect=$bounds"
    }

    Case 'osd-zero-and-hundred' {
        $null = At-Icon
        Start-Sleep -Milliseconds 150
        [DesktopNative]::Wheel(-6000, $false)
        Start-Sleep -Milliseconds 120
        $zeroPaint = @(Update-Trace | Where-Object event -eq 'paint')[-1]
        Assert-That ($zeroPaint.value -eq '0') 'The last painted value was not 0%.'
        Capture $osd 'OSD-0.png'
        [DesktopNative]::Wheel(6000, $false)
        Start-Sleep -Milliseconds 120
        $maxPaint = @(Update-Trace | Where-Object event -eq 'paint')[-1]
        Assert-That ($maxPaint.value -eq '100') 'The last painted value was not 100%.'
        Capture $osd 'OSD-100.png'
        [DesktopNative]::Wheel(-4800, $false)
        Off-Icon
        Assert-That (Wait-For { ![DesktopNative]::IsWindowVisible($osd) } 1600) 'Edge-case OSD did not hide.'
    }

    if ($CycleCount -gt 0) { Case 'menu-and-resource-cycles' {
        $checkpoints = [Collections.Generic.List[object]]::new()
        for ($i = 0; $i -lt $CycleCount; ++$i) {
            $null = At-Icon
            Start-Sleep -Milliseconds 28
            [DesktopNative]::Click($true)
            Assert-That (Wait-For { (Menu-Window) -ne $zero } 450) "Context menu failed at cycle $i."
            if ($i -eq 0) { Capture (Menu-Window) '菜单.png' }
            [DesktopNative]::Key(0x1b)
            Assert-That (Wait-For { (Menu-Window) -eq $zero } 450) "Menu did not close at cycle $i."
            $null = At-Icon
            [DesktopNative]::Click($false)
            Assert-That (Wait-For { [DesktopNative]::IsWindowVisible($panel) } 450) "Panel failed at cycle $i."
            [DesktopNative]::Key(0x1b)
            Assert-That (Wait-For { ![DesktopNative]::IsWindowVisible($panel) } 450) "Panel did not close at cycle $i."
            Off-Icon
            Start-Sleep -Milliseconds 24
            $null = At-Icon
            Start-Sleep -Milliseconds 55
            [DesktopNative]::Wheel($(if ($i % 2) { -120 } else { 120 }), $false)
            Assert-That (Wait-For { [DesktopNative]::IsWindowVisible($osd) } 450) "OSD failed at cycle $i."
            $null = At-Icon
            [DesktopNative]::Click($false)
            Assert-That (Wait-For { ![DesktopNative]::IsWindowVisible($osd) -and [DesktopNative]::IsWindowVisible($panel) } 450) "OSD did not yield to panel at cycle $i."
            [DesktopNative]::Key(0x1b)
            Assert-That (Wait-For { ![DesktopNative]::IsWindowVisible($panel) } 450) "Second panel did not close at cycle $i."
            Off-Icon
            if ($i -in 0, 24, 49, 74, ($CycleCount - 1)) {
                Start-Sleep -Milliseconds 450
                $checkpoints.Add([pscustomobject]@{ Cycles = $i + 1; Resources = Resources })
            }
        }
        $result.Cycles = $checkpoints
        $checkpoints | ConvertTo-Json -Depth 4 -Compress
    } }

    Case 'synthetic-topology-and-resume' {
        $before = @(Update-Trace | Where-Object event -eq 'open').Count
        foreach ($msg in 0x7e, 0x7e, 0x218) {
            [void][DesktopNative]::PostMessage($main, $msg, [IntPtr]18, $zero)
        }
        Start-Sleep -Milliseconds 750
        $after = @(Update-Trace | Where-Object event -eq 'open').Count
        Assert-That (($after - $before) -eq 1) "Expected one probe, saw $($after - $before)."
    }

    Case 'synthetic-suspend-disables-wheel-and-delays-probe' {
        Off-Icon
        Start-Sleep -Milliseconds 450
        $events = @('open', 'ddc-read', 'ddc-write', 'input', 'hook-on')
        $before = @(Update-Trace | Where-Object event -in $events).Count
        [void][DesktopNative]::PostMessage($main, 0x218, [IntPtr]4, $zero)
        [void][DesktopNative]::PostMessage($main, 0x7e, $zero, $zero)
        $null = At-Icon
        Start-Sleep -Milliseconds 150
        [DesktopNative]::Wheel(120, $false)
        Off-Icon
        Start-Sleep -Milliseconds 400
        $after = @(Update-Trace | Where-Object event -in $events).Count
        Assert-That ($before -eq $after) 'Input or device activity escaped while suspended.'
        [void][DesktopNative]::PostMessage($main, 0x218, [IntPtr]18, $zero)
        Start-Sleep -Milliseconds 650
        $resumed = @(Update-Trace | Where-Object event -in $events).Count
        Assert-That (($resumed - $before) -eq 2) "Expected an open and read after resume, got $($resumed - $before) events."
    }

    Case 'synthetic-delayed-monitor-reconnect' {
        $before = @(Update-Trace).Count
        Assert-That ([DesktopNative]::PostMessage($main, 0x8021, [IntPtr]2, $zero)) 'Could not queue failed opens.'
        [DesktopNative]::MonitorDeviceChange($main, 0x8004)
        [DesktopNative]::MonitorDeviceChange($main, 0x8000)
        $reconnected = Wait-For {
            @(Update-Trace | Select-Object -Skip $before | Where-Object event -eq 'ddc-read').Count -eq 1
        } 3500
        Assert-That $reconnected 'The monitor did not recover after two failed opens.'
        Start-Sleep -Milliseconds 2300
        $rows = @(Update-Trace | Select-Object -Skip $before)
        $opens = @($rows | Where-Object event -eq 'open')
        Assert-That ($opens.Count -eq 3) "Expected exactly three opens, got $($opens.Count)."
        Assert-That (@($rows | Where-Object event -eq 'open-failed').Count -eq 2) 'Expected two failed opens.'
        Assert-That (@($rows | Where-Object event -eq 'ddc-write').Count -eq 0) 'Reconnect unexpectedly wrote brightness.'
        $firstGap = ([long]$opens[1].at_us - [long]$opens[0].at_us) / 1000
        $secondGap = ([long]$opens[2].at_us - [long]$opens[1].at_us) / 1000
        Assert-That ($firstGap -ge 390 -and $secondGap -ge 990) 'Retry backoff did not increase as configured.'
        "2 failed opens, 1 successful open; gaps $firstGap ms and $secondGap ms"
    }

    Case 'synthetic-suspend-cancels-reconnect-backoff' {
        $before = @(Update-Trace).Count
        [void][DesktopNative]::PostMessage($main, 0x8021, [IntPtr]1, $zero)
        [void][DesktopNative]::PostMessage($main, 0x7e, $zero, $zero)
        $failed = Wait-For {
            @(Update-Trace | Select-Object -Skip $before | Where-Object event -eq 'open-failed').Count -eq 1
        } 1000
        Assert-That $failed 'No failed open occurred before suspension.'
        [void][DesktopNative]::PostMessage($main, 0x218, [IntPtr]4, $zero)
        Start-Sleep -Milliseconds 650
        $suspended = @(Update-Trace | Select-Object -Skip $before | Where-Object event -eq 'open')
        Assert-That ($suspended.Count -eq 1) 'A reconnect attempt escaped while suspended.'
        [void][DesktopNative]::PostMessage($main, 0x218, [IntPtr]18, $zero)
        Assert-That (Wait-For {
            @(Update-Trace | Select-Object -Skip $before | Where-Object event -eq 'ddc-read').Count -eq 1
        } 2000) 'Resume did not trigger a new successful read.'
    }

    Case 'synthetic-taskbar-created' {
        Off-Icon
        $message = [DesktopNative]::RegisterWindowMessage('TaskbarCreated')
        Assert-That ($message -ne 0) 'Could not register TaskbarCreated.'
        [void][DesktopNative]::PostMessage($main, $message, $zero, $zero)
        Start-Sleep -Milliseconds 250
        $null = At-Icon
        Start-Sleep -Milliseconds 120
        [DesktopNative]::Wheel(120, $false)
        Assert-That (Wait-For { [DesktopNative]::IsWindowVisible($osd) }) 'The recreated tray icon did not accept a scroll.'
        Off-Icon
        Assert-That (Wait-For { ![DesktopNative]::IsWindowVisible($osd) } 1600) 'OSD did not hide after tray recreation.'
    }

    if ($script:chevron -and $trayRoot -in @('NotifyIconOverflowWindow', 'TopLevelWindowForOverflowXamlIsland')) {
        Case 'collapsed-icon-ignores-wheel' {
            $icon = At-Icon
            $before = @(Update-Trace | Where-Object event -eq 'input').Count
            Hover-At ([int]($script:chevron.X + $script:chevron.Width / 2)) ([int]($script:chevron.Y + $script:chevron.Height / 2))
            [DesktopNative]::Click($false)
            Assert-That (Wait-For {
                $folded = [DesktopNative]::IconRect($main)
                $script:chevron.Contains([double]$folded.X, [double]$folded.Y)
            }) 'Explorer did not collapse the overflow.'
            Hover-At $icon.X $icon.Y
            [DesktopNative]::Wheel(120, $false)
            Assert-That (@(Update-Trace | Where-Object event -eq 'input').Count -eq $before) 'Wheel at the old icon coordinates changed brightness.'
            Assert-That (![DesktopNative]::IsWindowVisible($osd)) 'Wheel at the old icon coordinates opened the OSD.'
        }
    }

    Case 'high-speed-off-icon-and-stable-idle' {
        Off-Icon
        Start-Sleep -Milliseconds 1500
        $events = @('timer', 'ddc-read', 'ddc-write', 'hook-on', 'hook-off', 'input')
        $before = @(Update-Trace | Where-Object event -in $events).Count
        $clock = [Diagnostics.Stopwatch]::StartNew()
        $moves = 0
        while ($clock.ElapsedMilliseconds -lt 1500) {
            Hover-At (80 + $moves % 240) (120 + $moves % 160)
            ++$moves
        }
        $after = @(Update-Trace | Where-Object event -in $events).Count
        Assert-That ($before -eq $after) "Desktop-only movement generated $($after - $before) application events."
        "$moves pointer moves / $($clock.ElapsedMilliseconds) ms"
    }
    $result.Cases = $cases
    $result | ConvertTo-Json -Depth 7 | Set-Content -Encoding utf8 -LiteralPath (Join-Path $Evidence 'desktop.json')
} finally {
    if (!$KeepRunning -and !$process.HasExited -and $main) {
        [void][DesktopNative]::PostMessage($main, 0x10, [IntPtr]::Zero, [IntPtr]::Zero)
        if (!$process.WaitForExit(3000)) { Write-Warning 'Simulator did not exit within three seconds.' }
    }
    Hover-At $original.X $original.Y
}
