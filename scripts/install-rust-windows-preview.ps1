param(
    [Parameter(Mandatory = $true)]
    [ValidateSet('Install', 'Rollback', 'Recover')]
    [string]$Action,
    [string]$PackageDirectory,
    [string]$Record,
    [string]$InstallDirectory,
    [string]$TransactionDirectory,
    [ValidateSet('install-after-record-publish', 'install-after-previous-move', 'install-after-preview-move', 'rollback-after-preview-move', 'rollback-after-previous-restore')]
    [string]$TestCrashPoint
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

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

$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).ProviderPath
$backupRoot = if ([string]::IsNullOrWhiteSpace($TransactionDirectory)) {
    [IO.Path]::GetFullPath((Join-Path $root '.local\windows-preview'))
} else {
    [IO.Path]::GetFullPath($TransactionDirectory)
}
$installRoot = if ([string]::IsNullOrWhiteSpace($InstallDirectory)) {
    [IO.Path]::GetFullPath((Join-Path $env:LOCALAPPDATA 'Programs\Codex Mobile Bridge'))
} else {
    [IO.Path]::GetFullPath($InstallDirectory)
}

function Assert-ContainedPath([string]$Path, [string]$Parent, [switch]$AllowRoot) {
    $fullPath = [IO.Path]::GetFullPath($Path)
    $parentPath = [IO.Path]::GetFullPath($Parent).TrimEnd('\', '/')
    if ($AllowRoot -and [string]::Equals($fullPath, $parentPath, [StringComparison]::OrdinalIgnoreCase)) {
        return $fullPath
    }
    $prefix = $parentPath + [IO.Path]::DirectorySeparatorChar
    if (-not $fullPath.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
        throw "Path is outside the expected directory: $fullPath"
    }
    return $fullPath
}

function Assert-NoReparsePath([string]$Path) {
    $current = [IO.Path]::GetFullPath($Path)
    while (-not [string]::IsNullOrEmpty($current)) {
        if (Test-Path -LiteralPath $current) {
            $entry = Get-Item -LiteralPath $current -Force
            if (($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
                throw "Refusing a linked path: $current"
            }
        }
        $current = [IO.Path]::GetDirectoryName($current)
    }
}

function Assert-NoReparseTree([string]$Path) {
    Assert-NoReparsePath $Path
    foreach ($entry in Get-ChildItem -LiteralPath $Path -Recurse -Force) {
        if (($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw "Refusing a linked installation entry: $($entry.FullName)"
        }
    }
}

function Get-TreeManifest([string]$Path) {
    Assert-NoReparseTree $Path
    $base = [IO.Path]::GetFullPath($Path).TrimEnd('\', '/') + [IO.Path]::DirectorySeparatorChar
    @(
        foreach ($file in Get-ChildItem -LiteralPath $Path -File -Recurse -Force) {
            [ordered]@{
                path = $file.FullName.Substring($base.Length).Replace('\', '/')
                sha256 = Get-Sha256Hex $file.FullName
                size = $file.Length
            }
        }
    ) | Sort-Object -Property path
}

function Assert-ExactFileSet([string]$Path, [string[]]$Expected) {
    Assert-NoReparseTree $Path
    $actual = @(
        Get-ChildItem -LiteralPath $Path -File -Recurse -Force | ForEach-Object {
            $base = [IO.Path]::GetFullPath($Path).TrimEnd('\', '/') + [IO.Path]::DirectorySeparatorChar
            $_.FullName.Substring($base.Length).Replace('\', '/')
        } | Sort-Object
    )
    $wanted = @($Expected | Sort-Object)
    if ($actual.Count -ne $wanted.Count -or
        [string]::Join("`n", $actual) -cne [string]::Join("`n", $wanted)) {
        throw "Unexpected file set in $Path"
    }
}

function Assert-ExactDirectorySet([string]$Path, [string[]]$Expected) {
    Assert-NoReparseTree $Path
    $actual = @(
        Get-ChildItem -LiteralPath $Path -Directory -Recurse -Force | ForEach-Object {
            $base = [IO.Path]::GetFullPath($Path).TrimEnd('\', '/') + [IO.Path]::DirectorySeparatorChar
            $_.FullName.Substring($base.Length).Replace('\', '/')
        } | Sort-Object -CaseSensitive
    )
    $wanted = @($Expected | Sort-Object -CaseSensitive)
    if ($actual.Count -ne $wanted.Count -or
        [string]::Join("`n", $actual) -cne [string]::Join("`n", $wanted)) {
        throw "Unexpected directory set in $Path"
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

function Assert-NonNegativeInteger([object]$Value, [string]$Context) {
    if (($Value -isnot [byte]) -and ($Value -isnot [int16]) -and ($Value -isnot [int]) -and
        ($Value -isnot [long]) -and ($Value -isnot [uint16]) -and ($Value -isnot [uint32]) -and
        ($Value -isnot [uint64])) {
        throw "$Context must be a non-negative integer."
    }
    if ([decimal]$Value -lt 0) {
        throw "$Context must be a non-negative integer."
    }
}

function Assert-SameVolume([string[]]$Paths) {
    $expectedRoot = [IO.Path]::GetPathRoot([IO.Path]::GetFullPath($Paths[0]))
    foreach ($path in $Paths | Select-Object -Skip 1) {
        $actualRoot = [IO.Path]::GetPathRoot([IO.Path]::GetFullPath($path))
        if (-not [string]::Equals($expectedRoot, $actualRoot, [StringComparison]::OrdinalIgnoreCase)) {
            throw 'The package, installation and transaction directories must share a volume for atomic directory moves.'
        }
    }
}

function Assert-FileManifest([string]$Path, [object[]]$Expected) {
    foreach ($file in $Expected) {
        Assert-ExactProperties $file @('path', 'sha256', 'size') 'Preview file entry'
        $relative = [string]$file.path
        Assert-NonNegativeInteger $file.size 'Preview file size'
        if ([string]::IsNullOrWhiteSpace($relative) -or $relative.Contains('..') -or
            [IO.Path]::IsPathRooted($relative) -or $relative.Contains('\') -or $relative.Contains(':') -or
            [string]$file.sha256 -cnotmatch '^[0-9a-f]{64}$') {
            throw "Invalid manifest file path: $relative"
        }
        $pathToCheck = Join-Path $Path $relative
        $item = Get-Item -LiteralPath $pathToCheck -Force
        if (-not $item.PSIsContainer -and $item.Length -eq [long]$file.size -and
            (Get-Sha256Hex $pathToCheck) -eq [string]$file.sha256) {
            continue
        }
        throw "File integrity check failed: $relative"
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

function Assert-RemoteHelperMetadata([string]$Path, [string]$ExpectedVersion) {
    $helperDirectory = Join-Path $Path 'resources\remote\bridge-remote-linux-x64'
    $helperPath = Join-Path $helperDirectory 'bridge-remote'
    $metadataPath = Join-Path $helperDirectory 'bridge-remote.manifest.json'
    Assert-NoReparsePath $helperDirectory
    Assert-NoReparsePath $helperPath
    Assert-NoReparsePath $metadataPath
    $metadata = Get-Content -LiteralPath $metadataPath -Raw | ConvertFrom-Json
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
    $helperItem = Get-Item -LiteralPath $helperPath -Force
    if ($helperItem.PSIsContainer -or $helperItem.Length -ne [long]$metadata.size -or
            (Get-Sha256Hex $helperPath) -cne [string]$metadata.sha256) {
        throw 'The remote helper does not match its sidecar manifest.'
    }
    Assert-LinuxX64Executable $helperPath
}

function Assert-HostedComponentMetadata([string]$Path, [string]$Version) {
    $component = Join-Path $Path 'resources\codex\bridge-codex-hosted-windows-x64'
    $image = Join-Path $component 'bridge-codex-hosted.exe'
    $metadata = Get-Content -LiteralPath (Join-Path $component 'bridge-codex-hosted.manifest.json') -Raw | ConvertFrom-Json
    Assert-ExactProperties $metadata @('formatVersion', 'version', 'protocol', 'platform', 'architecture', 'executable', 'sha256', 'size') 'Hosted component manifest'
    Assert-PositiveInteger $metadata.formatVersion 'Hosted component manifest formatVersion'
    Assert-PositiveInteger $metadata.size 'Hosted component manifest size'
    if ($metadata.formatVersion -ne 1 -or $metadata.version -cne $Version -or
        $metadata.protocol -cne 'cmb-codex-hosted/1' -or $metadata.platform -cne 'windows' -or
        $metadata.architecture -cne 'x86_64' -or $metadata.executable -cne 'bridge-codex-hosted.exe' -or
        $metadata.sha256 -cne (Get-Sha256Hex $image) -or $metadata.size -ne (Get-Item -LiteralPath $image).Length) {
        throw 'The Hosted component does not match its current versioned manifest.'
    }
    $bytes = [IO.File]::ReadAllBytes($image)
    if ($bytes.Length -lt 88 -or [BitConverter]::ToUInt16($bytes, 0) -ne 0x5A4D) {
        throw 'The Hosted component is not a Windows executable.'
    }
    $header = [BitConverter]::ToUInt32($bytes, 0x3C)
    if ($header -lt 64 -or $header -gt ($bytes.Length - 6) -or
        [BitConverter]::ToUInt32($bytes, $header) -ne 0x00004550 -or
        [BitConverter]::ToUInt16($bytes, $header + 4) -ne 0x8664) {
        throw 'The Hosted component is not a Windows x64 executable.'
    }
}

function Get-PayloadDirectories([object[]]$Files) {
    @(foreach ($file in $Files) {
        $parts = ([string]$file.path).Split('/')
        $current = ''
        for ($index = 0; $index -lt ($parts.Length - 1); $index++) {
            $current = if ([string]::IsNullOrEmpty($current)) { $parts[$index] } else { "$current/$($parts[$index])" }
            $current
        }
    }) | Sort-Object -Unique -CaseSensitive
}

function Assert-VntComponent([string]$Path) {
    $directory = Join-Path $Path 'resources\vnt'
    $image = Join-Path $directory 'bridge-vnt.exe'
    $digest = (Get-Content -LiteralPath (Join-Path $directory 'bridge-vnt.sha256') -Raw).Trim()
    if ($digest -cnotmatch '^[0-9a-f]{64}$' -or $digest -cne (Get-Sha256Hex $image)) {
        throw 'The VNT helper does not match its checksum sidecar.'
    }
    $bytes = [IO.File]::ReadAllBytes($image)
    if ($bytes.Length -lt 64 -or [BitConverter]::ToUInt16($bytes, 0) -ne 0x5A4D) {
        throw 'The VNT helper is not a Windows executable.'
    }
    $header = [BitConverter]::ToUInt32($bytes, 0x3C)
    if ($header -gt ($bytes.Length - 6) -or [BitConverter]::ToUInt32($bytes, $header) -ne 0x00004550 -or
        [BitConverter]::ToUInt16($bytes, $header + 4) -ne 0x8664) {
        throw 'The VNT helper is not a Windows x64 executable.'
    }
    foreach ($name in @('VNT-Apache-2.0.txt', 'Bridge-VNT-LICENSE.txt', 'bridge-vnt-source.tar.gz')) {
        if ((Get-Item -LiteralPath (Join-Path $directory $name)).Length -eq 0) {
            throw 'The VNT helper requires its licenses and source archive.'
        }
    }
}

function Read-PreviewManifest([string]$Path) {
    Assert-NoReparseTree $Path
    $manifestPath = Join-Path $Path 'preview-manifest.json'
    $manifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json
    Assert-PositiveInteger $manifest.formatVersion 'Windows preview manifest formatVersion'
    if ($manifest.formatVersion -eq 5) {
        Assert-ExactProperties $manifest @('formatVersion', 'product', 'version', 'platform', 'architecture', 'executable', 'sha256', 'files') 'Windows preview manifest'
        $helperVersion = [string]$manifest.version
        $productVersion = [string]$manifest.version
        $versionPattern = '^\d+\.\d+\.\d+$'
    } elseif ($manifest.formatVersion -in @(6, 7, 8)) {
        Assert-ExactProperties $manifest @('formatVersion', 'product', 'version', 'identifier', 'helperVersion', 'platform', 'architecture', 'executable', 'sha256', 'files') 'Windows preview manifest'
        $helperVersion = [string]$manifest.helperVersion
        $productVersion = [string]$manifest.version
        $versionPattern = '^\d+\.\d+\.\d+(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$'
        if ([string]$manifest.identifier -cnotmatch '^[A-Za-z0-9_-]+(?:\.[A-Za-z0-9_-]+)+$' -or
            ([string]$manifest.identifier).Length -gt 255 -or
            $helperVersion -cnotmatch '^\d+\.\d+\.\d+(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$') {
            throw 'The Windows preview manifest contains an invalid identifier or helper version.'
        }
    } else {
        throw 'Unsupported Windows preview manifest format.'
    }
    if ($manifest.product -cne 'Codex Mobile Bridge' -or
        $manifest.platform -cne 'windows' -or $manifest.architecture -cne 'x64' -or
        $manifest.executable -cne 'Codex Mobile Bridge.exe' -or
        $productVersion -cnotmatch $versionPattern -or $helperVersion -cnotmatch '^\d+\.\d+\.\d+(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$' -or
        $manifest.files.Count -ne $(if ($manifest.formatVersion -eq 8) { 13 } elseif ($manifest.formatVersion -eq 7) { 8 } else { 6 }) -or
        [string]$manifest.sha256 -cnotmatch '^[0-9a-f]{64}$') {
        throw 'Unsupported Windows preview manifest.'
    }
    $expectedNames = @(
        'Codex Mobile Bridge.exe',
        'LICENSE',
        'NOTICE',
        'README.md',
        'resources/remote/bridge-remote-linux-x64/bridge-remote',
        'resources/remote/bridge-remote-linux-x64/bridge-remote.manifest.json'
    )
    if ($manifest.formatVersion -in @(7, 8)) {
        $expectedNames += @(
            'resources/codex/bridge-codex-hosted-windows-x64/bridge-codex-hosted.exe',
            'resources/codex/bridge-codex-hosted-windows-x64/bridge-codex-hosted.manifest.json'
        )
    }
    if ($manifest.formatVersion -eq 8) {
        $expectedNames += @(
            'resources/vnt/bridge-vnt.exe',
            'resources/vnt/bridge-vnt.sha256',
            'resources/vnt/VNT-Apache-2.0.txt',
            'resources/vnt/Bridge-VNT-LICENSE.txt',
            'resources/vnt/bridge-vnt-source.tar.gz'
        )
    }
    $manifestNames = @($manifest.files | ForEach-Object { [string]$_.path } | Sort-Object)
    $sortedExpectedNames = @($expectedNames | Sort-Object -CaseSensitive)
    if ([string]::Join("`n", $manifestNames) -cne [string]::Join("`n", $sortedExpectedNames)) {
        throw 'The preview manifest contains an unexpected file list.'
    }
    Assert-ExactFileSet $Path @($expectedNames + 'preview-manifest.json')
    Assert-ExactDirectorySet $Path @(Get-PayloadDirectories @($manifest.files))
    Assert-FileManifest $Path @($manifest.files)
    Assert-RemoteHelperMetadata $Path $helperVersion
    if ($manifest.formatVersion -in @(7, 8)) { Assert-HostedComponentMetadata $Path $helperVersion }
    if ($manifest.formatVersion -eq 8) { Assert-VntComponent $Path }
    $executable = Join-Path $Path $manifest.executable
    $bytes = [IO.File]::ReadAllBytes($executable)
    if ($bytes.Length -lt 64 -or [BitConverter]::ToUInt16($bytes, 0) -ne 0x5A4D) {
        throw 'The desktop artifact is not a Windows executable.'
    }
    $header = [BitConverter]::ToUInt32($bytes, 0x3C)
    if ($header -gt ($bytes.Length - 6) -or [BitConverter]::ToUInt32($bytes, $header) -ne 0x00004550 -or
        [BitConverter]::ToUInt16($bytes, $header + 4) -ne 0x8664) {
        throw 'The desktop artifact is not a Windows x64 executable.'
    }
    $exeManifest = @($manifest.files | Where-Object path -CEQ $manifest.executable)
    if ($exeManifest.Count -ne 1 -or $manifest.sha256 -cne $exeManifest[0].sha256) {
        throw 'The executable SHA-256 does not match the preview manifest.'
    }
    $manifest | Add-Member -NotePropertyName productVersion -NotePropertyValue $productVersion
    $manifest | Add-Member -NotePropertyName resolvedHelperVersion -NotePropertyValue $helperVersion
    return $manifest
}

function Assert-NoRunningInstallProcesses([string]$Path) {
    $prefix = [IO.Path]::GetFullPath($Path).TrimEnd('\', '/') + [IO.Path]::DirectorySeparatorChar
    $matches = @(
        Get-CimInstance -ClassName Win32_Process | Where-Object {
            $_.ExecutablePath -and ([IO.Path]::GetFullPath($_.ExecutablePath)).StartsWith(
                $prefix, [StringComparison]::OrdinalIgnoreCase)
        }
    )
    if ($matches.Count -gt 0) {
        $details = $matches | ForEach-Object { "$($_.Name) (PID $($_.ProcessId))" }
        throw "Close the Bridge desktop window and wait for its Gateway to stop before replacement or rollback: $($details -join ', ')"
    }
}

function Assert-WebView2Runtime {
    $roots = @(
        'HKLM:\SOFTWARE\Microsoft\EdgeUpdate\Clients',
        'HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients',
        'HKCU:\SOFTWARE\Microsoft\EdgeUpdate\Clients'
    )
    foreach ($rootPath in $roots) {
        if (Test-Path -LiteralPath $rootPath) {
            foreach ($key in Get-ChildItem -LiteralPath $rootPath -ErrorAction SilentlyContinue) {
                $runtime = Get-ItemProperty -LiteralPath $key.PSPath -ErrorAction SilentlyContinue
                if ($runtime.name -eq 'Microsoft Edge WebView2 Runtime' -and $runtime.pv) {
                    return
                }
            }
        }
    }
    foreach ($candidate in @(
        (Join-Path ${env:ProgramFiles(x86)} 'Microsoft\EdgeWebView\Application'),
        (Join-Path $env:ProgramFiles 'Microsoft\EdgeWebView\Application'),
        (Join-Path $env:LOCALAPPDATA 'Microsoft\EdgeWebView\Application')
    )) {
        if ((Test-Path -LiteralPath $candidate -PathType Container) -and
            (Get-ChildItem -LiteralPath $candidate -Filter msedgewebview2.exe -File -Recurse -ErrorAction SilentlyContinue | Select-Object -First 1)) {
            return
        }
    }
    throw 'Microsoft Edge WebView2 Evergreen Runtime is required; install it separately before testing the preview.'
}

function Write-Record([string]$Path, [object]$Value) {
    $json = $Value | ConvertTo-Json -Depth 8
    $temporaryPath = $Path + '.tmp.' + [Guid]::NewGuid().ToString('N')
    $backupPath = $Path + '.bak.' + [Guid]::NewGuid().ToString('N')
    $stream = $null
    try {
        $bytes = [Text.UTF8Encoding]::new($false).GetBytes($json + "`n")
        $stream = [IO.FileStream]::new(
            $temporaryPath,
            [IO.FileMode]::CreateNew,
            [IO.FileAccess]::Write,
            [IO.FileShare]::None
        )
        $stream.Write($bytes, 0, $bytes.Length)
        $stream.Flush($true)
        $stream.Dispose()
        $stream = $null
        if ([IO.File]::Exists($Path)) {
            [IO.File]::Replace($temporaryPath, $Path, $backupPath)
            if ([IO.File]::Exists($backupPath)) {
                [IO.File]::Delete($backupPath)
            }
        } else {
            [IO.File]::Move($temporaryPath, $Path)
        }
    } finally {
        if ($stream) {
            $stream.Dispose()
        }
        if ([IO.File]::Exists($temporaryPath)) {
            [IO.File]::Delete($temporaryPath)
        }
        if ([IO.File]::Exists($backupPath) -and [IO.File]::Exists($Path)) {
            [IO.File]::Delete($backupPath)
        } elseif ([IO.File]::Exists($backupPath)) {
            [IO.File]::Move($backupPath, $Path)
        }
    }
}

function Assert-RecordFiles([object[]]$Files, [string]$Context) {
    foreach ($file in $Files) {
        Assert-ExactProperties $file @('path', 'sha256', 'size') "$Context file entry"
        Assert-NonNegativeInteger $file.size "$Context file size"
        $relative = [string]$file.path
        if ([string]::IsNullOrWhiteSpace($relative) -or $relative.Contains('..') -or
            [IO.Path]::IsPathRooted($relative) -or $relative.Contains('\') -or $relative.Contains(':') -or
            [string]$file.sha256 -cnotmatch '^[0-9a-f]{64}$') {
            throw "$Context contains an invalid file entry: $relative"
        }
    }
}

function Read-TransactionRecord([string]$Path) {
    $data = Get-Content -LiteralPath $Path -Raw | ConvertFrom-Json
    $commonRequired = @(
        'formatVersion', 'transactionId', 'state', 'createdAt', 'installDirectory',
        'packageDirectory', 'previewFiles', 'previousInstallationExisted',
        'previousInstallationDirectory', 'previousFiles'
    )
    if ($data.formatVersion -eq 1) {
        $required = @($commonRequired + 'previewVersion')
        $allowed = @($required + 'rolledBackAt')
        $previewVersionPattern = '^\d+\.\d+\.\d+$'
        $helperVersion = [string]$data.previewVersion
    } elseif ($data.formatVersion -eq 2) {
        $required = @($commonRequired + 'productVersion' + 'helperVersion')
        $allowed = @($required + 'rolledBackAt')
        $previewVersionPattern = '^\d+\.\d+\.\d+(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$'
        $helperVersion = [string]$data.helperVersion
    } else {
        throw 'The preview transaction record contains an unsupported format version.'
    }
    $actual = @($data.PSObject.Properties | ForEach-Object { [string]$_.Name })
    foreach ($name in $required) {
        if ($actual -cnotcontains $name) {
            throw "The preview transaction record is missing $name."
        }
    }
    if (@($actual | Where-Object { $allowed -cnotcontains $_ }).Count -gt 0 -or
        [string]$data.transactionId -cnotmatch '^\d{8}-\d{6}-\d{3}$' -or
        [string]$data.state -cnotin @(
            'prepared', 'previous-moved', 'preview-installed', 'installed', 'aborted',
            'rollback-started', 'rollback-preview-moved', 'rollback-previous-restored', 'rolledBack'
        ) -or $helperVersion -cnotmatch '^\d+\.\d+\.\d+(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$') {
        throw 'The preview transaction record contains unsupported values.'
    }
    if ($data.formatVersion -eq 2 -and [string]$data.productVersion -cnotmatch $previewVersionPattern) {
        throw 'The preview transaction record contains an invalid product version.'
    }
    $transactionParent = [IO.Path]::GetDirectoryName($Path)
    if (-not [string]::Equals(
        [IO.Path]::GetFullPath($transactionParent),
        [IO.Path]::GetFullPath((Join-Path $backupRoot ([string]$data.transactionId))),
        [StringComparison]::OrdinalIgnoreCase
    )) {
        throw 'The preview transaction record is stored outside its transaction directory.'
    }
    $previous = Join-Path $transactionParent 'previous-installation'
    if ([bool]$data.previousInstallationExisted) {
        if (-not [string]::Equals(
            [IO.Path]::GetFullPath([string]$data.previousInstallationDirectory),
            [IO.Path]::GetFullPath($previous),
            [StringComparison]::OrdinalIgnoreCase
        )) {
            throw 'The previous installation path does not match its transaction directory.'
        }
    } elseif ($null -ne $data.previousInstallationDirectory -or @($data.previousFiles).Count -ne 0) {
        throw 'The transaction record contains an unexpected previous installation.'
    }
    if ([string]::IsNullOrWhiteSpace([string]$data.installDirectory) -or
        [string]::IsNullOrWhiteSpace([string]$data.packageDirectory) -or
        -not [IO.Path]::IsPathRooted([string]$data.installDirectory) -or
        -not [IO.Path]::IsPathRooted([string]$data.packageDirectory)) {
        throw 'The preview transaction record contains an invalid path.'
    }
    Assert-RecordFiles @($data.previewFiles) 'Preview transaction'
    Assert-RecordFiles @($data.previousFiles) 'Previous installation transaction'
    $previewNames = @($data.previewFiles | ForEach-Object { [string]$_.path })
    if (@($previewNames | Sort-Object -Unique -CaseSensitive).Count -ne $previewNames.Count -or
        $previewNames -cnotcontains 'Codex Mobile Bridge.exe') {
        throw 'The transaction record has a duplicate preview path or no desktop executable.'
    }
    return $data
}

function Invoke-TestCrash([string]$Point) {
    if ($TestCrashPoint -ceq $Point) {
        [Environment]::Exit(91)
    }
}

function Test-RecordedFiles([string]$Path, [object[]]$ExpectedFiles, [switch]$ExactFileSet) {
    if (-not (Test-Path -LiteralPath $Path -PathType Container)) {
        return $false
    }
    Assert-NoReparseTree $Path
    $base = [IO.Path]::GetFullPath($Path).TrimEnd('\', '/') + [IO.Path]::DirectorySeparatorChar
    $actual = @(
        Get-ChildItem -LiteralPath $Path -File -Recurse -Force | ForEach-Object {
            $_.FullName.Substring($base.Length).Replace('\', '/')
        } | Sort-Object
    )
    $wanted = @($ExpectedFiles | ForEach-Object { [string]$_.path } | Sort-Object)
    if ($ExactFileSet -and ($actual.Count -ne $wanted.Count -or
        [string]::Join("`n", $actual) -cne [string]::Join("`n", $wanted))) {
        return $false
    }
    foreach ($file in $ExpectedFiles) {
        $relative = ([string]$file.path).Replace('/', '\')
        $candidate = Join-Path $Path $relative
        if (-not (Test-Path -LiteralPath $candidate -PathType Leaf)) {
            return $false
        }
        $item = Get-Item -LiteralPath $candidate -Force
        if ($item.Length -ne [long]$file.size -or
            (Get-Sha256Hex $candidate) -cne [string]$file.sha256) {
            return $false
        }
    }
    return $true
}

function Test-PreviewTree([string]$Path, [object]$Transaction) {
    try {
        Assert-NoReparseTree $Path
    } catch {
        return $false
    }
    if (-not (Test-RecordedFiles $Path @($Transaction.previewFiles) -ExactFileSet)) {
        return $false
    }
    $expectedDirectories = @(
        foreach ($file in $Transaction.previewFiles) {
            $parts = ([string]$file.path).Split('/')
            $current = ''
            for ($index = 0; $index -lt ($parts.Length - 1); $index++) {
                $current = if ([string]::IsNullOrEmpty($current)) { $parts[$index] } else { "$current/$($parts[$index])" }
                $current
            }
        }
    ) | Sort-Object -Unique -CaseSensitive
    $actualDirectories = @(
        Get-ChildItem -LiteralPath $Path -Directory -Recurse -Force | ForEach-Object {
            $base = [IO.Path]::GetFullPath($Path).TrimEnd('\', '/') + [IO.Path]::DirectorySeparatorChar
            $_.FullName.Substring($base.Length).Replace('\', '/')
        } | Sort-Object -CaseSensitive
    )
    $actualDirectoryText = @($actualDirectories) -join "`n"
    $expectedDirectoryText = @($expectedDirectories) -join "`n"
    if ($actualDirectoryText -cne $expectedDirectoryText) {
        return $false
    }
    $helperPath = Join-Path $Path 'resources\remote\bridge-remote-linux-x64\bridge-remote'
    $helperManifest = Join-Path $Path 'resources\remote\bridge-remote-linux-x64\bridge-remote.manifest.json'
    $hasHelper = Test-Path -LiteralPath $helperPath -PathType Leaf
    $hasHelperManifest = Test-Path -LiteralPath $helperManifest -PathType Leaf
    if ($hasHelper -xor $hasHelperManifest) {
        return $false
    }
    if ($hasHelper) {
        try {
            $helperVersion = if ($Transaction.formatVersion -eq 1) {
                [string]$Transaction.previewVersion
            } else {
                [string]$Transaction.helperVersion
            }
            Assert-RemoteHelperMetadata $Path $helperVersion
        } catch {
            return $false
        }
    }
    if (@($Transaction.previewFiles | Where-Object { $_.path -clike 'resources/codex/*' }).Count -gt 0) {
        try { Assert-HostedComponentMetadata $Path ([string]$Transaction.helperVersion) } catch { return $false }
    }
    if (@($Transaction.previewFiles | Where-Object { $_.path -clike 'resources/vnt/*' }).Count -gt 0) {
        try { Assert-VntComponent $Path } catch { return $false }
    }
    return $true
}

function Test-PreviousTree([string]$Path, [object]$Transaction) {
    return Test-RecordedFiles $Path @($Transaction.previousFiles) -ExactFileSet
}

function Assert-NoUnfinishedTransaction([string]$Path) {
    if (-not (Test-Path -LiteralPath $backupRoot -PathType Container)) {
        return
    }
    $pendingStates = @('prepared', 'previous-moved', 'preview-installed', 'rollback-started', 'rollback-preview-moved', 'rollback-previous-restored')
    foreach ($candidate in Get-ChildItem -LiteralPath $backupRoot -Filter record.json -File -Recurse -Force) {
        Assert-NoReparsePath $candidate.FullName
        $data = Get-Content -LiteralPath $candidate.FullName -Raw | ConvertFrom-Json
        if ([string]::Equals([IO.Path]::GetFullPath([string]$data.installDirectory), $Path, [StringComparison]::OrdinalIgnoreCase) -and
            $pendingStates -ccontains [string]$data.state) {
            throw "An unfinished preview transaction must be recovered first: $($candidate.FullName)"
        }
    }
}

function Complete-InstallTransaction([object]$Transaction, [string]$RecordPath) {
    if ([string]$Transaction.state -cnotin @('prepared', 'previous-moved', 'preview-installed')) {
        throw 'The install transaction is not in a recoverable state.'
    }
    $installPath = [IO.Path]::GetFullPath([string]$Transaction.installDirectory)
    $recordParent = [IO.Path]::GetDirectoryName($RecordPath)
    $installParent = [IO.Path]::GetDirectoryName($installPath)
    $previous = Join-Path $recordParent 'previous-installation'
    $stage = Join-Path $installParent ('.cmb-rust-preview-' + [string]$Transaction.transactionId)
    $hadPrevious = [bool]$Transaction.previousInstallationExisted
    $targetExists = Test-Path -LiteralPath $installPath -PathType Container
    $targetIsPreview = $targetExists -and (Test-PreviewTree $installPath $Transaction)
    $previousExists = Test-Path -LiteralPath $previous -PathType Container
    $targetIsPrevious = $hadPrevious -and $targetExists -and (Test-PreviousTree $installPath $Transaction)
    $previousIsPrevious = $hadPrevious -and $previousExists -and (Test-PreviousTree $previous $Transaction)
    $stageIsPreview = Test-PreviewTree $stage $Transaction

    if ($hadPrevious -and $targetIsPrevious -and -not $previousExists -and -not $stageIsPreview) {
        $Transaction.state = 'aborted'
        Write-Record $RecordPath $Transaction
        return
    }

    $targetIsCommittedPreview = $targetIsPreview -and (
        ($hadPrevious -and $previousIsPrevious) -or (-not $hadPrevious -and -not $stageIsPreview)
    )
    if ($targetIsCommittedPreview) {
        if ($hadPrevious -and -not $previousIsPrevious) {
            throw 'The previous installation backup does not match its transaction record.'
        }
        $Transaction.state = 'preview-installed'
        Write-Record $RecordPath $Transaction
        $Transaction.state = 'installed'
        Write-Record $RecordPath $Transaction
        return
    }

    if ($targetIsPreview -and -not $targetIsPrevious) {
        throw 'The install destination contains an unrecorded preview tree.'
    }

    if ($targetExists -and -not $targetIsPrevious) {
        throw 'The install destination does not match either recorded installation.'
    }
    if ($hadPrevious) {
        if ($targetIsPrevious) {
            if ($previousExists) {
                throw 'Both the install destination and backup contain the previous installation.'
            }
            Move-Item -LiteralPath $installPath -Destination $previous
            Invoke-TestCrash 'install-after-previous-move'
            $previousIsPrevious = $true
            $Transaction.state = 'previous-moved'
            Write-Record $RecordPath $Transaction
        } elseif (-not $previousIsPrevious) {
            throw 'The previous installation is missing or does not match its transaction record.'
        }
    } elseif ($targetExists) {
        throw 'An unrecorded install destination appeared during recovery.'
    }

    if ($stageIsPreview) {
        if (Test-Path -LiteralPath $installPath) {
            throw 'The install destination is occupied during preview recovery.'
        }
        Move-Item -LiteralPath $stage -Destination $installPath
        Invoke-TestCrash 'install-after-preview-move'
        $Transaction.state = 'preview-installed'
        Write-Record $RecordPath $Transaction
        $Transaction.state = 'installed'
        Write-Record $RecordPath $Transaction
        return
    }

    if ($hadPrevious -and $previousIsPrevious -and -not (Test-Path -LiteralPath $installPath)) {
        Move-Item -LiteralPath $previous -Destination $installPath
        $Transaction.state = 'aborted'
        Write-Record $RecordPath $Transaction
        return
    }
    if (-not $hadPrevious -and -not (Test-Path -LiteralPath $installPath)) {
        $Transaction.state = 'aborted'
        Write-Record $RecordPath $Transaction
        return
    }
    throw 'No unambiguous staged preview is available to complete this transaction.'
}

function Remove-TransactionStage([object]$Transaction) {
    $installPath = [IO.Path]::GetFullPath([string]$Transaction.installDirectory)
    $installParent = [IO.Path]::GetDirectoryName($installPath)
    $stage = Join-Path $installParent ('.cmb-rust-preview-' + [string]$Transaction.transactionId)
    if (Test-Path -LiteralPath $stage) {
        $resolvedStage = (Resolve-Path -LiteralPath $stage).ProviderPath
        $null = Assert-ContainedPath $resolvedStage $installParent
        Assert-NoReparseTree $resolvedStage
        Remove-Item -LiteralPath $resolvedStage -Recurse -Force
    }
}

function Complete-RollbackTransaction([object]$Transaction, [string]$RecordPath) {
    $installPath = [IO.Path]::GetFullPath([string]$Transaction.installDirectory)
    $recordParent = [IO.Path]::GetDirectoryName($RecordPath)
    $previous = Join-Path $recordParent 'previous-installation'
    $displacedPreview = Join-Path $recordParent 'replaced-preview'
    $hadPrevious = [bool]$Transaction.previousInstallationExisted
    $targetExists = Test-Path -LiteralPath $installPath -PathType Container
    $targetIsPreview = $targetExists -and (Test-PreviewTree $installPath $Transaction)
    $targetIsPrevious = $hadPrevious -and $targetExists -and (Test-PreviousTree $installPath $Transaction)
    $previousExists = Test-Path -LiteralPath $previous -PathType Container
    $previousIsPrevious = $hadPrevious -and $previousExists -and (Test-PreviousTree $previous $Transaction)
    $displacedExists = Test-Path -LiteralPath $displacedPreview -PathType Container
    $displacedIsPreview = $displacedExists -and (Test-PreviewTree $displacedPreview $Transaction)

    if ($Transaction.state -ceq 'rolledBack') {
        if ($displacedIsPreview -and (($hadPrevious -and $targetIsPrevious -and -not $previousExists) -or
            (-not $hadPrevious -and -not $targetExists))) {
            return
        }
        throw 'The completed rollback no longer matches its recorded files.'
    }

    if ($hadPrevious -and -not ($targetIsPrevious -or $previousIsPrevious) -and $Transaction.state -cne 'rollback-previous-restored') {
        throw 'The previous installation is missing or does not match its transaction record.'
    }
    if ($Transaction.state -ceq 'rollback-started') {
        if ($targetIsPreview -and -not $displacedExists) {
            Move-Item -LiteralPath $installPath -Destination $displacedPreview
            Invoke-TestCrash 'rollback-after-preview-move'
            $displacedIsPreview = $true
            $targetExists = $false
            $targetIsPreview = $false
            $targetIsPrevious = $false
        } elseif (-not $targetExists -and $displacedIsPreview) {
            $displacedIsPreview = $true
        } else {
            throw 'The installed preview cannot be matched to an unambiguous rollback state.'
        }
        $Transaction.state = 'rollback-preview-moved'
        Write-Record $RecordPath $Transaction
    }

    if ($Transaction.state -cnotin @('rollback-preview-moved', 'rollback-previous-restored')) {
        throw 'The rollback record is not in a recoverable state.'
    }
    if (-not $displacedIsPreview) {
        throw 'The displaced preview is missing or does not match its transaction record.'
    }
    if ($hadPrevious) {
        if ($targetIsPrevious -and -not $previousExists) {
            $Transaction.state = 'rolledBack'
            $Transaction | Add-Member -MemberType NoteProperty -Name rolledBackAt -Value ([DateTime]::UtcNow.ToString('o')) -Force
            Write-Record $RecordPath $Transaction
            return
        }
        if ($targetExists -or -not $previousIsPrevious) {
            throw 'The previous installation cannot be restored without overwriting an unknown directory.'
        }
        Move-Item -LiteralPath $previous -Destination $installPath
        Invoke-TestCrash 'rollback-after-previous-restore'
        $Transaction.state = 'rollback-previous-restored'
        Write-Record $RecordPath $Transaction
    } elseif ($targetExists) {
        throw 'The install destination is occupied during first-install rollback.'
    }
    $Transaction.state = 'rolledBack'
    $Transaction | Add-Member -MemberType NoteProperty -Name rolledBackAt -Value ([DateTime]::UtcNow.ToString('o')) -Force
    Write-Record $RecordPath $Transaction
}

if ([IO.Path]::GetFileName($installRoot) -cne 'Codex Mobile Bridge') {
    throw 'InstallDirectory must end in Codex Mobile Bridge.'
}
if (($Action -eq 'Install' -and [string]::IsNullOrWhiteSpace($PackageDirectory)) -or
    ($Action -ne 'Install' -and [string]::IsNullOrWhiteSpace($Record)) -or
    ($Action -eq 'Install' -and -not [string]::IsNullOrWhiteSpace($Record)) -or
    ($Action -ne 'Install' -and -not [string]::IsNullOrWhiteSpace($PackageDirectory))) {
    throw 'Install requires PackageDirectory; Rollback and Recover require Record.'
}
Assert-NoReparsePath $installRoot
if (-not [string]::IsNullOrWhiteSpace($TransactionDirectory)) {
    $testRoot = [IO.Path]::GetFullPath((Join-Path $root '.tmp'))
    $installRelative = $installRoot.Substring($testRoot.TrimEnd('\', '/').Length).TrimStart('\', '/')
    $fixtureName = ($installRelative -split '[\\/]')[0]
    if ($fixtureName -cnotmatch '^windows-preview-test-[a-f0-9]{32}$') {
        throw 'Explicit TransactionDirectory is only permitted for an isolated Windows preview test fixture.'
    }
    $fixtureRoot = Join-Path $testRoot $fixtureName
    $null = Assert-ContainedPath $installRoot $fixtureRoot
    $null = Assert-ContainedPath $backupRoot $fixtureRoot
} elseif (-not [string]::IsNullOrWhiteSpace($TestCrashPoint)) {
    throw 'TestCrashPoint requires an isolated TransactionDirectory.'
}
Assert-NoReparsePath $backupRoot
$null = [IO.Directory]::CreateDirectory($backupRoot)
Assert-NoReparsePath $backupRoot
$transactionLockPath = Join-Path $backupRoot '.transaction.lock'
Assert-NoReparsePath $transactionLockPath
try {
    $transactionLock = [IO.FileStream]::new($transactionLockPath, [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
} catch [IO.IOException] {
    throw 'Another preview installation transaction is already active.'
}
if ($Action -eq 'Install') {
    $resolvedPackage = (Resolve-Path -LiteralPath $PackageDirectory).ProviderPath
    if (-not (Test-Path -LiteralPath $resolvedPackage -PathType Container)) {
        throw 'PackageDirectory must be an extracted package directory.'
    }
    $null = Assert-ContainedPath $resolvedPackage $root
    Assert-NoReparsePath $resolvedPackage
    $manifest = Read-PreviewManifest $resolvedPackage
    Assert-WebView2Runtime
    Assert-NoRunningInstallProcesses $installRoot
    Assert-NoUnfinishedTransaction $installRoot
    Assert-SameVolume @($resolvedPackage, $installRoot, $backupRoot)

    $id = Get-Date -Format 'yyyyMMdd-HHmmss-fff'
    $transaction = Join-Path $backupRoot $id
    $transaction = Assert-ContainedPath $transaction $backupRoot
    Assert-NoReparsePath $backupRoot
    if (Test-Path -LiteralPath $transaction) {
        throw "Backup transaction already exists: $transaction"
    }
    $null = [IO.Directory]::CreateDirectory($backupRoot)
    Assert-NoReparsePath $backupRoot
    $null = [IO.Directory]::CreateDirectory($transaction)
    $previous = Join-Path $transaction 'previous-installation'
    $recordPath = Join-Path $transaction 'record.json'
    $installParent = [IO.Path]::GetDirectoryName($installRoot)
    $stage = Join-Path $installParent ('.cmb-rust-preview-' + $id)
    $null = Assert-ContainedPath $stage $installParent
    if (Test-Path -LiteralPath $stage) {
        throw "Install staging path already exists: $stage"
    }

    $hadPrevious = Test-Path -LiteralPath $installRoot -PathType Container
    $oldFiles = @()
    if ($hadPrevious) {
        Assert-NoReparseTree $installRoot
        $oldFiles = @(Get-TreeManifest $installRoot)
    } elseif (Test-Path -LiteralPath $installRoot) {
        throw "Install destination is not a directory: $installRoot"
    }
    $recordData = [ordered]@{
        formatVersion = 2
        transactionId = $id
        state = 'prepared'
        createdAt = [DateTime]::UtcNow.ToString('o')
        installDirectory = $installRoot
        packageDirectory = $resolvedPackage
        productVersion = [string]$manifest.productVersion
        helperVersion = [string]$manifest.resolvedHelperVersion
        previewFiles = @($manifest.files)
        previousInstallationExisted = $hadPrevious
        previousInstallationDirectory = if ($hadPrevious) { $previous } else { $null }
        previousFiles = $oldFiles
    }

    $null = [IO.Directory]::CreateDirectory($installParent)
    Assert-NoReparsePath $installParent
    $recordWritten = $false
    try {
        Write-Record $recordPath $recordData
        $recordWritten = $true
        Invoke-TestCrash 'install-after-record-publish'
        $null = [IO.Directory]::CreateDirectory($stage)
        foreach ($file in $manifest.files) {
            $relative = ([string]$file.path).Replace('/', '\')
            $sourceFile = Join-Path $resolvedPackage $relative
            $destinationFile = Join-Path $stage $relative
            $destinationDirectory = [IO.Path]::GetDirectoryName($destinationFile)
            $null = [IO.Directory]::CreateDirectory($destinationDirectory)
            Copy-Item -LiteralPath $sourceFile -Destination $destinationFile
        }
        Assert-FileManifest $stage @($manifest.files)
        Assert-ExactFileSet $stage @($manifest.files | ForEach-Object { [string]$_.path })
        Assert-ExactDirectorySet $stage @(Get-PayloadDirectories @($manifest.files))
        Complete-InstallTransaction $recordData $recordPath
    } finally {
        if ((Test-Path -LiteralPath $stage) -and
            ((-not $recordWritten) -or ([string]$recordData.state -cin @('installed', 'aborted')))) {
            $resolvedStage = (Resolve-Path -LiteralPath $stage).ProviderPath
            $null = Assert-ContainedPath $resolvedStage $installParent
            Assert-NoReparseTree $resolvedStage
            Remove-Item -LiteralPath $resolvedStage -Recurse -Force
        }
    }
    Write-Output "Rust preview installed. Rollback record: $recordPath"
    exit 0
}

$resolvedRecord = (Resolve-Path -LiteralPath $Record).ProviderPath
$null = Assert-ContainedPath $resolvedRecord $backupRoot
Assert-NoReparsePath $resolvedRecord
$recordParent = [IO.Path]::GetDirectoryName($resolvedRecord)
$recordData = Read-TransactionRecord $resolvedRecord
if (-not [string]::Equals([IO.Path]::GetFullPath([string]$recordData.installDirectory), $installRoot, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'The preview transaction record belongs to another installation.'
}
Assert-SameVolume @($installRoot, $backupRoot)
if ($Action -eq 'Recover') {
    Assert-NoRunningInstallProcesses $installRoot
    if ([string]$recordData.state -cin @('prepared', 'previous-moved', 'preview-installed')) {
        Complete-InstallTransaction $recordData $resolvedRecord
    } elseif ([string]$recordData.state -cin @('rollback-started', 'rollback-preview-moved', 'rollback-previous-restored')) {
        Complete-RollbackTransaction $recordData $resolvedRecord
    } elseif ([string]$recordData.state -cin @('installed', 'rolledBack', 'aborted')) {
        Write-Output "No unfinished preview transaction needs recovery: $($recordData.state)"
        exit 0
    } else {
        throw 'The preview transaction cannot be recovered from its recorded state.'
    }
    if ([string]$recordData.state -ceq 'aborted') {
        Remove-TransactionStage $recordData
    }
    Write-Output "Preview transaction recovered: $($recordData.state)"
    exit 0
}
if ($recordData.state -cne 'installed') {
    throw 'The rollback record is invalid, already used or belongs to another installation.'
}
Assert-NoRunningInstallProcesses $installRoot
$previewFiles = @($recordData.previewFiles)
if (-not (Test-Path -LiteralPath $installRoot -PathType Container)) {
    throw 'The installed Rust preview is missing.'
}
if (-not (Test-PreviewTree $installRoot $recordData)) {
    throw 'The installed preview does not match its recorded files.'
}

$hadPrevious = [bool]$recordData.previousInstallationExisted
$previous = Join-Path $recordParent 'previous-installation'
if ($hadPrevious) {
    $null = Assert-ContainedPath $recordData.previousInstallationDirectory $recordParent
    if (-not [IO.Directory]::Exists($previous)) {
        throw 'The previous installation backup is missing.'
    }
    Assert-NoReparseTree $previous
    Assert-FileManifest $previous @($recordData.previousFiles)
    Assert-ExactFileSet $previous @($recordData.previousFiles | ForEach-Object { [string]$_.path })
}

$displacedPreview = Join-Path $recordParent 'replaced-preview'
if (Test-Path -LiteralPath $displacedPreview) {
    throw "Rollback staging path already exists: $displacedPreview"
}
Assert-ExactFileSet $installRoot @($previewFiles | ForEach-Object { [string]$_.path })
if ($hadPrevious) {
    $null = Assert-ContainedPath $recordData.previousInstallationDirectory $recordParent
    Assert-FileManifest $previous @($recordData.previousFiles)
    Assert-ExactFileSet $previous @($recordData.previousFiles | ForEach-Object { [string]$_.path })
}
$recordData.state = 'rollback-started'
Write-Record $resolvedRecord $recordData
Complete-RollbackTransaction $recordData $resolvedRecord
Write-Output "Rust preview rolled back. Previous installation restored at $installRoot"
