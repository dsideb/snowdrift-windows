# Benchmark: the same snow scenes, run the same way every time, comparing the
# current renderer with the 0.14.0 one (--legacy-render) in one exe.
#
# Per run it records, each second for -Seconds after -Settle seconds (samples.csv,
# with the wind speed, gusts and spindrift the app logs), and per run the
# average, 95th percentile and peak (results.csv, summary.txt):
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
# mouse, no keyboard) until it ends: about 40 minutes with the defaults.
# Results: a CSV and a summary text file in -Out (default: Documents\snowdrift-bench).
#
#   powershell -ExecutionPolicy Bypass -File bench.ps1 -Exe C:\path\to\snowdrift.exe
#
# Try settings against the current build (here: fainter flakes skipped):
#   powershell -ExecutionPolicy Bypass -File bench.ps1 -Scenes 'Snug at home','Blizzard hygge' -NoIdle -Variants 'cut 0.02=--faint-cut 0.02'
# Only some scenes:
#   powershell -ExecutionPolicy Bypass -File bench.ps1 -Scenes 'Snug gusty' -NoIdle
# Quick check that everything works (about 5 minutes):
#   powershell -ExecutionPolicy Bypass -File bench.ps1 -Exe ... -Seconds 15 -Repeats 1
param(
    [string]$Exe = "$PSScriptRoot\snowdrift.exe",
    [int]$Seconds = 45,
    [int]$Settle = 15,
    [int]$Repeats = 3,
    [int]$Seed = 1234,
    # Only these scenes (names as below, e.g. -Scenes 'Snug gusty'); default all.
    [string[]]$Scenes = @(),
    # Skip the idle run (no Snowdrift).
    [switch]$NoIdle,
    # Compare "new" with these instead of 0.14.0: 'name=flags', e.g.
    # -Variants 'cut 0.02=--faint-cut 0.02', 'cut 0.05=--faint-cut 0.05'
    [string[]]$Variants = @(),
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
$sceneFlags = [ordered]@{
    'Silent Night'      = @('--preset', 'silent-night')
    'Snug at home'      = @('--preset', 'snug-at-home')
    'Snug strong wind'  = @('--preset', 'snug-at-home', '--wind', '200', '--gusts', '0', '--wind-randomness', '0')
    'Snug gusty'        = @('--preset', 'snug-at-home', '--wind', '80', '--gusts', '8')
    'Snowed in'         = @('--preset', 'snowed-in')
    'Blizzard hygge'    = @('--preset', 'blizzard-hygge')
}
# "powershell -File" passes 'a','b' as one string "a,b": split it here.
$Scenes = @($Scenes | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() } | Where-Object { $_ })
$Variants = @($Variants | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() } | Where-Object { $_ })
if ($Scenes.Count) {
    foreach ($k in @($sceneFlags.Keys)) { if ($Scenes -notcontains $k) { $sceneFlags.Remove($k) } }
    if ($sceneFlags.Count -eq 0) { throw "No scene matches -Scenes $($Scenes -join ' / '). Scenes: Silent Night, Snug at home, Snug strong wind, Snug gusty, Snowed in, Blizzard hygge" }
}
$renderers = [ordered]@{
    'new'   = @()
    '0.14.0' = @('--legacy-render')
}
if ($Variants.Count) {
    $renderers = [ordered]@{ 'new' = @() }
    foreach ($v in $Variants) {
        $name, $flags = $v -split '=', 2
        $renderers[$name.Trim()] = @($flags.Trim() -split '\s+')
    }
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

# Samples the counters once a second for $secs s. Returns the run's summary
# (averages, 95th percentiles and peaks) and its per-second samples.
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
    $samples = @()
    $counters = Get-Counter -Counter $paths -SampleInterval 1 -MaxSamples $secs -ErrorAction SilentlyContinue
    $k = 0
    foreach ($s in $counters) {
        $a = 0.0; $d = 0.0; $t = 0.0; $rails = [ordered]@{}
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
                $rails[$c.InstanceName] = [math]::Round($c.CookedValue / 1000.0, 2)
            }
        }
        $samples += [pscustomobject][ordered]@{
            Second = $k; Time = $s.Timestamp.ToString('HH:mm:ss')
            'Snowdrift GPU %' = [math]::Round($a, 1); 'DWM GPU %' = [math]::Round($d, 1); 'All GPU %' = [math]::Round($t, 1)
            'Nvidia W' = $null; 'Nvidia MHz' = $null
            'Energy W' = ($rails.Keys | ForEach-Object { "${_}=$($rails[$_])" }) -join '; '
            Timestamp = $s.Timestamp
        }
        $k++
    }
    if ($smiJob) {
        # One line a second, started with the counters: matched by order.
        $rows = @(Receive-Job -Job $smiJob -Wait -AutoRemoveJob)
        for ($i = 0; $i -lt [math]::Min($rows.Count, $samples.Count); $i++) {
            $f = "$($rows[$i])" -split ',\s*'
            if ($f.Count -ge 2) { $samples[$i].'Nvidia W' = [double]$f[0]; $samples[$i].'Nvidia MHz' = [double]$f[1] }
        }
    }
    $stat = {
        param($prop, $kind)
        $xs = @($samples | Where-Object { $null -ne $_.$prop } | ForEach-Object { [double]$_.$prop } | Sort-Object)
        if ($xs.Count -eq 0) { return $null }
        switch ($kind) {
            'mean' { [math]::Round(($xs | Measure-Object -Average).Average, 2) }
            'p95' { $xs[[math]::Min($xs.Count - 1, [math]::Floor(0.95 * $xs.Count))] }
            'max' { $xs[$xs.Count - 1] }
        }
    }
    $r = [ordered]@{}
    foreach ($prop in 'Snowdrift GPU %', 'DWM GPU %', 'All GPU %') {
        $r[$prop] = & $stat $prop 'mean'
        $r["$prop p95"] = & $stat $prop 'p95'
        $r["$prop max"] = & $stat $prop 'max'
    }
    $r['Nvidia W'] = & $stat 'Nvidia W' 'mean'
    $r['Nvidia W max'] = & $stat 'Nvidia W' 'max'
    $r['Nvidia MHz'] = & $stat 'Nvidia MHz' 'mean'
    $r['Energy W'] = $null
    if ($hasEnergy -and $samples.Count) {
        $sum = @{}; $cnt = @{}
        foreach ($x in $samples) {
            foreach ($part in ($x.'Energy W' -split '; ')) {
                if ($part -match '^(.*)=([\d.]+)$') { $sum[$Matches[1]] += [double]$Matches[2]; $cnt[$Matches[1]] += 1 }
            }
        }
        $r['Energy W'] = ($sum.Keys | Sort-Object | ForEach-Object { "${_}=$([math]::Round($sum[$_] / $cnt[$_], 2))" }) -join '; '
    }
    [pscustomobject]@{ Summary = $r; Samples = $samples }
}

# The app's --wind-log lines: "wind t=12.0 speed=+85 gust=1 spindrift=0.42"
# (t: seconds since the app started).
function Read-Wind([string]$log) {
    @(Get-Content $log -ErrorAction SilentlyContinue | ForEach-Object {
        if ($_ -match 'wind t=([\d.]+) speed=([-+\d.]+) gust=(\d) spindrift=([\d.]+)') {
            [pscustomobject]@{ T = [double]$Matches[1]; Speed = [double]$Matches[2]; Gust = [int]$Matches[3]; Spindrift = [double]$Matches[4] }
        }
    })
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
$screenCount = @([System.Windows.Forms.Screen]::AllScreens).Count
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
# Keep the display on and the PC awake while it runs (a screen that goes to
# sleep stops the frames and the GPU, and spoils the runs).
Add-Type -Namespace Bench -Name Power -MemberDefinition @'
[DllImport("kernel32.dll")] public static extern uint SetThreadExecutionState(uint flags);
'@
# ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
$null = [Bench.Power]::SetThreadExecutionState([uint32]'0x80000003')
$shell = New-Object -ComObject Shell.Application
$shell.MinimizeAll()
Start-Sleep -Seconds 2

$idleRuns = 1
if ($NoIdle) { $idleRuns = 0 }
$total = ($sceneFlags.Count * $renderers.Count + $idleRuns) * $Repeats
$n = 0
$results = @()
$allSamples = @()
try {
    for ($rep = 1; $rep -le $Repeats; $rep++) {
        # Idle: no Snowdrift at all (what the desktop costs by itself).
        if (-not $NoIdle) {
        $n++
        Write-Host "[$n/$total] repeat $rep, idle (no Snowdrift)"
        Start-Sleep -Seconds 5
        $run = Measure-Run $Seconds -1
        $m = $run.Summary
        $row = [ordered]@{ Repeat = $rep; Scene = 'Idle (app closed)'; Renderer = '-' }
        foreach ($k in $m.Keys) { $row[$k] = $m[$k] }
        foreach ($x in $run.Samples) {
            $allSamples += [pscustomobject][ordered]@{
                Repeat = $rep; Scene = 'Idle (app closed)'; Renderer = '-'; Second = $x.Second; Time = $x.Time
                'Snowdrift GPU %' = $null; 'DWM GPU %' = $x.'DWM GPU %'; 'All GPU %' = $x.'All GPU %'
                'Nvidia W' = $x.'Nvidia W'; 'Nvidia MHz' = $x.'Nvidia MHz'; 'Energy W' = $x.'Energy W'
                Wind = $null; Gust = $null; Spindrift = $null
            }
        }
        $row['Snowdrift CPU %'] = $null; $row['Fps'] = $null; $row['Dropped'] = $null
        $row['Screens'] = @([System.Windows.Forms.Screen]::AllScreens).Count
        $results += [pscustomobject]$row
        }

        $order = @($renderers.Keys)
        if ($rep % 2 -eq 0) { [array]::Reverse($order) }
        foreach ($scene in $sceneFlags.Keys) {
            foreach ($rname in $order) {
                $n++
                Write-Host "[$n/$total] repeat $rep, $scene, renderer $rname"
                $log = Join-Path $Out ("r$rep-" + ($scene -replace '[^A-Za-z0-9]+', '-') + "-" + ($rname -replace "[^A-Za-z0-9.]+", "-") + ".txt")
                $argv = @('--stats', '--wind-log', '--seed', "$Seed") + $sceneFlags[$scene] + $renderers[$rname]
                $launched = Get-Date
                $proc = Start-Process -FilePath $Exe -ArgumentList $argv -RedirectStandardError $log -PassThru -WindowStyle Hidden
                Start-Sleep -Seconds $Settle
                $proc.Refresh()
                $cpu0 = $proc.TotalProcessorTime.TotalSeconds
                $t0 = Get-Date
                $run = Measure-Run $Seconds $proc.Id
                $m = $run.Summary
                $proc.Refresh()
                $cpu = ($proc.TotalProcessorTime.TotalSeconds - $cpu0) / ((Get-Date) - $t0).TotalSeconds * 100
                Stop-Process -Id $proc.Id -Force
                Start-Sleep -Seconds 3
                $st = Read-Stats $log
                $row = [ordered]@{ Repeat = $rep; Scene = $scene; Renderer = $rname }
                foreach ($k in $m.Keys) { $row[$k] = $m[$k] }
                # Per second, with the wind the app logged nearest that moment.
                $wind = Read-Wind $log
                foreach ($x in $run.Samples) {
                    # The app's clock starts about when it was launched (the
                    # Process object loses its StartTime once it is stopped).
                    $t = ([datetime]$x.Timestamp - $launched).TotalSeconds
                    $w = $null
                    if ($wind.Count) { $w = $wind | Sort-Object { [math]::Abs($_.T - $t) } | Select-Object -First 1 }
                    $allSamples += [pscustomobject][ordered]@{
                        Repeat = $rep; Scene = $scene; Renderer = $rname; Second = $x.Second; Time = $x.Time
                        'Snowdrift GPU %' = $x.'Snowdrift GPU %'; 'DWM GPU %' = $x.'DWM GPU %'; 'All GPU %' = $x.'All GPU %'
                        'Nvidia W' = $x.'Nvidia W'; 'Nvidia MHz' = $x.'Nvidia MHz'; 'Energy W' = $x.'Energy W'
                        Wind = $(if ($w) { $w.Speed } else { $null })
                        Gust = $(if ($w) { $w.Gust } else { $null })
                        Spindrift = $(if ($w) { $w.Spindrift } else { $null })
                    }
                }
                $row['Snowdrift CPU %'] = [math]::Round($cpu / [Environment]::ProcessorCount, 2)
                $row['Fps'] = $st.Fps
                $row['Dropped'] = $st.Dropped
                # A screen that went to standby or was unplugged spoils the run.
                $screensNow = @([System.Windows.Forms.Screen]::AllScreens).Count
                $row['Screens'] = $screensNow
                if ($screensNow -ne $screenCount) {
                    Write-Warning "Only $screensNow of $screenCount screens now: this run does not count. Is a screen asleep or off?"
                }
                $results += [pscustomobject]$row
                Write-Host ("    Snowdrift {0} % (peak {1}), DWM {2} % (peak {3}), all {4} %, fps {5}" -f $row['Snowdrift GPU %'], $row['Snowdrift GPU % max'], $row['DWM GPU %'], $row['DWM GPU % max'], $row['All GPU %'], $row['Fps'])
            }
        }
    }
} finally {
    Get-Process snowdrift -ErrorAction SilentlyContinue | Stop-Process -Force
    $shell.UndoMinimizeALL()
    $null = [Bench.Power]::SetThreadExecutionState([uint32]'0x80000000')
    if ($restart) { Start-Process -FilePath $restart }
}

$csv = Join-Path $Out 'results.csv'
$results | Export-Csv -NoTypeInformation -Path $csv
$samplesCsv = Join-Path $Out 'samples.csv'
$allSamples | Export-Csv -NoTypeInformation -Path $samplesCsv

# Summary: mean over repeats per scene and renderer.
$summary = @()
foreach ($g in ($results | Group-Object Scene, Renderer)) {
    $first = $g.Group[0]
    $mean = { param($prop); $xs = @($g.Group | Where-Object { $null -ne $_.$prop } | ForEach-Object { [double]$_.$prop }); if ($xs.Count) { [math]::Round(($xs | Measure-Object -Average).Average, 1) } else { $null } }
    $summary += [pscustomobject][ordered]@{
        Scene = $first.Scene; Renderer = $first.Renderer
        'Snowdrift GPU %' = & $mean 'Snowdrift GPU %'
        'Snowdrift p95' = & $mean 'Snowdrift GPU % p95'
        'Snowdrift max' = & $mean 'Snowdrift GPU % max'
        'DWM GPU %' = & $mean 'DWM GPU %'
        'DWM max' = & $mean 'DWM GPU % max'
        'All GPU %' = & $mean 'All GPU %'
        'Nvidia W' = & $mean 'Nvidia W'
        'CPU %' = & $mean 'Snowdrift CPU %'
        Fps = & $mean 'Fps'
    }
}
$text = $info + @('', ($summary | Format-Table -AutoSize | Out-String -Width 200).Trim(), '',
    "Every run: $csv", "Every second (with the wind): $samplesCsv",
    "Energy Meter (if any) is per rail in the CSVs. Peaks: mean over repeats of each run's p95 / max.")
$text | Set-Content (Join-Path $Out 'summary.txt')
$text | ForEach-Object { Write-Host $_ }
Write-Host ""
Write-Host "Done. Send back the folder $Out (summary.txt, results.csv and samples.csv)."
