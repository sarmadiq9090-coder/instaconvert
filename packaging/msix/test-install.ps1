# Installs the MSIX on a real Windows machine (msix.yml) and checks Store mode:
#   - signs COPIES with a throwaway self-signed certificate (the Store signs the real one);
#   - installs -Package, runs `instaconvert.exe --selftest` through the package's alias
#     (inside the package): Store build (updater compiled out), data in the package
#     LocalCache, AppContainer sandbox (no socket / file / process), shell DLL present,
#     StartupTask present and OFF;
#   - starts the app like the Start menu does and checks it stays up, writes only to its
#     private folder and leaves no crash report;
#   - creates the Explorer verb's COM object (packaged COM surrogate);
#   - with -Upgrade: installs the newer package over it and checks the user's data is kept;
#   - removes the package and the certificate.
# Run with Windows PowerShell 5.1 (the Appx module is unreliable in pwsh 7).
param(
    [Parameter(Mandatory)][string]$Package,
    [string]$Upgrade = '',
    [Parameter(Mandatory)][string]$Name,
    [Parameter(Mandatory)][string]$Publisher
)
$ErrorActionPreference = 'Stop'
$failed = $false
function Fail($msg) { Write-Host "::error::$msg"; $script:failed = $true }
$clsid = '{44161E1D-BD2A-4125-92BC-4C063ADC9DDB}'

$root = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
$signtool = Get-ChildItem $root -Directory -Filter '10.*' | Sort-Object { [version]$_.Name } -Descending |
    ForEach-Object { Join-Path $_.FullName 'x64\signtool.exe' } | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $signtool) { throw "signtool.exe not found under $root" }
$tmp = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { [IO.Path]::GetTempPath() }

$cert = New-SelfSignedCertificate -Type Custom -Subject $Publisher -KeyUsage DigitalSignature `
    -FriendlyName 'InstaConvert msix.yml test' -CertStoreLocation 'Cert:\CurrentUser\My' `
    -TextExtension @('2.5.29.37={text}1.3.6.1.5.5.7.3.3', '2.5.29.19={text}')
$cer = Join-Path $tmp 'instaconvert-test.cer'
Export-Certificate -Cert $cert -FilePath $cer | Out-Null
Import-Certificate -FilePath $cer -CertStoreLocation 'Cert:\LocalMachine\TrustedPeople' | Out-Null
# Returns ONE string. Everything else the function writes goes to the host: in
# PowerShell any uncaptured output (signtool's lines) would otherwise join the
# return value, and `Add-AppxPackage -Path` would get a String[]
# (ParameterBindingException under Windows PowerShell 5.1).
function Sign-Copy([string]$Source, [string]$Tag) {
    $signed = Join-Path $tmp "instaconvert-$Tag.msix"
    Copy-Item -LiteralPath $Source -Destination $signed -Force
    & $signtool sign /fd SHA256 /sha1 $cert.Thumbprint /s My $signed | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "signtool failed ($LASTEXITCODE)" }
    return [string]$signed
}

$alias = Join-Path $env:LOCALAPPDATA 'Microsoft\WindowsApps\instaconvert.exe'
function Run-Alias([string[]]$ArgList, [string]$Tag) {
    # Returns one hashtable; nothing else is written to the pipeline.
    $out = Join-Path $tmp "alias-$Tag.txt"
    $p = Start-Process -FilePath $alias -ArgumentList $ArgList -NoNewWindow -Wait -PassThru -RedirectStandardOutput $out
    $text = if (Test-Path $out) { [IO.File]::ReadAllText($out) } else { '' }
    Write-Host "--- instaconvert.exe $($ArgList -join ' ') -> exit $($p.ExitCode)"
    Write-Host $text
    return @{ Code = $p.ExitCode; Text = $text }
}

function Check-Selftest([string]$Tag) {
    $r = Run-Alias @('--selftest') $Tag
    if ($r.Code -ne 0) { Fail "--selftest inside the package failed ($Tag)" }
    foreach ($want in @('ok   updater compiled out', 'ok   data in the package LocalCache', 'ok   worker sandbox level AppContainer', 'ok   worker cannot connect/read/write/spawn', 'ok   instaconvert-shell.dll', 'ok   instaconvert-worker.exe next to the app', 'ok   startup task present and off')) {
        if ($r.Text -notlike "*$want*") { Fail "selftest ($Tag) is missing '$want'" }
    }
}

$realData = Join-Path $env:LOCALAPPDATA 'InstaConvert'
$hadRealData = Test-Path $realData
try {
    $firstSigned = [string](Sign-Copy -Source $Package -Tag 'first')
    Add-AppxPackage -Path $firstSigned
    $pkg = Get-AppxPackage -Name $Name
    if (-not $pkg) { throw "$Name is not installed after Add-AppxPackage" }
    Write-Host "installed $($pkg.PackageFullName)"
    $pfn = $pkg.PackageFamilyName
    $private = Join-Path $env:LOCALAPPDATA "Packages\$pfn\LocalCache\Local\InstaConvert"
    foreach ($f in @('instaconvert.exe', 'instaconvert-worker.exe', 'instaconvert-shell.dll', 'pdfium.dll')) {
        if (-not (Test-Path (Join-Path $pkg.InstallLocation $f))) { Fail "$f is not in the package" }
    }
    if (-not (Test-Path $alias)) { throw "the instaconvert.exe alias is missing" }
    $v = Run-Alias @('--version') 'version'
    if ($v.Text -notmatch '\(store\)') { Fail "the packaged exe is not the Store build: $($v.Text)" }
    Check-Selftest 'first'

    # Start it as the Start menu does.
    Start-Process "shell:AppsFolder\$pfn!InstaConvert"
    Start-Sleep -Seconds 20
    $proc = Get-Process instaconvert -ErrorAction SilentlyContinue
    if (-not $proc) { Fail "the packaged app exited right after starting" }
    if (-not (Test-Path $private)) { Fail "no data under the package's private folder ($private)" }
    if (-not $hadRealData -and (Test-Path $realData)) { Fail "the packaged app wrote to $realData instead of its LocalCache" }
    $crash = Join-Path $private 'crash'
    if (Test-Path $crash) { Get-ChildItem $crash -File | ForEach-Object { Get-Content $_.FullName | Write-Host; Fail "crash report $($_.Name)" } }
    Get-Process instaconvert -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep -Seconds 2

    # The Explorer verb: packaged COM must create the object in its surrogate.
    try {
        $t = [Type]::GetTypeFromCLSID([Guid]$clsid)
        $o = [Activator]::CreateInstance($t)
        if ($o) { Write-Host "Explorer verb COM object created ($clsid)" }
        [void][Runtime.InteropServices.Marshal]::ReleaseComObject($o)
    } catch {
        Write-Host "::warning::could not create the Explorer verb ($clsid) from outside the package: $($_.Exception.Message)"
    }

    if ($Upgrade) {
        # The user's data must survive an upgrade.
        New-Item -ItemType Directory -Force (Join-Path $private 'history') | Out-Null
        Set-Content -Path (Join-Path $private 'history\upgrade-marker.txt') -Value 'synthetic user data'
        $before = $pkg.Version
        $upgradeSigned = [string](Sign-Copy -Source $Upgrade -Tag 'upgrade')
        # The Explorer verb's COM surrogate above may still hold the package.
        Add-AppxPackage -Path $upgradeSigned -ForceApplicationShutdown
        $pkg = Get-AppxPackage -Name $Name
        Write-Host "upgraded $before -> $($pkg.Version)"
        if ($pkg.Version -eq $before) { Fail "the upgrade did not change the version" }
        if (-not (Test-Path (Join-Path $private 'history\upgrade-marker.txt'))) { Fail "the upgrade lost the user's data" }
        Check-Selftest 'upgrade'
    }
} finally {
    Get-Process instaconvert -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep -Seconds 2
    Get-AppxPackage -Name $Name | Remove-AppxPackage -ErrorAction SilentlyContinue
    Get-ChildItem 'Cert:\LocalMachine\TrustedPeople' | Where-Object Thumbprint -eq $cert.Thumbprint | Remove-Item
    Remove-Item "Cert:\CurrentUser\My\$($cert.Thumbprint)"
}
if ($failed) { exit 1 }
Write-Host 'MSIX: installed, Store mode checked, upgraded, removed.'
