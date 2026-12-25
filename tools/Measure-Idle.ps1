param(
    [Parameter(Mandatory)][int] $ProcessId,
    [Parameter(Mandatory)][string] $Output,
    [int] $WarmupSeconds = 60,
    [int] $DurationSeconds = 300,
    [int] $IntervalSeconds = 5,
    [long] $TrayWindow = 0,
    [long] $PanelWindow = 0,
    [long] $OsdWindow = 0,
    [int] $ChevronX = -1,
    [int] $ChevronY = -1
)
$ErrorActionPreference = 'Stop'
Add-Type -Path (Join-Path $PSScriptRoot 'DesktopNative.cs')

if ($DurationSeconds % $IntervalSeconds -ne 0) { throw 'Duration must be a multiple of the interval.' }
Start-Sleep -Seconds $WarmupSeconds
$process = Get-Process -Id $ProcessId
$firstCpu = $process.TotalProcessorTime.TotalMilliseconds
$clock = [Diagnostics.Stopwatch]::StartNew()
$cpu = $firstCpu
$samples = for ($index = 0; $index -le $DurationSeconds / $IntervalSeconds; ++$index) {
    $remaining = ($index * $IntervalSeconds * 1000) - $clock.ElapsedMilliseconds
    if ($remaining -gt 0) { Start-Sleep -Milliseconds $remaining }
    $process.Refresh()
    if ($process.HasExited) { throw 'Process exited during measurement.' }
    $cpu = $process.TotalProcessorTime.TotalMilliseconds
    $sample = [ordered]@{
        Seconds = $clock.Elapsed.TotalSeconds
        PrivateBytes = $process.PrivateMemorySize64
        WorkingSetBytes = $process.WorkingSet64
        CpuMs = $cpu
        Handles = $process.HandleCount
        Gdi = [DesktopNative]::GetGuiResources($process.Handle, 0)
        User = [DesktopNative]::GetGuiResources($process.Handle, 1)
    }
    if ($TrayWindow) {
        $icon = [DesktopNative]::IconRect([IntPtr]$TrayWindow)
        $point = [DesktopNative+Point]::new(0, 0)
        [void][DesktopNative]::GetCursorPos([ref]$point)
        $sample.IconCollapsed = $ChevronX -ge 0 -and $ChevronX -ge $icon.Left -and $ChevronX -lt $icon.Right -and
            $ChevronY -ge $icon.Top -and $ChevronY -lt $icon.Bottom
        $sample.PointerInIconRect = $point.X -ge $icon.Left -and $point.X -lt $icon.Right -and
            $point.Y -ge $icon.Top -and $point.Y -lt $icon.Bottom
        $sample.PanelVisible = [DesktopNative]::IsWindowVisible([IntPtr]$PanelWindow)
        $sample.OsdVisible = [DesktopNative]::IsWindowVisible([IntPtr]$OsdWindow)
    }
    [pscustomobject]$sample
}
$wallMs = $clock.Elapsed.TotalMilliseconds
$samples | Export-Csv -NoTypeInformation -LiteralPath $Output
$private = @($samples.PrivateBytes | Sort-Object)
$working = @($samples.WorkingSetBytes | Sort-Object)
function Get-Median($sorted) {
    return ($sorted[[Math]::Floor(($sorted.Count - 1) / 2)] + $sorted[[Math]::Floor($sorted.Count / 2)]) / 2.0
}
[pscustomobject]@{
    ProcessId = $ProcessId
    Samples = $samples.Count
    WallMs = $wallMs
    CpuDeltaMs = $cpu - $firstCpu
    CpuSingleCorePercent = 100 * ($cpu - $firstCpu) / $wallMs
    PrivateMedianBytes = Get-Median $private
    PrivatePeakBytes = $private[-1]
    WorkingSetMedianBytes = Get-Median $working
    WorkingSetPeakBytes = $working[-1]
} | ConvertTo-Json | Tee-Object -FilePath ([IO.Path]::ChangeExtension($Output, '.json'))
