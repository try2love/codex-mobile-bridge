param(
    [switch]$CurrentProfile,
    [ValidateRange(1, 120)][int]$StartupTimeoutSeconds = 30,
    [ValidateRange(1, 120)][int]$ExitTimeoutSeconds = 20
)

$ErrorActionPreference = 'Stop'
if ($CurrentProfile) {
    if ($env:GITHUB_ACTIONS -or (Get-Process 'Codex Mobile Bridge','bridge-desktop' -ErrorAction SilentlyContinue)) {
        throw 'Current-profile smoke requires a local session with Bridge closed.'
    }
} elseif ($env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_OS -cne 'Windows' -or $env:BRIDGE_RUNNER_ENVIRONMENT -cne 'github-hosted') {
    throw 'This smoke test requires a disposable GitHub-hosted Windows runner. For an existing local Rust profile use -CurrentProfile.'
}
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
# npm can pass a parent PowerShell Core module path to Windows PowerShell.
foreach ($name in 'Microsoft.PowerShell.Utility','Microsoft.PowerShell.Archive') {
    Import-Module (Join-Path $PSHOME "Modules\$name\$name.psd1")
}

$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).ProviderPath
$archive = Join-Path $repo 'dist\rust-windows\bridge-desktop-windows-x64.zip'
$checksum = (Get-Content -LiteralPath "$archive.sha256" -Raw).Trim()
if ($checksum -cnotmatch '^([0-9a-f]{64})  bridge-desktop-windows-x64\.zip$') {
    throw 'Invalid Rust Windows candidate checksum sidecar.'
}
if ((Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash.ToLowerInvariant() -cne $Matches[1]) {
    throw 'Rust Windows candidate checksum mismatch.'
}

function Get-EmptyProfilePath([Environment+SpecialFolder]$Folder, [string]$RelativePath) {
    $base = [Environment]::GetFolderPath($Folder)
    if ([string]::IsNullOrWhiteSpace($base)) { throw "Windows folder unavailable: $Folder" }
    $candidate = Join-Path $base $RelativePath
    if (Test-Path -LiteralPath $candidate) { throw "Existing user profile in $Folder. Refusing lifecycle smoke." }
    return $candidate
}

$relative = 'org.codexmobilebridge.rust.preview\rust-gateway'
if ($CurrentProfile) {
    $rustProfile = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) $relative
    foreach ($file in '.rust-gateway-v1','profile.json','desktop-appearance.json') {
        if (-not (Test-Path -LiteralPath (Join-Path $rustProfile $file) -PathType Leaf)) {
            throw 'Use an initialized Rust desktop profile for local smoke.'
        }
    }
} else {
    $rustProfile = Get-EmptyProfilePath LocalApplicationData $relative
    $null = Get-EmptyProfilePath ApplicationData 'codex-mobile-bridge-desktop'
    $null = Get-EmptyProfilePath UserProfile '.codex'
}

function Get-ProfileState {
    $files = if ($CurrentProfile) { 'gateway.log','profile.json','desktop-appearance.json' } else { 'gateway.log' }
    foreach ($name in $files) {
        $path = Join-Path $rustProfile $name
        if (Test-Path -LiteralPath $path -PathType Leaf) {
            "$name=$((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash)"
        }
    }
}
$initialState = (Get-ProfileState) -join ','

function Test-ConsoleReady([Diagnostics.Process]$Desktop) {
    # A transient window may be visible before the WebView2 host takes over.
    $handle = $Desktop.MainWindowHandle
    if ($handle -eq [IntPtr]::Zero -or !$Desktop.MainWindowTitle -or !$Desktop.Responding) { return $false }
    try {
        $window = [System.Windows.Automation.AutomationElement]::FromHandle($handle)
        if (!$window -or $window.Current.ProcessId -ne $Desktop.Id) { return $false }
        $id = [System.Windows.Automation.AutomationElement]::AutomationIdProperty
        foreach ($name in 'project-home','hero-port-chip','start') {
            $condition = [System.Windows.Automation.PropertyCondition]::new($id, $name)
            $button = $window.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
            if (!$button -or $button.Current.IsEnabled -ne ($name -eq 'project-home')) { return $false }
        }
        $Desktop.Refresh()
        return $Desktop.MainWindowHandle -eq $handle
    } catch [System.Windows.Automation.ElementNotAvailableException] {
        return $false
    }
}

function Assert-DesktopOnly([Diagnostics.Process]$Desktop) {
    $Desktop.Refresh()
    if ($Desktop.HasExited) { throw "Unexpected desktop exit: $($Desktop.ExitCode)" }
    $listeners = Get-NetTCPConnection -State Listen -ErrorAction Stop
    if ($listeners.OwningProcess -contains $Desktop.Id) { throw 'Desktop opened a TCP listener.' }
    $children = Get-CimInstance Win32_Process -Filter "ParentProcessId = $($Desktop.Id)" -ErrorAction Stop |
        Where-Object { $_.CreationDate -ge $Desktop.StartTime }
    if ($children.Name -match '^(python(w|3)?|electron|codex-mobile-gateway|bridge-gatewayd?|bridge-cli)\.exe$') {
        throw 'Desktop started a legacy runtime or service.'
    }
    if ($children.Name -notcontains 'msedgewebview2.exe') { throw 'Missing WebView2 host.' }
    if (((Get-ProfileState) -join ',') -cne $initialState) { throw 'Unexpected Gateway log or profile change.' }
    foreach ($child in $children) {
        if ($child.Name -eq 'msedgewebview2.exe') {
            Get-Process -Id $child.ProcessId -ErrorAction Stop
        }
    }
}

function Test-LaunchAndClose([Diagnostics.ProcessStartInfo]$StartInfo, [int]$Cycle) {
    $webviews = @()
    $desktop = [Diagnostics.Process]::Start($StartInfo)
    if ($null -eq $desktop) { throw 'Desktop failed to start.' }
    try {
        $timer = [Diagnostics.Stopwatch]::StartNew()
        do {
            $desktop.Refresh()
            if ($desktop.HasExited) { throw "Desktop exited during startup: $($desktop.ExitCode)" }
            if (Test-ConsoleReady $desktop) { break }
            if ($timer.Elapsed.TotalSeconds -ge $StartupTimeoutSeconds) { throw 'The original desktop controls did not become ready.' }
            Start-Sleep -Milliseconds 200
        } while ($true)
        $webviews = @(Assert-DesktopOnly $desktop)
        if (-not (Test-Path -LiteralPath $rustProfile -PathType Container)) { throw 'Rust profile was not initialized.' }
        $desktop.Refresh()
        if (!(Test-ConsoleReady $desktop) -or !$desktop.CloseMainWindow()) { throw 'Desktop did not accept normal window close.' }
        if (-not $desktop.WaitForExit($ExitTimeoutSeconds * 1000)) { throw 'Desktop did not exit after window close.' }
        if ($desktop.ExitCode -ne 0) { throw "Desktop shutdown failed: $($desktop.ExitCode)" }
        # The WebView2 browser owns the profile lock until after the parent exits.
        foreach ($browser in $webviews) {
            if (!$browser.WaitForExit($ExitTimeoutSeconds * 1000)) { throw 'WebView2 did not release the test profile.' }
        }
        if (((Get-ProfileState) -join ',') -cne $initialState) { throw 'Unexpected Gateway log or profile change during shutdown.' }
        Write-Output "Windows desktop cycle $Cycle passed with the original controls, disabled Gateway actions, no listener and exit code 0."
    } finally {
        try {
            if (-not $desktop.HasExited) {
                $desktop.Refresh()
                $null = $desktop.CloseMainWindow()
                if (-not $desktop.WaitForExit(5000)) {
                    $desktop.Kill()
                    if (-not $desktop.WaitForExit(5000)) { throw 'Could not clean up the smoke process.' }
                }
            }
        } finally {
            foreach ($browser in $webviews) {
                if (-not $browser.HasExited) { $null = $browser.WaitForExit(5000) }
                $browser.Dispose()
            }
            $desktop.Dispose()
        }
    }
}

$temporaryRoot = Join-Path $repo '.tmp'
$directory = [IO.Directory]::CreateDirectory($temporaryRoot)
if ($directory.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Linked temporary root.' }
$fixture = Join-Path $temporaryRoot ('rust-windows-runtime-' + [Guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $fixture
$smokeFailure = $null
try {
    Expand-Archive -LiteralPath $archive -DestinationPath $fixture
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = Join-Path $fixture 'Codex Mobile Bridge.exe'
    $start.WorkingDirectory = $fixture
    $start.UseShellExecute = $false
    $start.EnvironmentVariables['WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS'] = '--force-renderer-accessibility'
    $start.EnvironmentVariables['WEBVIEW2_USER_DATA_FOLDER'] = Join-Path $fixture 'WebView2'
    Test-LaunchAndClose $start 1
    Test-LaunchAndClose $start 2
} catch {
    $smokeFailure = $_
    throw
} finally {
    # The renderer can release its profile after the browser process exits.
    $cleanup = [Diagnostics.Stopwatch]::StartNew()
    while (Test-Path -LiteralPath $fixture) {
        $resolved = (Resolve-Path -LiteralPath $fixture).ProviderPath
        if ($resolved -ne $fixture -or (Split-Path -Parent $resolved) -ne $temporaryRoot) {
            throw 'Refusing to remove a fixture outside the temporary directory.'
        }
        foreach ($item in @($temporaryRoot, $resolved)) {
            if ((Get-Item -LiteralPath $item -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
                throw 'Refusing to clean up a linked directory.'
            }
        }
        foreach ($entry in Get-ChildItem -LiteralPath $resolved -Recurse -Force) {
            if ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Linked runtime fixture entry.' }
        }
        try {
            Remove-Item -LiteralPath $resolved -Recurse -Force
            break
        } catch [IO.IOException] {
            if ($cleanup.Elapsed.TotalSeconds -ge $ExitTimeoutSeconds) {
                if ($null -eq $smokeFailure) { throw }
                Write-Warning "Temporary profile cleanup failed: $_"
                break
            }
            Start-Sleep -Milliseconds 200
        }
    }
}
