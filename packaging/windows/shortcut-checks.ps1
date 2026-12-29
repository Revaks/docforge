# Shared installation checks for the full release and the lightweight MSI test.
function Get-DocForgeShortcutPaths {
    $programs = [Environment]::GetFolderPath([Environment+SpecialFolder]::CommonPrograms)
    $desktop = [Environment]::GetFolderPath([Environment+SpecialFolder]::CommonDesktopDirectory)
    if (-not $programs -or -not $desktop) {
        throw 'Windows did not resolve the all-users Start Menu and Desktop folders.'
    }
    [pscustomobject]@{
        StartMenu = Join-Path $programs 'DocForge\DocForge.lnk'
        Desktop = Join-Path $desktop 'DocForge.lnk'
    }
}

function Assert-DocForgeShortcuts {
    param(
        [Parameter(Mandatory = $true)][string]$InstallFolder,
        [switch]$Uninstalled
    )

    $folder = [IO.Path]::GetFullPath($InstallFolder).TrimEnd([char[]]@('\', '/'))
    $links = Get-DocForgeShortcutPaths
    $paths = @($links.StartMenu, $links.Desktop)
    if ($Uninstalled) {
        foreach ($link in $paths) {
            if (Test-Path -LiteralPath $link) { throw "Shortcut still exists after uninstall: $link" }
        }
        return
    }

    $expected = Join-Path $folder 'DocForge.exe'
    if (-not (Test-Path -LiteralPath $expected -PathType Leaf)) {
        throw "Installed desktop executable not found: $expected"
    }
    $shell = New-Object -ComObject WScript.Shell
    try {
        foreach ($link in $paths) {
            if (-not (Test-Path -LiteralPath $link -PathType Leaf)) {
                throw "All-users shortcut not found: $link"
            }
            $shortcut = $shell.CreateShortcut($link)
            $actualTarget = if ($shortcut.TargetPath) { [IO.Path]::GetFullPath([Environment]::ExpandEnvironmentVariables($shortcut.TargetPath)) } else { '' }
            $actualFolder = if ($shortcut.WorkingDirectory) { [IO.Path]::GetFullPath([Environment]::ExpandEnvironmentVariables($shortcut.WorkingDirectory)).TrimEnd([char[]]@('\', '/')) } else { '' }
            if ($actualTarget -ne $expected) {
                throw "Incorrect shortcut target at ${link}: '$($shortcut.TargetPath)', expected '$expected'"
            }
            if ($actualFolder -ne $folder) {
                throw "Incorrect shortcut working directory at ${link}: '$($shortcut.WorkingDirectory)', expected '$folder'"
            }
            if ($shortcut.Arguments) { throw "Unexpected shortcut arguments at ${link}: $($shortcut.Arguments)" }
            Write-Host "Verified all-users shortcut: $link -> $expected"
            [void][Runtime.InteropServices.Marshal]::ReleaseComObject($shortcut)
        }
    } finally {
        [void][Runtime.InteropServices.Marshal]::ReleaseComObject($shell)
    }
}

function Show-DocForgeShortcutDiagnostics {
    param([string]$Log)
    if ($Log -and (Test-Path -LiteralPath $Log)) {
        Write-Host "Shortcut-related lines in $Log"
        Select-String -Path $Log -Pattern 'Shortcut|ProgramMenuFolder|DesktopFolder|ALLUSERS|Return value 3' -ErrorAction SilentlyContinue |
            Select-Object -Last 100 | ForEach-Object { Write-Host $_.Line }
        Get-Content -LiteralPath $Log -Tail 80
    }
    $links = Get-DocForgeShortcutPaths
    Write-Host "Expected common Start Menu shortcut: $($links.StartMenu)"
    Write-Host "Expected common Desktop shortcut: $($links.Desktop)"
    $roots = @(
        [Environment]::GetFolderPath('CommonPrograms'),
        [Environment]::GetFolderPath('Programs'),
        [Environment]::GetFolderPath('CommonDesktopDirectory'),
        [Environment]::GetFolderPath('DesktopDirectory')
    ) | Where-Object { $_ -and (Test-Path -LiteralPath $_) } | Select-Object -Unique
    foreach ($root in $roots) {
        Get-ChildItem -LiteralPath $root -Recurse -Filter 'DocForge*.lnk' -ErrorAction SilentlyContinue |
            ForEach-Object { Write-Host "Found $($_.FullName)" }
    }
}

# Full-package smoke check. The lightweight MSI fixture deliberately uses a
# substitute executable, so only the release job calls this function.
function Assert-DocForgeShortcutLaunch {
    param([Parameter(Mandatory = $true)][string]$InstallFolder)

    $expected = Join-Path ([IO.Path]::GetFullPath($InstallFolder)) 'DocForge.exe'
    $links = Get-DocForgeShortcutPaths
    if (-not ('DocForgeTest.WindowNative' -as [type])) {
        Add-Type -Namespace DocForgeTest -Name WindowNative -MemberDefinition @'
[System.Runtime.InteropServices.DllImport("user32.dll", CharSet = System.Runtime.InteropServices.CharSet.Unicode)]
public static extern int GetClassName(System.IntPtr hWnd, System.Text.StringBuilder className, int maxCount);
'@
    }
    function Get-TestDesktopProcess {
        Get-Process -Name DocForge -ErrorAction SilentlyContinue |
            Where-Object { $_.Path -eq $expected }
    }

    try {
        # Exercise the installed shell link, not an exe invoked directly by CI.
        Start-Process -FilePath $links.StartMenu
        $deadline = (Get-Date).AddSeconds(60)
        do {
            foreach ($desktop in @(Get-TestDesktopProcess)) {
                $desktop.Refresh()
                $handle = $desktop.MainWindowHandle
                if ($handle -eq [IntPtr]::Zero) { continue }
                $className = [Text.StringBuilder]::new(256)
                [void][DocForgeTest.WindowNative]::GetClassName($handle, $className, $className.Capacity)
                # An error message box also has the title DocForge. Require a
                # real application window and an answering embedded server.
                if ($className.ToString() -eq '#32770' -or $desktop.MainWindowTitle -notlike 'DocForge*') { continue }
                foreach ($connection in @(Get-NetTCPConnection -OwningProcess $desktop.Id -State Listen -ErrorAction SilentlyContinue)) {
                    if ($connection.LocalAddress -ne '127.0.0.1') { continue }
                    try {
                        $health = Invoke-RestMethod "http://127.0.0.1:$($connection.LocalPort)/health" -TimeoutSec 2
                        if ($health.application -eq 'DocForge' -and $health.status -eq 'ok') {
                            Write-Host "DocForge launched from the installed shortcut (PID $($desktop.Id), local server $($connection.LocalPort))."
                            return
                        }
                    } catch { }
                }
            }
            Start-Sleep -Milliseconds 500
        } while ((Get-Date) -lt $deadline)
        throw 'DocForge did not open an application window and answering local server when launched from its Start Menu shortcut.'
    } finally {
        foreach ($desktop in @(Get-TestDesktopProcess)) {
            [void]$desktop.CloseMainWindow()
            if (-not $desktop.WaitForExit(5000)) { Stop-Process -Id $desktop.Id -Force -ErrorAction SilentlyContinue }
        }
    }
}
