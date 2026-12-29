# System-wide install/upgrade/repair test. Run on a clean Windows test machine.
param(
    [Parameter(Mandatory = $true)][string]$Version,
    [string]$Output = (Join-Path $PSScriptRoot '..\..\dist\shortcut-test'),
    [string]$WixBin = $env:WIX_BIN
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'shortcut-checks.ps1')

function Invoke-Installer([string]$Arguments, [string]$Log) {
    $process = Start-Process msiexec.exe -ArgumentList "$Arguments /qn /norestart /l*v `"$Log`"" -Wait -PassThru
    if ($process.ExitCode -ne 0) {
        if (Test-Path -LiteralPath $Log) { Get-Content -LiteralPath $Log -Tail 120 }
        throw "Windows Installer failed with exit code $($process.ExitCode)"
    }
}

# The test uses the real installer authoring and a small executable payload,
# without fetching the third-party runtimes. Protect machines with an existing
# DocForge installation from the major-upgrade/uninstall test.
$existing = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*' -ErrorAction SilentlyContinue |
    Where-Object { $_.DisplayName -eq 'DocForge' }
if ($existing) { throw 'Run this MSI test on a clean Windows machine without DocForge installed.' }

$outputRoot = [IO.Path]::GetFullPath($Output)
$testRoot = Join-Path $outputRoot ([Guid]::NewGuid().ToString('N'))
$stage = Join-Path $testRoot 'stage'
$firstBuild = Join-Path $testRoot 'first'
$secondBuild = Join-Path $testRoot 'second'
$firstFolder = Join-Path $testRoot 'Custom install one'
$secondFolder = Join-Path $testRoot 'Custom install two'
New-Item -ItemType Directory -Force -Path $stage, (Join-Path $stage 'bin'), (Join-Path $stage 'resources\webview2') | Out-Null
# The content of these executables is immaterial to MSI shortcut resolution.
Copy-Item "$env:SystemRoot\System32\cmd.exe" (Join-Path $stage 'DocForge.exe')
Copy-Item "$env:SystemRoot\System32\cmd.exe" (Join-Path $stage 'bin\docforge.exe')
Set-Content -LiteralPath (Join-Path $stage 'README.md') -Value 'Installer shortcut test'
Set-Content -LiteralPath (Join-Path $stage 'THIRD_PARTY_NOTICES.md') -Value 'Test fixture only'
Set-Content -LiteralPath (Join-Path $stage 'resources\webview2\placeholder.txt') -Value 'Test fixture'
Copy-Item (Join-Path $PSScriptRoot 'vcredist\*.dll') $stage
Copy-Item (Join-Path $PSScriptRoot 'vcredist\*.dll') (Join-Path $stage 'bin')

$buildScript = Join-Path $PSScriptRoot 'build-msi.ps1'
& $buildScript -Version $Version -Stage $stage -Output $firstBuild -WixBin $WixBin
& $buildScript -Version $Version -Stage $stage -Output $secondBuild -WixBin $WixBin
$firstMsi = Join-Path $firstBuild "DocForge-$Version-x64.msi"
$secondMsi = Join-Path $secondBuild "DocForge-$Version-x64.msi"
$firstLog = Join-Path $testRoot 'first-install.log'
$upgradeLog = Join-Path $testRoot 'same-version-upgrade.log'
$repairLog = Join-Path $testRoot 'repair.log'
$uninstallLog = Join-Path $testRoot 'uninstall.log'
$installedMsi = $null

try {
    Invoke-Installer "/i `"$firstMsi`" INSTALLFOLDER=`"$firstFolder`"" $firstLog
    $installedMsi = $firstMsi
    Assert-DocForgeShortcuts -InstallFolder $firstFolder

    # The release permits same-version upgrades. Verify that links point to the
    # new location rather than remaining bound to the previous install path.
    Invoke-Installer "/i `"$secondMsi`" INSTALLFOLDER=`"$secondFolder`"" $upgradeLog
    $installedMsi = $secondMsi
    Assert-DocForgeShortcuts -InstallFolder $secondFolder
    if (Test-Path -LiteralPath (Join-Path $firstFolder 'DocForge.exe')) {
        throw 'The previous installation executable was not removed during upgrade.'
    }

    $links = Get-DocForgeShortcutPaths
    Remove-Item -LiteralPath $links.StartMenu, $links.Desktop -Force
    Invoke-Installer "/fs `"$secondMsi`"" $repairLog
    Assert-DocForgeShortcuts -InstallFolder $secondFolder

    Invoke-Installer "/x `"$secondMsi`"" $uninstallLog
    $installedMsi = $null
    Assert-DocForgeShortcuts -InstallFolder $secondFolder -Uninstalled
    if (Test-Path -LiteralPath $secondFolder) { throw 'Test installation directory still exists after uninstall.' }
    if (Test-Path -LiteralPath (Split-Path -Parent $links.StartMenu)) {
        throw 'DocForge Start Menu folder still exists after uninstall.'
    }
    Write-Host 'MSI shortcut install, same-version upgrade, repair and uninstall passed.'
} catch {
    $failure = $_
    foreach ($log in @($firstLog, $upgradeLog, $repairLog, $uninstallLog)) {
        if (Test-Path -LiteralPath $log) { Show-DocForgeShortcutDiagnostics -Log $log }
    }
    throw $failure
} finally {
    if ($installedMsi) {
        # Clean the test machine even when shortcut assertions fail.
        try { Invoke-Installer "/x `"$installedMsi`"" (Join-Path $testRoot 'cleanup.log') }
        catch { Write-Warning "Test cleanup failed: $_" }
    }
}
