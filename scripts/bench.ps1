# Benchmark: the same snow scenes, run the same way every time, comparing the
# current renderer with the 0.14.0 one (--legacy-render) in one exe.
#
# Per run it records, averaged over -Seconds after -Settle seconds:
#   - GPU 3D engine load (%) of Snowdrift, of the Desktop Window Manager (dwm,
#     which composites the snow layers) and of every process together
#     (Windows' "GPU Engine" counters: Intel, AMD and Nvidia alike)
#   - Nvidia only: board power (W), graphics clock (MHz) from nvidia-smi
#   - where Windows has them (many Intel PCs): "Energy Meter" power (W) of the
#     package / GPU rails
#   - Snowdrift's CPU %, and its own stats: fps and dropped frames
# Runs alternate between the two renderers, in a different order each repeat,
# so drift (heat, background work) falls on both alike.
#
# Before: save your work. The script quits a running Snowdrift (and starts it
# again at the end), minimizes all windows, and needs hands off the PC (no
# mouse, no keyboard) until it ends: about 30 minutes with the defaults.
# Results: a CSV and a summary text file in -Out (default: Documents\snowdrift-bench).
#
#   powershell -ExecutionPolicy Bypass -File bench.ps1 -Exe C:\path\to\snowdrift.exe
#
# Quick check that everything works (about 4 minutes):
#   powershell -ExecutionPolicy Bypass -File bench.ps1 -Exe ... -Seconds 15 -Repeats 1
param(
    [string]$Exe = "$PSScriptRoot\snowdrift.exe",
    [int]$Seconds = 45,
    [int]$Settle = 15,
    [int]$Repeats = 3,
    [int]$Seed = 1234,
    [string]$Out = (Join-Path ([Environment]::GetFolderPath('MyDocuments')) 'snowdrift-bench')
)
$ErrorActionPreference = 'Stop'
if (-not (Test-Path $Exe)) {
    $Exe = "$PSScriptRoot\..\target\release\snowdrift.exe"
}
if (-not (Test-Path $Exe)) { throw "snowdrift.exe not found: pass -Exe C:\path\to\snowdrift.exe" }
$Exe = (Resolve-Path $Exe).Path
$stamp = Get-Date -Format 'yyyyMMdd-HHmm'
$Out = Join-Path $Out "$env:COMPUTERNAME-$stamp"
New-Item -ItemType Directory -Force $Out | Out-Null

# Scenes. Flags apply in order: the preset first, then what changes it.
$scenes = [ordered]@{
    'Silent Night'      = @('--preset', 'silent-night')
    'Snug at home'      = @('--preset', 'snug-at-home')
    'Snug, strong wind' = @('--preset', 'snug-at-home', '--wind', '200', '--gusts', '0', '--wind-randomness', '0')
    'Blizzard hygge'    = @('--preset', 'blizzard-hygge')
}
$renderers = [ordered]@{
    'new'   = @()
    '0.14.0' = @('--legacy-render')
}

# --- Performance counters by their English names, on any Windows language ---
$perflib = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Perflib'
$english = (Get-ItemProperty "$perflib\009" -Name Counter).Counter
$local = $null
try { $local = (Get-ItemProperty "$perflib\CurrentLanguage" -Name Counter).Counter } catch {}
$index = @{}
for ($i = 0; $i + 1 -lt $english.Count; $i += 2) {
    if (-not $index.ContainsKey($english[$i + 1])) { $index[$english[$i + 1]] = $english[$i] }
}
$names = @{}
if ($local) { for ($i = 0; $i + 1 -lt $local.Count; $i += 2) { $names[$local[$i]] = $local[$i + 1] } }
function Localize([string]$name) {
    $id = $index[$name]
    if ($id -and $names.ContainsKey($id)) { return $names[$id] }
    $name
}
function CounterPath([string]$set, [string]$instance, [string]$counter) {
    '\' + (Localize $set) + "($instance)\" + (Localize $counter)
}
$gpuPath = CounterPath 'GPU Engine' '*engtype_3D' 'Utilization Percentage'
$energyPath = CounterPath 'Energy Meter' '*' 'Power'

$smi = Get-Command nvidia-smi -ErrorAction SilentlyContinue
$hasEnergy = $false
try { $null = Get-Counter -Counter $energyPath -MaxSamples 1 -ErrorAction Stop; $hasEnergy = $true } catch {}

# Samples the counters once a second for $secs s. Returns averages.
function Measure-Run([int]$secs, [int]$appPid) {
    $dwmPids = @(Get-Process dwm -ErrorAction SilentlyContinue | ForEach-Object { $_.Id })
    $smiJob = $null
    if ($smi) {
        $smiJob = Start-Job -ScriptBlock {
            param($n)
            & nvidia-smi '--query-gpu=power.draw,clocks.gr' '--format=csv,noheader,nounits' '-l' '1' 2>$null |
                Select-Object -First $n
        } -ArgumentList $secs
    }
    $paths = @($gpuPath)
    if ($hasEnergy) { $paths += $energyPath }
    $app = @(); $dwm = @(); $all = @(); $energy = @{}
    $samples = Get-Counter -Counter $paths -SampleInterval 1 -MaxSamples $secs -ErrorAction SilentlyContinue
    foreach ($s in $samples) {
        $a = 0.0; $d = 0.0; $t = 0.0
        foreach ($c in $s.CounterSamples) {
            if ($c.Path -like '*engtype_3d*') {
                $t += $c.CookedValue
                if ($c.InstanceName -match 'pid_(\d+)_') {
                    $p = [int]$Matches[1]
                    if ($p -eq $appPid) { $a += $c.CookedValue }
                    if ($dwmPids -contains $p) { $d += $c.CookedValue }
                }
            } else {
                # Energy Meter: mW per rail (package, cores, GPU ...)
                $k = $c.InstanceName
                if (-not $energy.ContainsKey($k)) { $energy[$k] = @() }
                $energy[$k] += $c.CookedValue / 1000.0
            }
        }
        $app += $a; $dwm += $d; $all += $t
    }
    $avg = { param($xs); if ($xs.Count -eq 0) { $null } else { [math]::Round(($xs | Measure-Object -Average).Average, 2) } }
    $r = [ordered]@{
        'Snowdrift GPU %' = & $avg $app
        'DWM GPU %'       = & $avg $dwm
        'All GPU %'       = & $avg $all
        'Nvidia W'        = $null
        'Nvidia MHz'      = $null
        'Energy W'        = $null
    }
    if ($smiJob) {
        $rows = Receive-Job -Job $smiJob -Wait -AutoRemoveJob
        $w = @(); $m = @()
        foreach ($row in $rows) {
            $f = "$row" -split ',\s*'
            if ($f.Count -ge 2) { $w += [double]$f[0]; $m += [double]$f[1] }
        }
        $r['Nvidia W'] = & $avg $w
        $r['Nvidia MHz'] = & $avg $m
    }
    if ($energy.Count -gt 0) {
        $r['Energy W'] = ($energy.Keys | Sort-Object | ForEach-Object { "${_}=$(& $avg $energy[$_])" }) -join '; '
    }
    $r
}

# Snowdrift's own stats lines: "monitor i: N frames, X fps, ... dropped D (~M missed)".
function Read-Stats([string]$log) {
    $fps = @(); $dropped = 0
    $lines = @(Get-Content $log -ErrorAction SilentlyContinue | Where-Object { $_ -match 'monitor \d+: .* fps' })
    # The first report includes the startup: skip it (one line per monitor).
    $monitors = @($lines | ForEach-Object { if ($_ -match 'monitor (\d+):') { $Matches[1] } } | Sort-Object -Unique).Count
    foreach ($l in ($lines | Select-Object -Skip $monitors)) {
        if ($l -match ', ([\d.]+) fps') { $fps += [double]$Matches[1] }
        if ($l -match 'dropped (\d+)') { $dropped += [int]$Matches[1] }
    }
    $f = $null
    if ($fps.Count -gt 0) { $f = [math]::Round(($fps | Measure-Object -Average).Average, 1) }
    [pscustomobject]@{ Fps = $f; Dropped = $dropped }
}

# --- System description ---
$info = @()
$info += "Computer: $env:COMPUTERNAME, $((Get-CimInstance Win32_OperatingSystem).Caption) $((Get-CimInstance Win32_OperatingSystem).Version)"
foreach ($g in Get-CimInstance Win32_VideoController) {
    $info += "GPU: $($g.Name), driver $($g.DriverVersion), $($g.CurrentHorizontalResolution)x$($g.CurrentVerticalResolution) @ $($g.CurrentRefreshRate) Hz"
}
Add-Type -AssemblyName System.Windows.Forms
foreach ($s in [System.Windows.Forms.Screen]::AllScreens) {
    $info += "Screen: $($s.DeviceName) $($s.Bounds.Width)x$($s.Bounds.Height) primary=$($s.Primary)"
}
$info += "Exe: $Exe ($((Get-Item $Exe).VersionInfo.FileVersion), $((Get-Item $Exe).LastWriteTime))"
$info += "Seconds $Seconds, settle $Settle, repeats $Repeats, seed $Seed"
$info += "Nvidia power: $([bool]$smi); Energy Meter counters: $hasEnergy"
$info | ForEach-Object { Write-Host $_ }

# --- Quit a running Snowdrift, minimize everything ---
$running = Get-Process snowdrift -ErrorAction SilentlyContinue | Select-Object -First 1
$restart = $null
if ($running) {
    try { $restart = $running.Path } catch {}
    Get-Process snowdrift | Stop-Process -Force
    Start-Sleep -Seconds 3
}
$shell = New-Object -ComObject Shell.Application
$shell.MinimizeAll()
Start-Sleep -Seconds 2

$total = ($scenes.Count * $renderers.Count + 1) * $Repeats
$n = 0
$results = @()
try {
    for ($rep = 1; $rep -le $Repeats; $rep++) {
        # Idle: no Snowdrift at all (what the desktop costs by itself).
        $n++
        Write-Host "[$n/$total] repeat $rep, idle (no Snowdrift)"
        Start-Sleep -Seconds 5
        $m = Measure-Run $Seconds -1
        $row = [ordered]@{ Repeat = $rep; Scene = 'Idle (app closed)'; Renderer = '-' }
        foreach ($k in $m.Keys) { $row[$k] = $m[$k] }
        $row['Snowdrift CPU %'] = $null; $row['Fps'] = $null; $row['Dropped'] = $null
        $results += [pscustomobject]$row

        $order = @($renderers.Keys)
        if ($rep % 2 -eq 0) { [array]::Reverse($order) }
        foreach ($scene in $scenes.Keys) {
            foreach ($rname in $order) {
                $n++
                Write-Host "[$n/$total] repeat $rep, $scene, renderer $rname"
                $log = Join-Path $Out ("r$rep-" + ($scene -replace '[^A-Za-z0-9]+', '-') + "-$rname.txt")
                $argv = @('--stats', '--seed', "$Seed") + $scenes[$scene] + $renderers[$rname]
                $proc = Start-Process -FilePath $Exe -ArgumentList $argv -RedirectStandardError $log -PassThru -WindowStyle Hidden
                Start-Sleep -Seconds $Settle
                $proc.Refresh()
                $cpu0 = $proc.TotalProcessorTime.TotalSeconds
                $t0 = Get-Date
                $m = Measure-Run $Seconds $proc.Id
                $proc.Refresh()
                $cpu = ($proc.TotalProcessorTime.TotalSeconds - $cpu0) / ((Get-Date) - $t0).TotalSeconds * 100
                Stop-Process -Id $proc.Id -Force
                Start-Sleep -Seconds 3
                $st = Read-Stats $log
                $row = [ordered]@{ Repeat = $rep; Scene = $scene; Renderer = $rname }
                foreach ($k in $m.Keys) { $row[$k] = $m[$k] }
                $row['Snowdrift CPU %'] = [math]::Round($cpu / [Environment]::ProcessorCount, 2)
                $row['Fps'] = $st.Fps
                $row['Dropped'] = $st.Dropped
                $results += [pscustomobject]$row
                Write-Host ("    Snowdrift {0} %, DWM {1} %, all {2} %, fps {3}" -f $row['Snowdrift GPU %'], $row['DWM GPU %'], $row['All GPU %'], $row['Fps'])
            }
        }
    }
} finally {
    Get-Process snowdrift -ErrorAction SilentlyContinue | Stop-Process -Force
    $shell.UndoMinimizeALL()
    if ($restart) { Start-Process -FilePath $restart }
}

$csv = Join-Path $Out 'results.csv'
$results | Export-Csv -NoTypeInformation -Path $csv

# Summary: mean over repeats per scene and renderer.
$summary = @()
foreach ($g in ($results | Group-Object Scene, Renderer)) {
    $first = $g.Group[0]
    $mean = { param($prop); $xs = @($g.Group | Where-Object { $null -ne $_.$prop } | ForEach-Object { [double]$_.$prop }); if ($xs.Count) { [math]::Round(($xs | Measure-Object -Average).Average, 1) } else { $null } }
    $summary += [pscustomobject][ordered]@{
        Scene = $first.Scene; Renderer = $first.Renderer
        'Snowdrift GPU %' = & $mean 'Snowdrift GPU %'
        'DWM GPU %' = & $mean 'DWM GPU %'
        'All GPU %' = & $mean 'All GPU %'
        'Nvidia W' = & $mean 'Nvidia W'
        'CPU %' = & $mean 'Snowdrift CPU %'
        Fps = & $mean 'Fps'
    }
}
$text = $info + @('', ($summary | Format-Table -AutoSize | Out-String -Width 200).Trim(), '',
    "Every run: $csv", "Energy Meter (if any) is per rail in results.csv.")
$text | Set-Content (Join-Path $Out 'summary.txt')
$text | ForEach-Object { Write-Host $_ }
Write-Host ""
Write-Host "Done. Send back the folder $Out (summary.txt and results.csv are enough)."
