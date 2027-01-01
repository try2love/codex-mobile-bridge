param(
    [switch]$SkipBuild,
    [switch]$Unpacked,
    [switch]$Installer
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($Unpacked -and $Installer) { throw 'Select an unpacked directory or an installer.' }

function Get-Sha256Hex([string]$Path) {
    $stream = [IO.File]::OpenRead($Path)
    $hasher = [Security.Cryptography.SHA256]::Create()
    try {
        return ([BitConverter]::ToString($hasher.ComputeHash($stream))).Replace('-', '').ToLowerInvariant()
    } finally {
        $hasher.Dispose()
        $stream.Dispose()
    }
}

function Assert-DesktopIdentity([string]$Path, [string]$Identifier, [string]$Version) {
    $probe = [Diagnostics.Process]::new()
    try {
        $probe.StartInfo.FileName = $Path
        $probe.StartInfo.Arguments = '--version'
        $probe.StartInfo.UseShellExecute = $false
        $probe.StartInfo.CreateNoWindow = $true
        $probe.StartInfo.RedirectStandardOutput = $true
        if (-not $probe.Start() -or -not $probe.WaitForExit(15000)) {
            throw 'The desktop product identity probe did not finish.'
        }
        if ($probe.ExitCode -ne 0 -or $probe.StandardOutput.ReadToEnd().Trim() -cne "$Identifier $Version") {
            throw 'The compiled desktop product identity does not match package.json.'
        }
    } finally {
        $probe.Dispose()
    }
}

if ([Environment]::OSVersion.Platform -ne [PlatformID]::Win32NT -or
    [Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString() -ne 'X64') {
    throw 'Package the Windows x64 preview on Windows x64.'
}
if (-not [string]::IsNullOrWhiteSpace($env:CARGO_BUILD_TARGET) -and
    $env:CARGO_BUILD_TARGET -notmatch '^x86_64-pc-windows-(msvc|gnu)$') {
    throw 'CARGO_BUILD_TARGET must target Windows x64.'
}

$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).ProviderPath
$output = [IO.Path]::GetFullPath((Join-Path $root 'dist\rust-windows'))
$target = if ([string]::IsNullOrWhiteSpace($env:CARGO_TARGET_DIR)) {
    Join-Path $root 'target'
} elseif ([IO.Path]::IsPathRooted($env:CARGO_TARGET_DIR)) {
    [IO.Path]::GetFullPath($env:CARGO_TARGET_DIR)
} else {
    [IO.Path]::GetFullPath((Join-Path $root $env:CARGO_TARGET_DIR))
}
$artifact = if ([string]::IsNullOrWhiteSpace($env:CARGO_BUILD_TARGET)) {
    Join-Path $target 'release\bridge-desktop.exe'
} else {
    Join-Path (Join-Path $target $env:CARGO_BUILD_TARGET) 'release\bridge-desktop.exe'
}
$hostedArtifact = Join-Path (Split-Path -Parent $artifact) 'bridge-codex-hosted.exe'
$remoteHelperDirectory = Join-Path $root '.local\remote-helper\linux-x64'
$vntDirectory = Join-Path $root 'dist\vnt'
$readme = Join-Path $root 'docs\windows-rust.md'
$package = Get-Content -LiteralPath (Join-Path $root 'package.json') -Raw -Encoding UTF8 | ConvertFrom-Json
$productVersion = [string]$package.version
$productIdentifier = [string]$package.build.appId
if ($productVersion -cnotmatch '^\d+\.\d+\.\d+(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$' -or
    $productIdentifier.Length -gt 255 -or $productIdentifier -cnotmatch '^[A-Za-z0-9_-]+(?:\.[A-Za-z0-9_-]+)+$') {
    throw 'The package.json product version or build.appId is invalid for Tauri.'
}
$manifestText = Get-Content -LiteralPath (Join-Path $root 'Cargo.toml') -Raw
$workspace = [regex]::Match($manifestText, '(?ms)^\[workspace\.package\]\s*\r?\n(?<section>.*?)(?=^\[|\z)')
$versionMatch = [regex]::Match($workspace.Groups['section'].Value, '(?m)^version\s*=\s*"(?<version>[^"]+)"\s*$')
if (-not $versionMatch.Success) {
    throw 'Cannot read the Cargo workspace helper version.'
}
$helperVersion = $versionMatch.Groups['version'].Value

function Assert-HostedComponentArtifact([string]$Path) {
    Assert-NoReparsePoint $Path
    Assert-X64Executable $Path
    $probe = [Diagnostics.Process]::new()
    try {
        $probe.StartInfo.FileName = $Path
        $probe.StartInfo.Arguments = '--bridge-hosted-component-info'
        $probe.StartInfo.UseShellExecute = $false
        $probe.StartInfo.CreateNoWindow = $true
        $probe.StartInfo.RedirectStandardOutput = $true
        $probe.StartInfo.RedirectStandardError = $true
        if (-not $probe.Start()) { throw 'The Hosted component identity probe did not start.' }
        if (-not $probe.WaitForExit(15000)) {
            $probe.Kill()
            $probe.WaitForExit()
            throw 'The Hosted component identity probe did not finish.'
        }
        if ($probe.ExitCode -ne 0) { throw 'The Hosted component identity probe failed.' }
        $info = $probe.StandardOutput.ReadToEnd() | ConvertFrom-Json
        Assert-ExactProperties $info @('version', 'protocol', 'platform', 'architecture') 'Hosted component identity'
        if ($info.version -cne $helperVersion -or $info.protocol -cne 'cmb-codex-hosted/1' -or
            $info.platform -cne 'windows' -or $info.architecture -cne 'x86_64') {
            throw 'The Hosted component does not match the current Cargo version or protocol.'
        }
    } finally {
        $probe.Dispose()
    }
}

function Assert-ContainedPath([string]$Path, [string]$Parent) {
    $fullPath = [IO.Path]::GetFullPath($Path)
    $parentPrefix = [IO.Path]::GetFullPath($Parent).TrimEnd('\', '/') + [IO.Path]::DirectorySeparatorChar
    if (-not $fullPath.StartsWith($parentPrefix, [StringComparison]::OrdinalIgnoreCase)) {
        throw "Path is outside the expected directory: $fullPath"
    }
    return $fullPath
}

function Assert-NoReparsePoint([string]$Path) {
    $current = [IO.Path]::GetFullPath($Path)
    while (-not [string]::IsNullOrEmpty($current)) {
        if (Test-Path -LiteralPath $current) {
            $entry = Get-Item -LiteralPath $current -Force
            if (($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
                throw "Refusing a linked package path: $current"
            }
        }
        $current = [IO.Path]::GetDirectoryName($current)
    }
}

function Assert-X64Executable([string]$Path) {
    $stream = [IO.File]::OpenRead($Path)
    $reader = [IO.BinaryReader]::new($stream)
    try {
        if ($stream.Length -lt 64 -or $reader.ReadUInt16() -ne 0x5A4D) {
            throw 'The desktop artifact is not a Windows executable.'
        }
        $stream.Position = 0x3C
        $header = $reader.ReadUInt32()
        if ($header -gt $stream.Length - 6) {
            throw 'The desktop artifact has an invalid PE header.'
        }
        $stream.Position = $header
        if ($reader.ReadUInt32() -ne 0x00004550 -or $reader.ReadUInt16() -ne 0x8664) {
            throw 'The desktop artifact is not a Windows x64 executable.'
        }
    } finally {
        $reader.Dispose()
        $stream.Dispose()
    }
}

function Assert-LinuxX64Executable([string]$Path) {
    $stream = [IO.File]::OpenRead($Path)
    $reader = [IO.BinaryReader]::new($stream)
    try {
        if ($stream.Length -lt 64) {
            throw 'The remote helper is too short to be an ELF64 executable.'
        }
        $stream.Position = 0
        if ([BitConverter]::ToString($reader.ReadBytes(4)).Replace('-', '') -cne '7F454C46' -or
            $reader.ReadByte() -ne 2 -or $reader.ReadByte() -ne 1) {
            throw 'The remote helper is not a little-endian ELF64 executable.'
        }
        $stream.Position = 18
        if ($reader.ReadUInt16() -ne 0x003E) {
            throw 'The remote helper is not a Linux x86_64 executable.'
        }
    } finally {
        $reader.Dispose()
        $stream.Dispose()
    }
}

function Assert-ExactProperties([object]$Value, [string[]]$Expected, [string]$Context) {
    if ($null -eq $Value -or $Value -is [string] -or $Value -is [ValueType]) {
        throw "$Context must be a JSON object."
    }
    $actual = @($Value.PSObject.Properties | ForEach-Object { [string]$_.Name } | Sort-Object -CaseSensitive)
    $expectedNames = @($Expected | Sort-Object -CaseSensitive)
    if ([string]::Join("`n", $actual) -cne [string]::Join("`n", $expectedNames)) {
        throw "$Context contains missing or unexpected fields."
    }
}

function Assert-PositiveInteger([object]$Value, [string]$Context) {
    if (($Value -isnot [byte]) -and ($Value -isnot [int16]) -and ($Value -isnot [int]) -and
        ($Value -isnot [long]) -and ($Value -isnot [uint16]) -and ($Value -isnot [uint32]) -and
        ($Value -isnot [uint64])) {
        throw "$Context must be a positive integer."
    }
    if ([decimal]$Value -le 0) {
        throw "$Context must be a positive integer."
    }
}

function Assert-RemoteHelperArtifact([string]$Directory, [string]$ExpectedVersion) {
    Assert-NoReparsePoint $Directory
    $helper = Join-Path $Directory 'bridge-remote'
    $manifestPath = Join-Path $Directory 'bridge-remote.manifest.json'
    Assert-NoReparsePoint $helper
    Assert-NoReparsePoint $manifestPath
    if (-not (Test-Path -LiteralPath $helper -PathType Leaf) -or
        -not (Test-Path -LiteralPath $manifestPath -PathType Leaf)) {
        throw "Missing Linux x64 remote helper artifact: $Directory"
    }
    $metadata = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json
    Assert-ExactProperties $metadata @('formatVersion', 'version', 'platform', 'architecture', 'executable', 'sha256', 'size') 'Remote helper manifest'
    Assert-PositiveInteger $metadata.formatVersion 'Remote helper manifest formatVersion'
    Assert-PositiveInteger $metadata.size 'Remote helper manifest size'
    if ($metadata.formatVersion -ne 1 -or [string]$metadata.version -cne $ExpectedVersion -or
        [string]$metadata.platform -cne 'linux' -or [string]$metadata.architecture -cne 'x86_64' -or
        [string]$metadata.executable -cne 'bridge-remote' -or
        [string]$metadata.sha256 -cnotmatch '^[0-9a-f]{64}$' -or
        [long]$metadata.size -gt 268435456) {
        throw 'Unsupported Linux x86_64 remote helper manifest.'
    }
    $helperItem = Get-Item -LiteralPath $helper -Force
    if ($helperItem.PSIsContainer -or $helperItem.Length -ne [long]$metadata.size -or
        (Get-Sha256Hex $helper) -cne [string]$metadata.sha256) {
        throw 'The remote helper does not match its sidecar manifest.'
    }
    Assert-LinuxX64Executable $helper
}

function New-PreviewArchive([string]$SourceDirectory, [string]$ArchivePath) {
    Add-Type -AssemblyName System.IO.Compression
    $base = [IO.Path]::GetFullPath($SourceDirectory).TrimEnd('\', '/') + [IO.Path]::DirectorySeparatorChar
    $stream = [IO.File]::Open($ArchivePath, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write, [IO.FileShare]::None)
    $archive = $null
    try {
        $archive = [IO.Compression.ZipArchive]::new($stream, [IO.Compression.ZipArchiveMode]::Create, $false)
        foreach ($file in (Get-ChildItem -LiteralPath $SourceDirectory -File -Recurse | Sort-Object FullName)) {
            $fullPath = [IO.Path]::GetFullPath($file.FullName)
            if (-not $fullPath.StartsWith($base, [StringComparison]::OrdinalIgnoreCase)) {
                throw "Package entry escaped its payload: $fullPath"
            }
            $relative = $fullPath.Substring($base.Length).Replace('\', '/')
            if ([string]::IsNullOrWhiteSpace($relative)) {
                throw 'Package entry path is empty.'
            }
            $entry = $archive.CreateEntry($relative, [IO.Compression.CompressionLevel]::Optimal)
            $input = [IO.File]::OpenRead($fullPath)
            $output = $entry.Open()
            try {
                $input.CopyTo($output)
            } finally {
                $output.Dispose()
                $input.Dispose()
            }
        }
    } finally {
        if ($archive) {
            $archive.Dispose()
        } else {
            $stream.Dispose()
        }
    }
}

foreach ($source in @('LICENSE', 'NOTICE', 'docs\windows-rust.md')) {
    if (-not (Test-Path -LiteralPath (Join-Path $root $source) -PathType Leaf)) {
        throw "Missing package resource: $source"
    }
}

if (-not $SkipBuild) {
    Push-Location -LiteralPath $root
    $hadTauriConfig = Test-Path Env:TAURI_CONFIG
    $previousTauriConfig = $env:TAURI_CONFIG
    try {
        $env:TAURI_CONFIG = ([ordered]@{
            version = $productVersion
            identifier = $productIdentifier
        } | ConvertTo-Json -Compress)
        & cargo build --locked --release -p bridge-codex --bin bridge-codex-hosted --target-dir $target
        if ($LASTEXITCODE -ne 0) { throw 'Hosted component build failed.' }
        & cargo build --locked --release -p bridge-desktop --features installed-windows-package --target-dir $target
        if ($LASTEXITCODE -ne 0) {
            throw "Cargo build failed with exit code $LASTEXITCODE."
        }
        & cargo run --locked --release -p bridge-tools --bin build-vnt --target-dir $target
        if ($LASTEXITCODE -ne 0) { throw 'VNT component build failed.' }
        if ($Installer) {
            & cargo build --locked --release -p bridge-tools --bin windows-setup --target-dir $target
            if ($LASTEXITCODE -ne 0) { throw 'Windows installation transaction build failed.' }
        }
    } finally {
        if ($hadTauriConfig) {
            $env:TAURI_CONFIG = $previousTauriConfig
        } else {
            Remove-Item Env:TAURI_CONFIG -ErrorAction SilentlyContinue
        }
        Pop-Location
    }
}

if (-not (Test-Path -LiteralPath $artifact -PathType Leaf)) {
    throw "Missing release artifact: $artifact"
}
Assert-X64Executable $artifact
Assert-HostedComponentArtifact $hostedArtifact
Assert-RemoteHelperArtifact $remoteHelperDirectory $helperVersion
$null = Assert-ContainedPath $output $root
Assert-NoReparsePoint $output
$null = [IO.Directory]::CreateDirectory($output)
$stage = Join-Path $output ('.package.' + [Guid]::NewGuid().ToString('N'))
$null = Assert-ContainedPath $stage $output
$null = [IO.Directory]::CreateDirectory($stage)

try {
    $payload = Join-Path $stage 'payload'
    $null = [IO.Directory]::CreateDirectory($payload)
    $executable = 'Codex Mobile Bridge.exe'
    Copy-Item -LiteralPath $artifact -Destination (Join-Path $payload $executable)
    Assert-DesktopIdentity (Join-Path $payload $executable) $productIdentifier $productVersion
    Copy-Item -LiteralPath (Join-Path $root 'LICENSE') -Destination (Join-Path $payload 'LICENSE')
    Copy-Item -LiteralPath (Join-Path $root 'NOTICE') -Destination (Join-Path $payload 'NOTICE')
    Copy-Item -LiteralPath $readme -Destination (Join-Path $payload 'README.md')
    $helperDirectory = Join-Path $payload 'resources\remote\bridge-remote-linux-x64'
    $null = [IO.Directory]::CreateDirectory($helperDirectory)
    Copy-Item -LiteralPath (Join-Path $remoteHelperDirectory 'bridge-remote') -Destination (Join-Path $helperDirectory 'bridge-remote')
    Copy-Item -LiteralPath (Join-Path $remoteHelperDirectory 'bridge-remote.manifest.json') -Destination (Join-Path $helperDirectory 'bridge-remote.manifest.json')
    $hostedDirectory = Join-Path $payload 'resources\codex\bridge-codex-hosted-windows-x64'
    $null = [IO.Directory]::CreateDirectory($hostedDirectory)
    $hostedImage = Join-Path $hostedDirectory 'bridge-codex-hosted.exe'
    Copy-Item -LiteralPath $hostedArtifact -Destination $hostedImage
    Assert-HostedComponentArtifact $hostedImage
    $hostedManifest = [ordered]@{
        formatVersion = 1
        version = $helperVersion
        protocol = 'cmb-codex-hosted/1'
        platform = 'windows'
        architecture = 'x86_64'
        executable = 'bridge-codex-hosted.exe'
        sha256 = Get-Sha256Hex $hostedImage
        size = (Get-Item -LiteralPath $hostedImage).Length
    }
    [IO.File]::WriteAllText((Join-Path $hostedDirectory 'bridge-codex-hosted.manifest.json'),
        ($hostedManifest | ConvertTo-Json) + "`n", [Text.UTF8Encoding]::new($false))
    $payloadFiles = @(
        'Codex Mobile Bridge.exe',
        'LICENSE',
        'NOTICE',
        'README.md',
        'resources/remote/bridge-remote-linux-x64/bridge-remote',
        'resources/remote/bridge-remote-linux-x64/bridge-remote.manifest.json',
        'resources/codex/bridge-codex-hosted-windows-x64/bridge-codex-hosted.exe',
        'resources/codex/bridge-codex-hosted-windows-x64/bridge-codex-hosted.manifest.json',
        'resources/vnt/bridge-vnt.exe',
        'resources/vnt/bridge-vnt.sha256',
        'resources/vnt/VNT-Apache-2.0.txt',
        'resources/vnt/Bridge-VNT-LICENSE.txt',
        'resources/vnt/bridge-vnt-source.tar.gz'
    )
    Assert-NoReparsePoint $vntDirectory
    $vntPayload = Join-Path $payload 'resources\vnt'
    $null = [IO.Directory]::CreateDirectory($vntPayload)
    foreach ($name in @('bridge-vnt.exe','VNT-Apache-2.0.txt','Bridge-VNT-LICENSE.txt','bridge-vnt-source.tar.gz')) {
        $source = Join-Path $vntDirectory $name
        Assert-NoReparsePoint $source
        Copy-Item -LiteralPath $source -Destination (Join-Path $vntPayload $name)
    }
    Assert-X64Executable (Join-Path $vntPayload 'bridge-vnt.exe')
    [IO.File]::WriteAllText((Join-Path $vntPayload 'bridge-vnt.sha256'),
        (Get-Sha256Hex (Join-Path $vntPayload 'bridge-vnt.exe')) + [Environment]::NewLine, [Text.UTF8Encoding]::new($false))
    $files = @(
        foreach ($relative in $payloadFiles) {
            $path = Join-Path $payload ($relative.Replace('/', '\'))
            [ordered]@{
                path = $relative
                sha256 = Get-Sha256Hex $path
                size = (Get-Item -LiteralPath $path).Length
            }
        }
    )
    $manifest = [ordered]@{
        formatVersion = 8
        product = 'Codex Mobile Bridge'
        version = $productVersion
        identifier = $productIdentifier
        helperVersion = $helperVersion
        platform = 'windows'
        architecture = 'x64'
        executable = $executable
        sha256 = $files[0].sha256
        files = $files
    }
    $utf8 = [Text.UTF8Encoding]::new($false)
    [IO.File]::WriteAllText((Join-Path $payload 'preview-manifest.json'), ($manifest | ConvertTo-Json -Depth 5) + "`n", $utf8)
    if ($Unpacked) {
        $destination = Join-Path $output ('unpacked-' + [Guid]::NewGuid().ToString('N'))
        [IO.Directory]::Move($payload, $destination)
        Write-Output "Windows desktop directory: $destination"
        return
    }
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $archiveName = 'bridge-desktop-windows-x64.zip'
    $archive = Join-Path $stage $archiveName
    New-PreviewArchive $payload $archive
    $digest = Get-Sha256Hex $archive
    $checksum = $archive + '.sha256'
    [IO.File]::WriteAllText($checksum, "$digest  $archiveName`n", $utf8)
    $artifacts = @($archive, $checksum)
    if ($Installer) {
        $setupName = "Codex-Mobile-Bridge-$productVersion-Windows-x64-Setup.exe"
        $setup = Join-Path $stage $setupName
        # Keep the preview transaction metadata in the ZIP only. The NSIS
        # input is the same verified payload in the same staging directory.
        Move-Item -LiteralPath (Join-Path $payload 'preview-manifest.json') -Destination $stage
        & node (Join-Path $PSScriptRoot 'package-rust-windows-installer.cjs') $stage
        if ($LASTEXITCODE -ne 0) { throw "Rust Windows installer build failed: $LASTEXITCODE" }
        $setupDigest = Get-Sha256Hex $setup
        [IO.File]::WriteAllText("$setup.sha256", "$setupDigest  $setupName`n", $utf8)
        $artifacts += @($setup, "$setup.sha256")
    }
    $manifestArguments = @($stage)
    if ($Installer) { $manifestArguments += '--with-installer' }
    & node (Join-Path $PSScriptRoot 'package-rust-update-manifest.cjs') @manifestArguments
    if ($LASTEXITCODE -ne 0) { throw "Rust candidate manifest build failed: $LASTEXITCODE" }
    $artifacts += @(
        (Join-Path $stage 'rust-update-candidate.json'),
        (Join-Path $stage 'rust-update-candidate.json.sha256')
    )
    # Validate every destination before replacing any existing artifact.
    # A stale candidate must never survive an otherwise successful ZIP build.
    foreach ($source in $artifacts) {
        $destination = Join-Path $output ([IO.Path]::GetFileName($source))
        $null = Assert-ContainedPath $destination $output
        Assert-NoReparsePoint $destination
        if (Test-Path -LiteralPath $destination -PathType Container) {
            throw "Package destination is a directory: $destination"
        }
    }
    foreach ($source in $artifacts) {
        $destination = Join-Path $output ([IO.Path]::GetFileName($source))
        Assert-NoReparsePoint $destination
        if (Test-Path -LiteralPath $destination -PathType Container) {
            throw "Package destination is a directory: $destination"
        }
        Move-Item -LiteralPath $source -Destination $destination -Force
    }
    Write-Output "Windows preview package: $(Join-Path $output $archiveName)"
    if ($Installer) { Write-Output "Windows installer candidate: $(Join-Path $output $setupName)" }
} finally {
    if (Test-Path -LiteralPath $stage) {
        $resolvedStage = (Resolve-Path -LiteralPath $stage).ProviderPath
        $null = Assert-ContainedPath $resolvedStage $output
        Assert-NoReparsePoint $resolvedStage
        foreach ($entry in Get-ChildItem -LiteralPath $resolvedStage -Recurse -Force) {
            if (($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
                throw "Refusing to remove a linked staging entry: $($entry.FullName)"
            }
        }
        Remove-Item -LiteralPath $resolvedStage -Recurse -Force
    }
}
