# Exercise the per-user installer on a fresh Windows release runner.
param([Parameter(Mandatory)][string]$Installer)
$ErrorActionPreference = 'Stop'
$dir = Join-Path $env:LOCALAPPDATA 'Programs\Kui'
$classes = 'HKCU:\Software\Classes'
$app = "$classes\Applications\kui-desktop.exe"
$caps = 'Software\Kui\Capabilities'
$registered = 'HKCU:\Software\RegisteredApplications'

if ((Test-Path "$classes\kui") -or (Test-Path "$classes\Kui.DocumentURL") -or (Test-Path $dir) -or (Test-Path $app) -or (Test-Path "HKCU:\$caps")) {
    throw 'Run this test on a clean runner without Kui installed.'
}

function Invoke-Setup([string]$Path) {
    $process = Start-Process -FilePath $Path -ArgumentList '/S' -Wait -PassThru
    if ($process.ExitCode -ne 0) { throw "Setup failed for $Path" }
}

function Assert-Value([string]$Path, [string]$Name, [string]$Value) {
    $key = Get-Item -LiteralPath $Path
    if ($null -eq $key.GetValue($Name) -or $key.GetValue($Name) -ne $Value) {
        throw "Unexpected registry value for $Path ($Name)"
    }
}

Invoke-Setup $Installer
try {
    $exe = Join-Path $dir 'kui-desktop.exe'
    if (!(Test-Path $exe)) { throw "Missing $exe" }
    $command = '"{0}" "%1"' -f $exe
    $linkCommand = '"{0}" --open-url "%1"' -f $exe
    Assert-Value "HKCU:\$caps\URLAssociations" 'kui' 'Kui.DocumentURL'
    foreach ($scheme in 'kui', 'Kui.DocumentURL') {
        Assert-Value "$classes\$scheme" 'URL Protocol' ''
        Assert-Value "$classes\$scheme\shell\open\command" '' $linkCommand
    }
    Assert-Value $registered 'Kui' $caps
    Assert-Value "$app\shell\open\command" '' $command
    foreach ($ext in 'kui', 'kuitrace') {
        Assert-Value "$app\SupportedTypes" ".$ext" ''
        Assert-Value "HKCU:\$caps\FileAssociations" ".$ext" "Kui.$ext"
        Assert-Value "$classes\.$ext\OpenWithProgids" "Kui.$ext" ''
        Assert-Value "$classes\Kui.$ext\shell\open\command" '' $command
    }
} finally {
    Invoke-Setup (Join-Path $dir 'Uninstall.exe')
}
foreach ($path in $exe, $app, "HKCU:\$caps", "$classes\Kui.kui", "$classes\Kui.kuitrace", "$classes\kui", "$classes\Kui.DocumentURL") {
    if (Test-Path $path) { throw "Uninstall left $path behind" }
}
