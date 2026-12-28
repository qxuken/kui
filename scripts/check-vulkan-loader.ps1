# Reproduce F244. See docs/windows-vulkan-loader.md for the two-PC procedure.
param(
    [Parameter(Mandatory)][ValidatePattern('\S')][string]$Adapter,
    [string]$CaptureExe,
    [ValidateRange(1, 100)][int]$Trials = 20,
    [ValidateRange(2, 64)][int]$Threads = 8,
    [ValidateRange(1, 300)][int]$TimeoutSeconds = 90,
    [string]$OutputDir = "f244-$([guid]::NewGuid().ToString('N'))"
)
$ErrorActionPreference = 'Stop'
if ($Adapter -eq '1') { throw 'Specify a case-sensitive GPU name fragment.' }
if (!$CaptureExe) {
    Push-Location (Join-Path $PSScriptRoot '..')
    try {
        $artifacts = cargo test --locked -p kui-wgpu --test capture --no-run --message-format=json-render-diagnostics
        if ($LASTEXITCODE) { throw 'Unable to build the capture test.' }
        $CaptureExe = ($artifacts | ForEach-Object { $_ | ConvertFrom-Json } |
            Where-Object { $_.target.name -eq 'capture' -and $_.executable }).executable
    } finally { Pop-Location }
}
$exe = (Resolve-Path -LiteralPath $CaptureExe).Path
$dir = (New-Item -ItemType Directory -Path $OutputDir).FullName
Write-Host "Writing F244 logs to $dir"
$target = 'a_host_s_own_device_takes_a_windowless_renderer'
@{
    machine = [Environment]::MachineName
    os = [Environment]::OSVersion.VersionString
    executableSha256 = (Get-FileHash -LiteralPath $exe).Hash
    adapter = $Adapter
    trials = $Trials
    threads = $Threads
    timeoutSeconds = $TimeoutSeconds
    singleTest = $target
} | ConvertTo-Json | Set-Content (Join-Path $dir 'run.json') -Encoding UTF8

function Start-Capture($case, $backend, $count, $filter = '') {
    $info = New-Object System.Diagnostics.ProcessStartInfo
    $info.FileName = $exe
    $info.Arguments = "--nocapture --color never --test-threads=$count $filter"
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $envs = $info.EnvironmentVariables
    foreach ($key in 'VK_LOADER_DRIVERS_DISABLE','VK_LOADER_DRIVERS_SELECT','VK_ICD_FILENAMES','VK_DRIVER_FILES','VK_ADD_DRIVER_FILES','WGPU_ADAPTER_NAME') {
        $envs.Remove($key)
    }
    $envs['WGPU_BACKEND'] = $backend
    $envs['KUI_CAPTURE_DIAGNOSTIC'] = $backend
    $envs['KUI_REQUIRE_GPU'] = $Adapter
    $envs['VK_LOADER_DEBUG'] = 'error,warn'
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $child = [Diagnostics.Process]::Start($info)
    # Drain both pipes immediately, even while the other process is running.
    [pscustomobject]@{
        Case = $case
        Child = $child
        Timer = $timer
        Stdout = $child.StandardOutput.ReadToEndAsync()
        Stderr = $child.StandardError.ReadToEndAsync()
    }
}

function Limit-Log([string]$contents) {
    if ($contents.Length -le 65536) { return $contents }
    $contents.Substring(0,32768) + "`n[truncated]`n" + $contents.Substring($contents.Length - 32768)
}

$expectedId = $null
$csv = Join-Path $dir 'trials.csv'
function Save-Capture($run, $overlap = $true) {
    $p = $run.Child
    $remaining = [Math]::Max(0, [int]($TimeoutSeconds * 1000 - $run.Timer.ElapsedMilliseconds))
    $finished = $p.WaitForExit($remaining)
    if (!$finished) {
        $p.Kill()
        if (!$p.WaitForExit(5000)) { throw "Could not stop $($run.Case)" }
    }
    $err = $run.Stderr.GetAwaiter().GetResult()
    $out = $run.Stdout.GetAwaiter().GetResult()
    $log = "$trial-$($run.Case).log"
    @((Limit-Log $err), '--- stdout ---', (Limit-Log $out)) |
        Set-Content (Join-Path $dir $log) -Encoding UTF8
    $ids = @([regex]::Matches($err, '\[F244\] adapter=([a-f0-9]+:[a-f0-9]+)') |
        ForEach-Object { $_.Groups[1].Value } | Sort-Object -Unique)
    $status = 'passed'
    if (!$finished) { $status = 'timeout' }
    elseif ($p.ExitCode) { $status = 'failed' }
    elseif (!$overlap) { $status = 'no-overlap' }
    elseif ($out -notmatch 'test result: ok\. [1-9]\d* passed' -or !$ids.Count) { $status = 'missing-evidence' }
    elseif ($ids.Count -ne 1 -or ($expectedId -and $expectedId -ne $ids[0])) { $status = 'gpu-changed' }
    else { $script:expectedId = $ids[0] }
    [pscustomobject]@{
        Trial = $trial
        Case = $run.Case
        Status = $status
        ExitCode = $p.ExitCode
        Gpu = $ids -join ','
        AmdExtensionWarning = $err -match 'loader_add_instance_extensions:.*amdvlk64\.dll'
        Log = $log
    } | Export-Csv -LiteralPath $csv -NoTypeInformation -Append
    $p.Dispose()
}

for ($trial = 1; $trial -le $Trials; $trial++) {
    Write-Host "Trial $trial of $Trials"
    Save-Capture (Start-Capture 'vk-parallel' 'vulkan' $Threads)
    Save-Capture (Start-Capture 'vk-serial' 'vulkan' 1)
    Save-Capture (Start-Capture 'dx12-parallel' 'dx12' $Threads)
    $load = Start-Capture 'vk-load' 'vulkan' $Threads
    try {
        $probe = Start-Capture 'vk-probe' 'vulkan' 1 "--exact $target"
        Save-Capture $probe (!$load.Child.HasExited)
    } finally { Save-Capture $load }
}
$results = Import-Csv -LiteralPath $csv
$results | Group-Object Case, Status, AmdExtensionWarning | Select-Object Count, Name | Format-Table
if ($results | Where-Object Status -ne 'passed') { exit 1 }
