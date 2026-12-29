param(
    [Parameter(Mandatory = $true)]
    [string]$Version,

    [string]$Stage,
    [string]$Output,
    [string]$WixBin = $env:WIX_BIN,
    [string]$Icon,
    [switch]$SkipIce
)

$ErrorActionPreference = 'Stop'

$scriptRoot = $PSScriptRoot
if (-not $Stage) { $Stage = Join-Path $scriptRoot '..\..\dist\windows\stage' }
if (-not $Output) { $Output = Join-Path $scriptRoot '..\..\dist\windows' }
if (-not $Icon) { $Icon = Join-Path $scriptRoot 'docforge.ico' }

function Resolve-FullPath([string]$path) {
    return [System.IO.Path]::GetFullPath($path)
}

$stagePath = Resolve-FullPath $Stage
$outputPath = Resolve-FullPath $Output
$iconPath = Resolve-FullPath $Icon
$wxsPath = Join-Path $PSScriptRoot 'docforge.wxs'

if (-not (Test-Path -LiteralPath $stagePath)) {
    throw "Payload stage directory was not found: $stagePath"
}
if (-not (Test-Path -LiteralPath $iconPath)) {
    throw "Application icon was not found: $iconPath"
}

function Find-WixBin([string]$explicit) {
    $candidates = @()
    if ($explicit) { $candidates += $explicit }
    if ($env:WIX_BIN) { $candidates += $env:WIX_BIN }
    foreach ($commandName in 'candle.exe', 'heat.exe', 'light.exe') {
        $command = Get-Command $commandName -ErrorAction SilentlyContinue
        if ($command) { $candidates += (Split-Path -Parent $command.Source) }
    }
    $candidates += @(
        'C:\Program Files (x86)\WiX Toolset v3.14\bin',
        'C:\Program Files\WiX Toolset v3.14\bin',
        (Join-Path $PSScriptRoot 'cache\tools\wix')
    )
    foreach ($candidate in $candidates) {
        if ($candidate -and (Test-Path -LiteralPath (Join-Path $candidate 'candle.exe')) -and
            (Test-Path -LiteralPath (Join-Path $candidate 'heat.exe')) -and
            (Test-Path -LiteralPath (Join-Path $candidate 'light.exe'))) {
            return $candidate
        }
    }
    $found = Get-ChildItem 'C:\Program Files (x86)' -Filter 'candle.exe' -Recurse -ErrorAction SilentlyContinue |
        Select-Object -First 1
    if ($found) { return (Split-Path -Parent $found.FullName) }
    $found = Get-ChildItem 'C:\Program Files' -Filter 'candle.exe' -Recurse -ErrorAction SilentlyContinue |
        Select-Object -First 1
    if ($found) { return (Split-Path -Parent $found.FullName) }
    throw 'WiX Toolset v3 was not found. Install it or pass -WixBin.'
}

$wixBin = Find-WixBin $WixBin
$candle = Join-Path $wixBin 'candle.exe'
$heat = Join-Path $wixBin 'heat.exe'
$light = Join-Path $wixBin 'light.exe'
$uiExtension = Join-Path $wixBin 'WixUIExtension.dll'
if (-not (Test-Path -LiteralPath $uiExtension)) {
    throw "WixUIExtension.dll was not found in $wixBin"
}

$outputPath = Resolve-FullPath $outputPath
New-Item -ItemType Directory -Force -Path $outputPath | Out-Null
$objPath = Join-Path $outputPath 'obj'
if (Test-Path -LiteralPath $objPath) {
    Remove-Item -LiteralPath $objPath -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $objPath | Out-Null

$resourcesWxs = Join-Path $objPath 'resources.wxs'
$resourcesWixobj = Join-Path $objPath 'resources.wixobj'
$mainWixobj = Join-Path $objPath 'docforge.wixobj'
$msiPath = Join-Path $outputPath "DocForge-$Version-x64.msi"
if (Test-Path -LiteralPath $msiPath) {
    Remove-Item -LiteralPath $msiPath -Force
}

Write-Host "Using WiX from $wixBin"
Write-Host "Stage: $stagePath"

& $heat dir (Join-Path $stagePath 'resources') `
    -cg ResourcesComponents `
    -dr ResourcesFolder `
    -gg `
    -scom -sreg -sfrag -srd `
    -var var.ResourcesDir `
    -out $resourcesWxs
if ($LASTEXITCODE -ne 0) {
    throw "heat.exe failed with exit code $LASTEXITCODE"
}

& $candle -nologo -arch x64 -ext WixUIExtension `
    "-dVersion=$Version" `
    "-dStageDir=$stagePath" `
    "-dResourcesDir=$(Join-Path $stagePath 'resources')" `
    "-dIconFile=$iconPath" `
    -out $mainWixobj $wxsPath
if ($LASTEXITCODE -ne 0) {
    throw "candle.exe (docforge.wxs) failed with exit code $LASTEXITCODE"
}

& $candle -nologo -arch x64 -ext WixUIExtension `
    "-dResourcesDir=$(Join-Path $stagePath 'resources')" `
    -out $resourcesWixobj $resourcesWxs
if ($LASTEXITCODE -ne 0) {
    throw "candle.exe (resources.wxs) failed with exit code $LASTEXITCODE"
}

$lightArguments = @(
    '-nologo',
    '-ext', 'WixUIExtension',
    '-dcl:high',
    '-spdb',
    '-out', $msiPath,
    $mainWixobj,
    $resourcesWixobj
)
if ($SkipIce) {
    $lightArguments += '-sval'
}

& $light @lightArguments
if ($LASTEXITCODE -ne 0) {
    throw "light.exe failed with exit code $LASTEXITCODE"
}
if (-not (Test-Path -LiteralPath $msiPath)) {
    throw "MSI was not produced: $msiPath"
}

$msi = Get-Item -LiteralPath $msiPath
Write-Host ("MSI built: {0} ({1:N1} MB)" -f $msi.FullName, ($msi.Length / 1MB))
