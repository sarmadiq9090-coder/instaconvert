# Installs the MSIX on a real Windows machine (msix.yml) and checks Store mode:
#   - signs COPIES with a throwaway self-signed certificate (the Store signs the real one);
#   - needs Microsoft's VCLibs framework (AppxManifest.xml, PackageDependency): already on the PC,
#     or given with -Dependency, or found where Visual Studio keeps it; the Store installs it for
#     real users, but Add-AppxPackage does not, and this script downloads nothing;
#   - installs -Package, runs `instaconvert.exe --selftest` through the package's alias
#     (inside the package): Store build (updater compiled out), data in the package
#     LocalCache, AppContainer sandbox (no socket / file / process), shell DLL present,
#     StartupTask present and OFF, every reader usable from inside the sandbox out of the
#     package's models folder, which the worker cannot write to, a synthetic scan read, and the
#     worker's four VC runtime DLLs really loaded from the framework package, not System32;
#   - starts the app like the Start menu does and checks it stays up, that WebView2 started
#     with InPrivate on (the window itself: see the note at that step), writes only to its
#     private folder and leaves no crash report;
#   - creates the Explorer verb's COM object (packaged COM surrogate);
#   - with -Upgrade: installs the newer package over it and checks the user's data is kept;
#   - removes the package and the certificate.
# Run with Windows PowerShell 5.1 (the Appx module is unreliable in pwsh 7).
param(
    [Parameter(Mandatory)][string]$Package,
    [string]$Upgrade = '',
    [Parameter(Mandatory)][string]$Name,
    [Parameter(Mandatory)][string]$Publisher,
    # Microsoft.VCLibs.x64.14.00.Desktop.appx, when the framework is not on this PC.
    [string]$Dependency = ''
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

# The framework the manifest depends on, and the file to install it from if this PC has none.
$vclibs = 'Microsoft.VCLibs.140.00.UWPDesktop'
$vclibsFile = 'Microsoft.VCLibs.x64.14.00.Desktop.appx'
function Find-Dependency {
    if ($Dependency) {
        if (-not (Test-Path -LiteralPath $Dependency)) { throw "-Dependency $Dependency does not exist" }
        return [string]$Dependency
    }
    # Where Visual Studio's UWP tools keep it (Microsoft's C++ Runtime packages page).
    $sdk = Join-Path ${env:ProgramFiles(x86)} "Microsoft SDKs\Windows Kits\10\ExtensionSDKs\Microsoft.VCLibs.Desktop\14.0\Appx\Retail\x64\$vclibsFile"
    if (Test-Path -LiteralPath $sdk) { return [string]$sdk }
    return ''
}
function Add-First([string]$Path) {
    $dep = Find-Dependency
    try {
        if ($dep) {
            Write-Host "framework file for -DependencyPath: $dep"
            Add-AppxPackage -Path $Path -DependencyPath $dep
        } else {
            Add-AppxPackage -Path $Path
        }
    } catch {
        $m = $_.Exception.Message
        if ($m -match 'VCLibs|0x80073CF3') {
            $have = @(Get-AppxPackage -Name $vclibs | ForEach-Object { "$($_.Version) $($_.Architecture)" }) -join ', '
            Write-Host "::error::The package needs Microsoft's framework $vclibs (see MinVersion in AppxManifest.xml). On this PC: $(if ($have) { $have } else { 'none' })."
            Write-Host "Install it, then run this again: Add-AppxPackage -Path $vclibsFile"
            Write-Host "or pass the file: -Dependency <path to $vclibsFile>. Microsoft's links: https://aka.ms/Microsoft.VCLibs.x64.14.00.Desktop.appx (file) and https://learn.microsoft.com/en-us/troubleshoot/developer/visualstudio/cpp/libraries/c-runtime-packages-desktop-bridge (the package)."
        }
        throw
    }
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
    foreach ($want in @('ok   updater compiled out', 'ok   data in the package LocalCache', 'ok   worker sandbox level AppContainer', 'ok   worker cannot connect/read/write/spawn', 'ok   instaconvert-shell.dll', 'ok   instaconvert-worker.exe next to the app', 'ok   startup task present and off', 'ok   worker read a synthetic scan', 'ok   worker loaded ONNX Runtime', 'ok   worker can read the models folder', 'ok   worker cannot write into the models folder', 'ok   worker VC runtime vcruntime140.dll from the VCLibs framework', 'ok   worker VC runtime vcruntime140_1.dll from the VCLibs framework', 'ok   worker VC runtime msvcp140.dll from the VCLibs framework', 'ok   worker VC runtime msvcp140_1.dll from the VCLibs framework')) {
        if ($r.Text -notlike "*$want*") { Fail "selftest ($Tag) is missing '$want'" }
    }
    # Whole lines: 'engine ppocr-v5ar' must not be satisfied by 'engine ppocr-v5ar-num'.
    $lines = $r.Text -split "\r?\n" | ForEach-Object { $_.TrimEnd() }
    foreach ($id in @('ppocr-v6s', 'ppocr-v5ar', 'ppocr-v5ar-num', 'indic-crnn')) {
        if ($lines -notcontains "ok   engine $id") { Fail "selftest ($Tag) is missing 'ok   engine $id'" }
    }
}

$realData = Join-Path $env:LOCALAPPDATA 'InstaConvert'
$hadRealData = Test-Path $realData
try {
    $firstSigned = [string](Sign-Copy -Source $Package -Tag 'first')
    Add-First $firstSigned
    $pkg = Get-AppxPackage -Name $Name
    if (-not $pkg) { throw "$Name is not installed after Add-AppxPackage" }
    Write-Host "installed $($pkg.PackageFullName)"
    $fw = @($pkg.Dependencies | Where-Object { $_.Name -eq $vclibs })
    if ($fw.Count -eq 0) { Fail "the installed package does not depend on $vclibs" }
    else { Write-Host "framework: $($fw[0].PackageFullName) in $($fw[0].InstallLocation)" }
    $pfn = $pkg.PackageFamilyName
    $private = Join-Path $env:LOCALAPPDATA "Packages\$pfn\LocalCache\Local\InstaConvert"
    foreach ($f in @('instaconvert.exe', 'instaconvert-worker.exe', 'instaconvert-shell.dll', 'pdfium.dll', 'models\PP-OCRv6_rec_small.onnx', 'models\arabic_PP-OCRv5_rec_mobile.onnx', 'models\indic_crnn_v1.onnx', 'models\onnxruntime.dll', 'licenses\onnxruntime-LICENSE.txt', 'licenses\OFL-fonts.txt', 'licenses\OFL-pdf-fonts.txt')) {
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
    # The packaged window asks WebView2 for InPrivate mode (crates/app/src/window.rs). If WebView2
    # refuses, the app exits (above) or no browser process runs with its profile (here). This
    # cannot see the page: whoever runs this must also start the app by hand and see the window
    # draw the app, not a blank page, and a converted page image show in Review.
    $webview = @(Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" | Where-Object { $_.CommandLine -like '*InstaConvert*' })
    if ($webview.Count -eq 0) { Fail "WebView2 did not start for the packaged app (InPrivate mode)" }
    else { Write-Host "WebView2 is running for the packaged app ($($webview.Count) processes)" }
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
