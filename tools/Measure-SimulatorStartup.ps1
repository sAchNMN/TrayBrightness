param(
    [Parameter(Mandatory)][string] $Baseline,
    [Parameter(Mandatory)][string] $Candidate,
    [Parameter(Mandatory)][string] $Evidence
)
$ErrorActionPreference = 'Stop'
Add-Type -Path (Join-Path $PSScriptRoot 'DesktopNative.cs')
$Evidence = [IO.Path]::GetFullPath($Evidence)
[void][IO.Directory]::CreateDirectory($Evidence)
$executables = @{
    Baseline = (Resolve-Path -LiteralPath $Baseline).Path
    Candidate = (Resolve-Path -LiteralPath $Candidate).Path
}
foreach ($exe in $executables.Values) {
    if (![DesktopNative]::IsSimulator($exe)) { throw 'Both builds must be simulators.' }
}
$zero = [IntPtr]::Zero
if ([DesktopNative]::FindWindow('TrayBrightness.Test.Receiver', $null) -ne $zero) { throw 'A simulator is already running.' }
$trace = Join-Path $Evidence 'startup-trace.tsv'
$samples = for ($index = 0; $index -le 10; ++$index) {
    $order = if ($index % 2) { 'Candidate','Baseline' } else { 'Baseline','Candidate' }
    foreach ($version in $order) {
        $process = Start-Process -FilePath $executables[$version] -ArgumentList ('"' + $trace + '"') -PassThru
        $window = $zero
        try {
            $watch = [Diagnostics.Stopwatch]::StartNew()
            do {
                $window = [DesktopNative]::FindProcessWindow('TrayBrightness.Test.Receiver', $process.Id)
                if ($window -ne $zero -and [DesktopNative]::IconResult($window) -eq 0) { break }
                Start-Sleep -Milliseconds 12
            } while ($watch.Elapsed.TotalSeconds -lt 3)
            if ($window -eq $zero -or [DesktopNative]::IconResult($window) -ne 0) { throw 'Could not find the simulator icon.' }
            Start-Sleep -Milliseconds 200
        } finally {
            if ($window -ne $zero -and !$process.HasExited) {
                [void][DesktopNative]::PostMessage($window, 0x10, $zero, $zero)
                if (!$process.WaitForExit(5000)) { throw 'The simulator did not exit.' }
            }
        }
        $events = @(Import-Csv -Delimiter "`t" -LiteralPath $trace)
        $open = $events | Where-Object event -eq 'open' | Select-Object -First 1
        $read = $events | Where-Object event -eq 'ddc-read' | Select-Object -First 1
        if (!$open -or !$read) { throw 'Missing simulator startup events.' }
        if ($index -gt 0) {
            [pscustomobject]@{
                Build = $version; Sample = $index
                OpenMs = [double]$open.at_us / 1000; FirstReadCompletedMs = [double]$read.at_us / 1000
            }
        }
    }
}
$samples | Export-Csv -NoTypeInformation (Join-Path $Evidence 'startup.csv')
foreach ($group in ($samples | Group-Object Build)) {
    $open = @($group.Group.OpenMs | Sort-Object)
    $read = @($group.Group.FirstReadCompletedMs | Sort-Object)
    [pscustomobject]@{ Build = $group.Name; Samples = $group.Count; OpenMedianMs = ($open[4] + $open[5]) / 2; FirstReadMedianMs = ($read[4] + $read[5]) / 2 }
}
