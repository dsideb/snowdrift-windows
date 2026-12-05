# Measures Snowdrift's cost phase by phase: GPU power, clock and load (from
# nvidia-smi, if present) and the app's own stats (fps, dropped frames, CPU).
# Close or stop any running Snowdrift first (single instance). Hands off the
# mouse while it runs. Usage:
#   powershell -ExecutionPolicy Bypass -File scripts\perf.ps1 [-Seconds 30] [-Exe path]
param(
    [int]$Seconds = 30,
    [string]$Exe = "$PSScriptRoot\..\target\release\snowdrift.exe",
    [string]$Out = "$PSScriptRoot\..\target\perf"
)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $Out | Out-Null
$smi = Get-Command nvidia-smi -ErrorAction SilentlyContinue

$phases = [ordered]@{
    'idle (no snow)'        = $null
    'default'               = @()
    'no pile'               = @('--no-pile')
    'empty (present only)'  = @('--empty')
    'fast'                  = @('--quality', 'fast')
    'divisor 3'             = @('--divisor', '3')
    'divisor 4'             = @('--divisor', '4')
    'render-scale 0.5'      = @('--render-scale', '0.5')
    'fast + scale 0.5 + /3' = @('--quality', 'fast', '--render-scale', '0.5', '--divisor', '3')
}

function Sample-Gpu([int]$secs) {
    if (-not $smi) { return $null }
    $rows = & nvidia-smi '--query-gpu=power.draw,clocks.gr,utilization.gpu' '--format=csv,noheader,nounits' '-l' '1' 2>$null |
        Select-Object -First $secs
    $p = @(); $c = @(); $u = @()
    foreach ($r in $rows) {
        $f = $r -split ',\s*'
        if ($f.Count -ge 3) { $p += [double]$f[0]; $c += [double]$f[1]; $u += [double]$f[2] }
    }
    if ($p.Count -eq 0) { return $null }
    [pscustomobject]@{
        Watts = [math]::Round(($p | Measure-Object -Average).Average, 1)
        MHz   = [math]::Round(($c | Measure-Object -Average).Average, 0)
        Load  = [math]::Round(($u | Measure-Object -Average).Average, 0)
    }
}

$results = @()
foreach ($name in $phases.Keys) {
    $extra = $phases[$name]
    $log = Join-Path $Out (($name -replace '[^a-z0-9]+', '-') + '.txt')
    $proc = $null
    if ($null -ne $extra) {
        $proc = Start-Process -FilePath $Exe -ArgumentList (@('--stats') + $extra) -RedirectStandardError $log -PassThru -WindowStyle Hidden
    }
    Start-Sleep -Seconds 5   # settle
    $cpu0 = if ($proc) { $proc.Refresh(); $proc.TotalProcessorTime.TotalSeconds } else { 0 }
    $gpu = Sample-Gpu $Seconds
    if (-not $gpu) { Start-Sleep -Seconds $Seconds }
    $cpuPct = 0
    if ($proc) {
        $proc.Refresh()
        $cpuPct = [math]::Round(($proc.TotalProcessorTime.TotalSeconds - $cpu0) / $Seconds * 100, 2)
        Stop-Process -Id $proc.Id -Force
        Start-Sleep -Seconds 2
    }
    $row = [pscustomobject]@{
        Phase = $name; 'CPU %' = $cpuPct
        'GPU W' = $gpu.Watts; 'GPU MHz' = $gpu.MHz; 'GPU load %' = $gpu.Load
    }
    $results += $row
    Write-Host ($row | Format-Table -HideTableHeaders | Out-String).Trim()
}
""
$results | Format-Table -AutoSize
"Per-phase stats logs: $Out"
