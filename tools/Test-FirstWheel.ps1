param(
    [Parameter(Mandatory)][string] $Executable,
    [Parameter(Mandatory)][ValidateSet('Main','Overflow')][string] $Location,
    [Parameter(Mandatory)][string] $Evidence,
    [ValidateRange(100,1000)][int] $Repetitions = 100,
    [switch] $AllowTemporaryPromotion
)
$ErrorActionPreference = 'Stop'
Add-Type -Path (Join-Path $PSScriptRoot 'DesktopNative.cs'), (Join-Path $PSScriptRoot 'FirstWheelNative.cs')
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
[void][DesktopNative]::SetThreadDpiAwarenessContext([IntPtr](-4))
$exe = (Resolve-Path -LiteralPath $Executable).Path
if (![DesktopNative]::IsSimulator($exe)) { throw 'Use the instrumented simulator.' }
$zero = [IntPtr]::Zero
if ([DesktopNative]::FindWindow('TrayBrightness.Receiver', $null) -ne $zero -or
    [DesktopNative]::FindWindow('TrayBrightness.Test.Receiver', $null) -ne $zero) {
    throw 'An existing TrayBrightness instance could receive these inputs.'
}
$Evidence = [IO.Path]::GetFullPath($Evidence)
[void][IO.Directory]::CreateDirectory($Evidence)
$trace = Join-Path $Evidence 'trace.tsv'
$items = @(Get-ChildItem 'HKCU:\Control Panel\NotifyIconSettings' | Get-ItemProperty | Where-Object ExecutablePath -eq $exe)
if ($items.Count -ne 1) { throw 'The simulator must have exactly one existing Shell settings key.' }
$key = $items[0].PSPath
$promotion = $items[0].PSObject.Properties['IsPromoted']
$changed = $false
$cursor = [DesktopNative+Point]::new(0, 0)
[void][DesktopNative]::GetCursorPos([ref]$cursor)
$main = $zero
$process = $null
try {
    $promote = $Location -eq 'Main'
    if ($promote -ne ($promotion -and $promotion.Value -eq 1)) {
        if (!$AllowTemporaryPromotion) { throw 'Temporary simulator icon promotion requires authorization.' }
        New-ItemProperty -LiteralPath $key -Name IsPromoted -PropertyType DWord -Value ([int]$promote) -Force | Out-Null
        $changed = $true
    }
    $process = Start-Process -FilePath $exe -ArgumentList ('"' + $trace + '"') -PassThru
    [DesktopNative]::Move(100, 160)
    Start-Sleep -Milliseconds 700
    $main = [DesktopNative]::FindProcessWindow('TrayBrightness.Test.Receiver', $process.Id)
    if ($main -eq $zero) { throw 'The simulator did not start.' }
    $tray = [DesktopNative]::FindWindow('Shell_TrayWnd', $null)
    $root = [Windows.Automation.AutomationElement]::FromHandle($tray)
    $filter = [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ControlTypeProperty, [Windows.Automation.ControlType]::Button)
    $overflow = $root.FindAll([Windows.Automation.TreeScope]::Descendants, $filter) | Where-Object {
        $_.Current.Name -match 'hidden icons|隐藏.*图标|隱藏.*圖示'
    } | Select-Object -First 1
    if (!$overflow) { throw 'The overflow button was not found.' }
    $chevron = $overflow.Current.BoundingRectangle
    $icon = [DesktopNative]::IconRect($main)
    if ($Location -eq 'Overflow' -and $chevron.Contains([double]$icon.X, [double]$icon.Y)) {
        [DesktopNative]::Move($icon.X, $icon.Y)
        [DesktopNative]::Click($false)
        Start-Sleep -Milliseconds 250
        $icon = [DesktopNative]::IconRect($main)
    }
    $shellClass = [DesktopNative]::RootClass($icon.X, $icon.Y)
    if ($chevron.Contains([double]$icon.X, [double]$icon.Y) -or
        ($Location -eq 'Main' -and $shellClass -ne 'Shell_TrayWnd') -or
        ($Location -eq 'Overflow' -and $shellClass -notin 'NotifyIconOverflowWindow','TopLevelWindowForOverflowXamlIsland')) {
        throw "Simulator is not in the requested tray surface: $Location, $shellClass, $icon"
    }
    Write-Host "$Location $icon ($shellClass), $Repetitions samples for each delay."

    $rng = [Random]::new(421)
    $sent = [Collections.Generic.List[object]]::new()
    for ($block = 0; $block -lt $Repetitions; ++$block) {
        $delays = @(0,1,2,4,8,16,32 | Sort-Object { $rng.Next() })
        foreach ($delay in $delays) {
            if (([DesktopNative]::IconRect($main)).ToString() -ne $icon.ToString() -or
                [DesktopNative]::RootClass($icon.X, $icon.Y) -ne $shellClass) {
                throw 'The simulator icon moved or its tray surface closed during the measurement.'
            }
            $timing = [FirstWheelNative]::Run($main, $sent.Count + 1, $icon.X, $icon.Y, $delay)
            $sent.Add([pscustomobject]@{ Id = $sent.Count + 1; DelayMs = $delay; Timing = $timing })
        }
    }
    [DesktopNative]::Move(100, 160)
    Start-Sleep -Milliseconds 250
    [void][FirstWheelNative]::Message($main, 0x801e, 0)

    $markers = @{}
    $current = $null
    foreach ($row in (Import-Csv -Delimiter "`t" -LiteralPath $trace)) {
        if ($row.event -eq 'trial') {
            $current = [Collections.Generic.List[object]]::new()
            $markers[[int]$row.value] = $current
        } elseif ($null -ne $current) { $current.Add($row) }
    }
    $ticksPerMs = [Diagnostics.Stopwatch]::Frequency / 1000.0
    $samples = foreach ($record in $sent) {
        $events = $markers[$record.Id]
        if ($null -eq $events) { throw "Missing trace marker for trial $($record.Id)." }
        $inputRows = @($events | Where-Object event -eq 'input')
        if ($inputRows.Count -gt 1) { throw "Extra wheel input detected in trial $($record.Id)." }
        $t = $record.Timing
        $move = $events | Where-Object event -eq 'tray-move' | Select-Object -First 1
        $armed = $events | Where-Object event -eq 'hook-on' | Select-Object -First 1
        $actual = ($t.WheelStart - $t.MoveStart) / $ticksPerMs
        $moveMs = if ($move) { ([long]$move.qpc - $t.MoveStart) / $ticksPerMs } else { $null }
        $armedMs = if ($armed) { ([long]$armed.qpc - $t.MoveStart) / $ticksPerMs } else { $null }
        [pscustomobject]@{
            Trial = $record.Id; DelayMs = $record.DelayMs; ActualMs = $actual
            MoveStartQpc = $t.MoveStart; MoveEndQpc = $t.MoveEnd; WheelStartQpc = $t.WheelStart; WheelEndQpc = $t.WheelEnd
            ShellMoveMs = $moveMs; ArmedMs = $armedMs; Direction = $t.Direction; Accepted = $inputRows.Count -eq 1
        }
    }
    $samples | Export-Csv -NoTypeInformation -LiteralPath (Join-Path $Evidence 'first-wheel.csv')
    $summary = foreach ($group in ($samples | Group-Object DelayMs | Sort-Object { [int]$_.Name })) {
        $sorted = @($group.Group.ActualMs | Sort-Object)
        $accepted = @($group.Group | Where-Object Accepted).Count
        [pscustomobject]@{
            DelayMs = [int]$group.Name; Trials = $group.Count; Accepted = $accepted
            RatePercent = 100.0 * $accepted / $group.Count
            MinMs = $sorted[0]; MedianMs = ($sorted[[Math]::Floor(($sorted.Count-1)/2)] + $sorted[[Math]::Floor($sorted.Count/2)]) / 2
            P95Ms = $sorted[[Math]::Ceiling(0.95 * $sorted.Count) - 1]; MaxMs = $sorted[-1]
        }
    }
    [pscustomobject]@{
        StartedFrom = $exe; ExeSha256 = (Get-FileHash -LiteralPath $exe).Hash; Location = $Location
        Icon = $icon.ToString(); ShellClass = $shellClass; Frequency = [Diagnostics.Stopwatch]::Frequency
        Summary = $summary
    } | ConvertTo-Json -Depth 5 | Set-Content -Encoding utf8 (Join-Path $Evidence 'summary.json')
    $summary | Format-Table -AutoSize
} finally {
    if ($main -ne $zero -and !$process.HasExited) {
        [void][DesktopNative]::PostMessage($main, 0x10, $zero, $zero)
        [void]$process.WaitForExit(10000)
    }
    if ($changed) {
        if ($promotion) { Set-ItemProperty -LiteralPath $key -Name IsPromoted -Value $promotion.Value }
        else { Remove-ItemProperty -LiteralPath $key -Name IsPromoted -ErrorAction SilentlyContinue }
    }
    [DesktopNative]::Move($cursor.X, $cursor.Y)
}
