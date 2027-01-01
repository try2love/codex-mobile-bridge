param(
    [string]$HistoryDirectory,
    [ValidateSet('2.2.2', '2.2.3')][string]$HistoryVersion = '2.2.2'
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).ProviderPath
$id = [Guid]::NewGuid()
$dist = Join-Path $repo 'dist\rust-windows'
$stage = Join-Path $dist ('.package.' + $id.ToString('N'))
$payload = Join-Path $stage 'payload'
$install = Join-Path $stage 'isolated install\Codex Mobile Bridge'
$registered = "HKCU:\Software\$id"
$uninstall = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$id"
$uninstaller = Join-Path $install 'Uninstall Codex Mobile Bridge.exe'
$cache = Join-Path $env:LOCALAPPDATA "cmb-fixture-$id-updater"
$legacyCache = Join-Path $env:LOCALAPPDATA 'codex-mobile-bridge-desktop-updater\installer.exe'
function Get-LegacyCacheHash {
    if (Test-Path -LiteralPath $legacyCache -PathType Leaf) { return (Get-FileHash -LiteralPath $legacyCache).Hash }
    return ''
}
$originalCacheHash = Get-LegacyCacheHash

function Invoke-Fixture([string]$FileName, [string]$Arguments, [int]$Expected, [int]$TimeoutMs = 120000) {
    $process = Start-Process -FilePath $FileName -ArgumentList $Arguments -WindowStyle Hidden -PassThru
    try {
        if (-not $process.WaitForExit($TimeoutMs)) { throw "Timed out waiting for $FileName $Arguments" }
        if ($process.ExitCode -ne $Expected) {
            throw "Unexpected fixture exit code $($process.ExitCode), expected $Expected for $FileName $Arguments"
        }
    } finally {
        $process.Dispose()
    }
}

function Assert-FixtureDirectory([string]$Directory) {
    $item = Get-Item -LiteralPath $Directory -Force
    if (-not $item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Unsafe fixture directory: $Directory"
    }
}

Assert-FixtureDirectory (Join-Path $repo 'dist')
Assert-FixtureDirectory $dist
if ((Test-Path -LiteralPath $registered) -or (Test-Path -LiteralPath $uninstall) -or (Test-Path -LiteralPath $cache)) {
    throw 'Fixture identity is not fresh.'
}
$null = New-Item -ItemType Directory -Path $stage
$zip = Join-Path $dist 'bridge-desktop-windows-x64.zip'
$hash = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant()
if ((Get-Content -LiteralPath "$zip.sha256" -Raw).Trim() -cne "$hash  bridge-desktop-windows-x64.zip") {
    throw 'Rust ZIP checksum mismatch.'
}
Expand-Archive -LiteralPath $zip -DestinationPath $payload
Move-Item -LiteralPath (Join-Path $payload 'preview-manifest.json') -Destination $stage
$manifest = Get-Content -LiteralPath (Join-Path $stage 'preview-manifest.json') -Raw -Encoding UTF8 | ConvertFrom-Json
& cargo build --locked --release -p bridge-tools --bin windows-setup --manifest-path (Join-Path $repo 'Cargo.toml')
if ($LASTEXITCODE -ne 0) { throw 'Could not build the Windows installation transaction.' }
& node (Join-Path $PSScriptRoot 'package-rust-windows-installer.cjs') $stage $id.ToString('D')
if ($LASTEXITCODE -ne 0) { throw 'Could not build the isolated NSIS fixture.' }
$setup = Join-Path $stage "Codex-Mobile-Bridge-$($manifest.version)-Windows-x64-Setup.exe"
$baseline = Join-Path $stage 'previous\Codex-Mobile-Bridge-0.0.1-Windows-x64-Setup.exe'
$options = "/S /currentuser /D=$install"
$null = New-Item -ItemType Directory -Path $install
$foreign = Join-Path $install 'user-file.txt'
[IO.File]::WriteAllText($foreign, 'keep')
$runningProbe = Join-Path $stage ("cmb-fixture-$id.exe")
Add-Type -TypeDefinition 'public static class BridgeInstallerProbe { public static void Main() { System.Threading.Thread.Sleep(120000); } }' -OutputAssembly $runningProbe -OutputType ConsoleApplication
$runningProcess = Start-Process -FilePath $runningProbe -WindowStyle Hidden -PassThru
try {
    Invoke-Fixture $setup $options 24
    if ($runningProcess.HasExited -or [IO.File]::ReadAllText($foreign) -cne 'keep') {
        throw 'Setup changed the running fixture or its unrecognized installation.'
    }
} finally {
    if (-not $runningProcess.HasExited) { $runningProcess.Kill(); $runningProcess.WaitForExit() }
    $runningProcess.Dispose()
}
Invoke-Fixture $setup $options 28
if ((Test-Path -LiteralPath $registered) -or [IO.File]::ReadAllText($foreign) -cne 'keep') {
    throw 'Setup changed a nonempty directory.'
}
Remove-Item -LiteralPath $foreign
Invoke-Fixture $baseline $options 0
Assert-FixtureDirectory $cache
$cachedSetup = Join-Path $cache 'installer.exe'
if ((Get-LegacyCacheHash) -cne $originalCacheHash -or
    (Get-FileHash -LiteralPath $cachedSetup).Hash -cne (Get-FileHash -LiteralPath $baseline).Hash) {
    throw 'Installer cache was not isolated by fixture package name.'
}
$old = Get-ItemProperty -LiteralPath $uninstall
$oldMarker = $old.BridgeRustInstallV1 | ConvertFrom-Json
if ($old.DisplayVersion -cne '0.0.1' -or $oldMarker.current.version -cne '0.0.1') {
    throw 'Expected an isolated previous installation.'
}
$oldReadme = (Get-FileHash -LiteralPath (Join-Path $install 'README.md')).Hash
$oldUninstaller = (Get-FileHash -LiteralPath $uninstaller).Hash
Invoke-Fixture $setup $options 26
[IO.File]::WriteAllText($foreign, 'keep')
Invoke-Fixture $setup '/S --bridge-upgrade' 33
if ([IO.File]::ReadAllText($foreign) -cne 'keep' -or (Get-ItemProperty -LiteralPath $uninstall).BridgeRustInstallV1 -cne $old.BridgeRustInstallV1) {
    throw 'Upgrade changed an unrecognized installation.'
}
Remove-Item -LiteralPath $foreign
Invoke-Fixture $setup '/S --bridge-upgrade' 0
$registration = Get-ItemProperty -LiteralPath $registered
$info = Get-ItemProperty -LiteralPath $uninstall
if ($registration.InstallLocation -ine $install -or $info.DisplayVersion -cne $manifest.version -or
    $info.DisplayName -cne "Codex Mobile Bridge $($manifest.version)" -or
    -not $info.UninstallString.StartsWith('"' + $uninstaller + '"')) {
    throw 'Unexpected per-user product registration.'
}
$receipt = $info.BridgeRustInstallV1 | ConvertFrom-Json
if ($receipt.current.version -cne $manifest.version -or $receipt.backups.Count -ne 1 -or $null -ne $receipt.pending) {
    throw 'The NSIS receipt did not advance with the installed version.'
}
Invoke-Fixture $setup '/S --bridge-upgrade' 33
foreach ($entry in $manifest.files) {
    $file = Join-Path $install $entry.path
    if ((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash.ToLowerInvariant() -cne $entry.sha256) {
        throw "Installed payload mismatch: $($entry.path)"
    }
}
Invoke-Fixture $setup '/S --bridge-rollback' 0
if ((Get-ItemProperty -LiteralPath $uninstall).DisplayVersion -cne '0.0.1' -or
    (Get-ItemProperty -LiteralPath $uninstall).DisplayName -cne $old.DisplayName -or
    (Get-FileHash -LiteralPath (Join-Path $install 'README.md')).Hash -cne $oldReadme -or
    (Get-FileHash -LiteralPath $uninstaller).Hash -cne $oldUninstaller) {
    throw 'The rollback did not restore the old payload, registration and uninstaller.'
}
Invoke-Fixture $setup '/S --bridge-rollback' 33
# Recreate the two interrupted renames using the exact registered trees.
# Production Setup has no test switch for interrupting a transaction.
$rolledBack = (Get-ItemProperty -LiteralPath $uninstall).BridgeRustInstallV1 | ConvertFrom-Json
$incoming = $rolledBack.backups[0]
$outgoing = [Guid]::NewGuid().ToString('D')
$rolledBack.backups = @()
$rolledBack.pending = [pscustomobject]@{ incoming = $incoming; outgoing = $outgoing }
$parent = (Resolve-Path -LiteralPath (Split-Path -Parent $install)).ProviderPath
if ($parent -ine (Join-Path $stage 'isolated install')) { throw 'Invalid exchange parent.' }
Assert-FixtureDirectory $parent
Assert-FixtureDirectory $install
if ($incoming.slot -cne ([Guid]$incoming.slot).ToString('D')) { throw 'Invalid slot.' }
$next = Join-Path $parent ('.cmb-install-' + $incoming.slot)
$saved = Join-Path $parent ('.cmb-install-' + $outgoing)
Assert-FixtureDirectory $next
Set-ItemProperty -LiteralPath $uninstall -Name BridgeRustInstallV1 -Value ($rolledBack | ConvertTo-Json -Depth 8 -Compress)
[IO.Directory]::Move($install, $saved)
[IO.File]::WriteAllText((Join-Path $next 'extra.txt'), 'keep')
Invoke-Fixture $setup '/S --bridge-recover' 33
if (Test-Path -LiteralPath $install) { throw 'An unknown incoming tree was installed.' }
Remove-Item -LiteralPath (Join-Path $next 'extra.txt')
Invoke-Fixture $setup '/S --bridge-recover' 0
$recovered = Get-ItemProperty -LiteralPath $uninstall
if ($recovered.DisplayVersion -cne $manifest.version -or ($recovered.BridgeRustInstallV1 | ConvertFrom-Json).pending) {
    throw 'Recovery did not publish the new installation.'
}
# An interrupted display name/version pair must converge without a second swap.
Set-ItemProperty -LiteralPath $uninstall -Name BridgeRustInstallV1 -Value ($rolledBack | ConvertTo-Json -Depth 8 -Compress)
Set-ItemProperty -LiteralPath $uninstall -Name DisplayVersion -Value '0.0.1'
Invoke-Fixture $setup '/S --bridge-recover' 0
if ((Get-ItemProperty -LiteralPath $uninstall).DisplayVersion -cne $manifest.version) {
    throw 'Recovery left the previous version in the Windows application list.'
}
# A crash after publishing the new version must not swap the files twice.
Set-ItemProperty -LiteralPath $uninstall -Name BridgeRustInstallV1 -Value ($rolledBack | ConvertTo-Json -Depth 8 -Compress)
Invoke-Fixture $setup '/S --bridge-recover' 0
Invoke-Fixture $setup '/S --bridge-recover' 33
if ((Get-FileHash -LiteralPath (Join-Path $install 'Codex Mobile Bridge.exe')).Hash -ine $manifest.sha256 -or
    (Get-FileHash -LiteralPath (Join-Path $saved 'README.md')).Hash -cne $oldReadme) {
    throw 'Recovery failed to preserve the exact previous installation.'
}
[IO.File]::WriteAllText($foreign, 'keep')
Invoke-Fixture $uninstaller '/S /currentuser' 0
$deadline = [DateTime]::UtcNow.AddSeconds(30)
while ((Test-Path -LiteralPath $registered) -or (Test-Path -LiteralPath $uninstall)) {
    if ([DateTime]::UtcNow -gt $deadline) { throw 'Uninstaller left the fixture registered.' }
    Start-Sleep -Milliseconds 200
}
$left = @(Get-ChildItem -LiteralPath $install -File -Force -Recurse)
if ($left.Count -ne 1 -or $left[0].FullName -ine $foreign -or [IO.File]::ReadAllText($foreign) -cne 'keep') {
    throw 'Expected only the unrelated file to remain.'
}
if ($HistoryDirectory) {
    # Only create an isolated registration. A published Setup would otherwise
    # use the original product GUID and the current user's real updater cache.
    $history = Join-Path $stage 'history'
    & node (Join-Path $PSScriptRoot 'verify-rust-windows-history.cjs') $HistoryDirectory $history $HistoryVersion
    if ($LASTEXITCODE) { throw 'Published Windows baseline verification failed.' }
    $original = Join-Path $history 'payload'
    $program = Join-Path $original 'Codex Mobile Bridge.exe'
    $oldUninstaller = Join-Path $original 'Uninstall Codex Mobile Bridge.exe'
    $originalHash = (Get-FileHash -LiteralPath $program).Hash
    $uninstallerHash = (Get-FileHash -LiteralPath $oldUninstaller).Hash
    $log = Join-Path $original 'debug.log'
    $profile = Join-Path $history 'profile.json'
    [IO.File]::WriteAllText($log, 'original log')
    [IO.File]::WriteAllText($profile, 'separate profile')
    $legacyName = "Codex Mobile Bridge $HistoryVersion"
    $command = '"' + $oldUninstaller + '" /currentuser'
    $null = New-Item -Path $registered
    $null = New-Item -Path $uninstall
    try {
        Set-ItemProperty -LiteralPath $registered -Name InstallLocation -Value $original
        Set-ItemProperty -LiteralPath $uninstall -Name UninstallString -Value $command
        Set-ItemProperty -LiteralPath $uninstall -Name DisplayName -Value $legacyName
        Set-ItemProperty -LiteralPath $uninstall -Name DisplayVersion -Value $HistoryVersion
        Invoke-Fixture $setup '/S --bridge-upgrade' 33
        $otherVersion = if ($HistoryVersion -ceq '2.2.2') { '2.2.3' } else { '2.2.2' }
        Set-ItemProperty -LiteralPath $uninstall -Name DisplayVersion -Value $otherVersion
        Invoke-Fixture $setup '/S --bridge-migrate' 33
        if ((Get-FileHash -LiteralPath $program).Hash -cne $originalHash -or
            (Get-Item -LiteralPath $uninstall).GetValue('BridgeRustInstallV1')) {
            throw 'A mismatched published version changed the original installation.'
        }
        Set-ItemProperty -LiteralPath $uninstall -Name DisplayVersion -Value $HistoryVersion
        $extra = Join-Path $original 'additional.txt'
        [IO.File]::WriteAllText($extra, 'keep')
        Invoke-Fixture $setup '/S --bridge-migrate' 33
        if ([IO.File]::ReadAllText($extra) -cne 'keep' -or
            (Get-Item -LiteralPath $uninstall).GetValue('BridgeRustInstallV1')) {
            throw 'Unverified migration changed an original installation.'
        }
        Remove-Item -LiteralPath $extra
        Invoke-Fixture $setup '/S --bridge-migrate' 0 300000
        $updated = Get-ItemProperty -LiteralPath $uninstall
        $migrated = $updated.BridgeRustInstallV1 | ConvertFrom-Json
        if ($updated.DisplayName -cne "Codex Mobile Bridge $($manifest.version)" -or
            $updated.DisplayVersion -cne $manifest.version -or $updated.UninstallString -cne $command -or
            $migrated.backups.Count -ne 1 -or $migrated.backups[0].build.version -cne $HistoryVersion -or
            (Get-FileHash -LiteralPath $program).Hash -ine $manifest.sha256) {
            throw 'The published package migration did not reach the expected Rust installation.'
        }
        $oldSlot = [Guid]::ParseExact($migrated.backups[0].slot, 'D')
        $oldDirectory = Join-Path $history ".cmb-install-$oldSlot"
        Assert-FixtureDirectory $oldDirectory
        $oldLog = Join-Path $oldDirectory 'debug.log'
        if ([IO.File]::ReadAllText($oldLog) -cne 'original log') { throw 'Previous log missing.' }
        # Recreate the interrupted first rename from the actual two receipts.
        # The old package has deeper paths after its directory becomes a slot.
        $newSlot = [Guid]::NewGuid().ToString('D')
        $newDirectory = Join-Path $history ".cmb-install-$newSlot"
        $interrupted = [pscustomobject]@{
            directory = $original
            current = $migrated.backups[0].build
            backups = @()
            pending = [pscustomobject]@{
                incoming = [pscustomobject]@{ slot = $newSlot; build = $migrated.current }
                outgoing = $oldSlot.ToString('D')
            }
        }
        Assert-FixtureDirectory $history
        Assert-FixtureDirectory $original
        Set-ItemProperty -LiteralPath $uninstall -Name DisplayName -Value $legacyName
        Set-ItemProperty -LiteralPath $uninstall -Name DisplayVersion -Value $HistoryVersion
        Set-ItemProperty -LiteralPath $uninstall -Name BridgeRustInstallV1 -Value ($interrupted | ConvertTo-Json -Depth 8 -Compress)
        [IO.Directory]::Move($original, $newDirectory)
        Invoke-Fixture $setup '/S --bridge-recover' 0 300000
        $resumed = Get-ItemProperty -LiteralPath $uninstall
        if ($resumed.BridgeRustInstallV1 -cne $updated.BridgeRustInstallV1 -or
            $resumed.DisplayName -cne $updated.DisplayName -or $resumed.DisplayVersion -cne $updated.DisplayVersion -or
            (Test-Path -LiteralPath $newDirectory) -or (Get-FileHash -LiteralPath $program).Hash -ine $manifest.sha256) {
            throw 'Interrupted migration did not converge to the same receipt and program.'
        }
        Write-Output 'Historical package migration and recovery after the first rename passed.'
        [IO.File]::WriteAllText($oldLog, 'changed')
        Invoke-Fixture $setup '/S --bridge-rollback' 33
        if ((Get-FileHash -LiteralPath $program).Hash -ine $manifest.sha256) { throw 'Changed backup restored.' }
        [IO.File]::WriteAllText($oldLog, 'original log')
        Invoke-Fixture $setup '/S --bridge-rollback' 0 300000
        $restored = Get-ItemProperty -LiteralPath $uninstall
        if ($restored.DisplayName -cne $legacyName -or $restored.DisplayVersion -cne $HistoryVersion -or
            $restored.UninstallString -cne $command -or (Get-Item -LiteralPath $uninstall).GetValue('BridgeRustInstallV1') -or
            (Get-FileHash -LiteralPath $program).Hash -cne $originalHash -or
            (Get-FileHash -LiteralPath $oldUninstaller).Hash -cne $uninstallerHash -or
            [IO.File]::ReadAllText($log) -cne 'original log' -or [IO.File]::ReadAllText($profile) -cne 'separate profile') {
            throw 'Published installation or registration was not restored.'
        }
        Write-Output "Published $HistoryVersion files, isolated registration, migration, changed backup rejection and rollback passed."
    } finally {
        if ((Get-ItemProperty -LiteralPath $registered).InstallLocation -ceq $original -and
            (Get-ItemProperty -LiteralPath $uninstall).UninstallString -ceq $command) {
            Remove-Item -LiteralPath $uninstall
            Remove-Item -LiteralPath $registered
        }
    }
}
$resolved = (Resolve-Path -LiteralPath $stage).ProviderPath
if ((Get-LegacyCacheHash) -cne $originalCacheHash) { throw 'Legacy updater cache changed.' }
if (Test-Path -LiteralPath $cache) {
    Assert-FixtureDirectory $cache
    if ((Get-FileHash -LiteralPath $cachedSetup).Hash -cne (Get-FileHash -LiteralPath $baseline).Hash) { throw 'Unexpected fixture cache.' }
    Remove-Item -LiteralPath $cachedSetup
    [IO.Directory]::Delete($cache)
}
if ($resolved -ine $stage -or (Split-Path -Parent $resolved) -ine $dist) { throw 'Unexpected fixture root.' }
Assert-FixtureDirectory $dist
Assert-FixtureDirectory $resolved
foreach ($item in Get-ChildItem -LiteralPath $resolved -Force -Recurse) {
    if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Linked fixture entry.' }
}
Remove-Item -LiteralPath $resolved -Recurse -Force
Write-Output 'Isolated NSIS install, registration, upgrade, repeat rejection, rollback, recovery, uninstall and user file preservation passed.'
