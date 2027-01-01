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
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).ProviderPath
$id = [Guid]::NewGuid().ToString('N')
$fixture = Join-Path $repo ".tmp\windows-preview-test-$id"
$package = Join-Path $fixture 'package'
$legacyPackage = Join-Path $fixture 'legacy-v5-package'
$target = Join-Path $fixture 'Codex Mobile Bridge'
$legacyTarget = Join-Path $fixture 'Legacy Manifest Install\Codex Mobile Bridge'
$unsafeTarget = Join-Path $repo ".tmp\untrusted-preview-target-$id\Codex Mobile Bridge"
$invalidTarget = Join-Path $fixture 'Rejected Package Install\Codex Mobile Bridge'
$invalidMetadataPackage = Join-Path $fixture 'invalid-metadata-package'
$invalidMetadataTarget = Join-Path $fixture 'Rejected Metadata Install\Codex Mobile Bridge'
$invalidHelperVersionPackage = Join-Path $fixture 'invalid-helper-version-package'
$invalidHelperVersionTarget = Join-Path $fixture 'Rejected Helper Version Install\Codex Mobile Bridge'
$helperRelativePath = 'resources\remote\bridge-remote-linux-x64\bridge-remote'
$helperManifestRelativePath = 'resources\remote\bridge-remote-linux-x64\bridge-remote.manifest.json'
$transactionRoot = Join-Path $fixture 'transactions'
$legacyTransactionRoot = Join-Path $fixture 'transactions-legacy-manifest'
$zip = Join-Path $repo 'dist\rust-windows\bridge-desktop-windows-x64.zip'
$record = $null
$passed = $false

function Invoke-CapturedPowerShell([string]$ScriptPath, [string[]]$Arguments, [string]$CrashPoint = $null) {
    $previousPreference = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $childArguments = @($Arguments)
        if (-not [string]::IsNullOrWhiteSpace($CrashPoint)) {
            $childArguments += @('-TestCrashPoint', $CrashPoint)
        }
        $output = @(& powershell.exe -NoProfile -ExecutionPolicy Bypass -File $ScriptPath @childArguments 2>&1)
        $exitCode = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $previousPreference
    }
    return [pscustomobject]@{ ExitCode = $exitCode; Output = $output }
}

function Get-OnlyTransactionRecord([string]$Directory) {
    $records = @(Get-ChildItem -LiteralPath $Directory -Filter record.json -File -Recurse -Force)
    if ($records.Count -ne 1) {
        throw "Expected exactly one isolated transaction record in $Directory."
    }
    return $records[0].FullName
}

function Get-TestFileManifest([string]$Directory, [string[]]$RelativePaths) {
    @(
        foreach ($relative in $RelativePaths) {
            $filePath = Join-Path $Directory $relative.Replace('/', '\')
            [ordered]@{
                path = $relative
                sha256 = Get-Sha256Hex $filePath
                size = (Get-Item -LiteralPath $filePath).Length
            }
        }
    )
}

function New-LegacyRemoteHelperFixture([string]$Directory, [string]$Version) {
    $helperDirectory = Join-Path $Directory 'resources\remote\bridge-remote-linux-x64'
    $null = New-Item -ItemType Directory -Path $helperDirectory -Force
    $helper = Join-Path $helperDirectory 'bridge-remote'
    $bytes = [byte[]]::new(64)
    $bytes[0] = 0x7F
    $bytes[1] = 0x45
    $bytes[2] = 0x4C
    $bytes[3] = 0x46
    $bytes[4] = 2
    $bytes[5] = 1
    $bytes[18] = 0x3E
    [IO.File]::WriteAllBytes($helper, $bytes)
    $metadata = [ordered]@{
        formatVersion = 1
        version = $Version
        platform = 'linux'
        architecture = 'x86_64'
        executable = 'bridge-remote'
        sha256 = Get-Sha256Hex $helper
        size = $bytes.Length
    }
    [IO.File]::WriteAllText(
        (Join-Path $helperDirectory 'bridge-remote.manifest.json'),
        (($metadata | ConvertTo-Json -Depth 5) + "`n"),
        [Text.UTF8Encoding]::new($false)
    )
}

function Invoke-InstallRecovery([string]$TransactionRoot, [string]$RecordPath, [string]$InstallPath = $target) {
    return Invoke-CapturedPowerShell (Join-Path $PSScriptRoot 'install-rust-windows-preview.ps1') @(
        '-Action', 'Recover', '-Record', $RecordPath, '-InstallDirectory', $InstallPath,
        '-TransactionDirectory', $TransactionRoot
    )
}

if (-not (Test-Path -LiteralPath $zip -PathType Leaf)) {
    throw 'Build the Windows preview package before running this isolated test.'
}
$checksumLine = (Get-Content -LiteralPath ($zip + '.sha256') -Raw).Trim()
$checksum = [regex]::Match($checksumLine, '^([0-9a-f]{64})  bridge-desktop-windows-x64\.zip$')
if (-not $checksum.Success -or
    (Get-Sha256Hex $zip) -cne $checksum.Groups[1].Value) {
    throw 'The Windows preview ZIP checksum failed.'
}

$null = New-Item -ItemType Directory -Path $package -Force
Expand-Archive -LiteralPath $zip -DestinationPath $package -Force
if (Test-Path -LiteralPath (Join-Path $package 'bridge-gatewayd.exe')) {
    throw 'The Windows desktop package must not include a separate Gateway worker.'
}
$previewManifest = Get-Content -LiteralPath (Join-Path $package 'preview-manifest.json') -Raw | ConvertFrom-Json
if ($previewManifest.formatVersion -ne 8 -or $previewManifest.files.Count -ne 13) {
    throw 'The Windows preview manifest does not describe the command host, Linux helper, Hosted and VNT components.'
}
$expectedPackageFiles = @(
    'Codex Mobile Bridge.exe', 'LICENSE', 'NOTICE', 'README.md',
    $helperRelativePath.Replace('\', '/'), $helperManifestRelativePath.Replace('\', '/'),
    'resources/codex/bridge-codex-hosted-windows-x64/bridge-codex-hosted.exe',
    'resources/codex/bridge-codex-hosted-windows-x64/bridge-codex-hosted.manifest.json',
    'resources/vnt/bridge-vnt.exe', 'resources/vnt/bridge-vnt.sha256',
    'resources/vnt/VNT-Apache-2.0.txt', 'resources/vnt/Bridge-VNT-LICENSE.txt',
    'resources/vnt/bridge-vnt-source.tar.gz',
    'preview-manifest.json'
)
$actualPackageFiles = @(
    Get-ChildItem -LiteralPath $package -File -Recurse | ForEach-Object {
        $_.FullName.Substring($package.Length + 1).Replace('\', '/')
    } | Sort-Object
)
if ([string]::Join("`n", $actualPackageFiles) -cne [string]::Join("`n", ($expectedPackageFiles | Sort-Object))) {
    throw 'The Windows Tauri package contains a Gateway or unexpected resource.'
}
$packagedHelperPath = Join-Path $package $helperRelativePath
$packagedHelperManifest = Get-Content -LiteralPath (Join-Path $package $helperManifestRelativePath) -Raw | ConvertFrom-Json
$helperVersion = if ($previewManifest.formatVersion -eq 5) {
    [string]$previewManifest.version
} else {
    [string]$previewManifest.helperVersion
}
$productMetadata = Get-Content -LiteralPath (Join-Path $repo 'package.json') -Raw -Encoding UTF8 | ConvertFrom-Json
if ($packagedHelperManifest.version -cne $helperVersion -or
    $packagedHelperManifest.platform -cne 'linux' -or $packagedHelperManifest.architecture -cne 'x86_64' -or
    $packagedHelperManifest.executable -cne 'bridge-remote' -or
    $packagedHelperManifest.sha256 -cne (Get-Sha256Hex $packagedHelperPath) -or
    $packagedHelperManifest.size -ne (Get-Item -LiteralPath $packagedHelperPath).Length) {
    throw 'The packaged Linux helper does not match its versioned manifest.'
}
if ($previewManifest.formatVersion -eq 8 -and
    ($previewManifest.version -cne $productMetadata.version -or
        $previewManifest.identifier -cne $productMetadata.build.appId -or
        $previewManifest.helperVersion -cne $packagedHelperManifest.version)) {
    throw 'The packaged product/helper metadata differs from package.json or the helper manifest.'
}

$null = New-Item -ItemType Directory -Path $legacyPackage -Force
$legacyFiles = @($previewManifest.files | Where-Object {
    $_.path -cnotlike 'resources/codex/*' -and $_.path -cnotlike 'resources/vnt/*'
})
foreach ($file in $legacyFiles) {
    $destination = Join-Path $legacyPackage $file.path
    $null = [IO.Directory]::CreateDirectory((Split-Path -Parent $destination))
    Copy-Item -LiteralPath (Join-Path $package $file.path) -Destination $destination
}
$legacyManifest = [ordered]@{
    formatVersion = 5
    product = 'Codex Mobile Bridge'
    version = $helperVersion
    platform = 'windows'
    architecture = 'x64'
    executable = 'Codex Mobile Bridge.exe'
    sha256 = $previewManifest.sha256
    files = $legacyFiles
}
[IO.File]::WriteAllText(
    (Join-Path $legacyPackage 'preview-manifest.json'),
    (($legacyManifest | ConvertTo-Json -Depth 8) + "`n"),
    [Text.UTF8Encoding]::new($false)
)

$syntheticProductVersion = '99.98.97-rustcandidate'
$syntheticIdentifier = [string]$productMetadata.build.appId
$v6Manifest = [ordered]@{
    formatVersion = 6
    product = 'Codex Mobile Bridge'
    version = $syntheticProductVersion
    identifier = $syntheticIdentifier
    helperVersion = $helperVersion
    platform = 'windows'
    architecture = 'x64'
    executable = 'Codex Mobile Bridge.exe'
    sha256 = $previewManifest.sha256
    files = $legacyFiles
}
$v6Package = Join-Path $fixture 'legacy-v6-package'
$null = [IO.Directory]::CreateDirectory($v6Package)
Copy-Item -Path (Join-Path $legacyPackage '*') -Destination $v6Package -Recurse -Force
[IO.File]::WriteAllText(
    (Join-Path $v6Package 'preview-manifest.json'),
    (($v6Manifest | ConvertTo-Json -Depth 8) + "`n"),
    [Text.UTF8Encoding]::new($false)
)
$v7Manifest = [ordered]@{}
foreach ($property in $v6Manifest.GetEnumerator()) { $v7Manifest[$property.Key] = $property.Value }
$v7Manifest.formatVersion = 7
$v7Manifest.files = @($previewManifest.files | Where-Object { $_.path -cnotlike 'resources/vnt/*' })
$v7Package = Join-Path $fixture 'legacy-v7-package'
$null = [IO.Directory]::CreateDirectory($v7Package)
foreach ($file in $v7Manifest.files) {
    $destination = Join-Path $v7Package $file.path
    $null = [IO.Directory]::CreateDirectory((Split-Path -Parent $destination))
    Copy-Item -LiteralPath (Join-Path $package $file.path) -Destination $destination
}
[IO.File]::WriteAllText(
    (Join-Path $v7Package 'preview-manifest.json'),
    (($v7Manifest | ConvertTo-Json -Depth 8) + "`n"),
    [Text.UTF8Encoding]::new($false)
)
$currentManifest = [ordered]@{}
foreach ($property in $v6Manifest.GetEnumerator()) { $currentManifest[$property.Key] = $property.Value }
$currentManifest.formatVersion = 8
$currentManifest.files = @($previewManifest.files)
[IO.File]::WriteAllText(
    (Join-Path $package 'preview-manifest.json'),
    (($currentManifest | ConvertTo-Json -Depth 8) + "`n"),
    [Text.UTF8Encoding]::new($false)
)
$previewManifest = Get-Content -LiteralPath (Join-Path $package 'preview-manifest.json') -Raw | ConvertFrom-Json
if ($previewManifest.version -ceq $previewManifest.helperVersion) {
    throw 'The synthetic current package must keep its product and helper versions distinct.'
}

$null = New-Item -ItemType Directory -Path $invalidTarget -Force
$invalidSentinel = Join-Path $invalidTarget 'must-remain.txt'
[IO.File]::WriteAllText($invalidSentinel, 'unmodified')
$tamperedReadme = Join-Path $package 'README.md'
$originalReadmeBytes = [IO.File]::ReadAllBytes($tamperedReadme)
try {
    $tamperedBytes = [IO.File]::ReadAllBytes($tamperedReadme)
    $tamperedBytes[$tamperedBytes.Length - 1] = $tamperedBytes[$tamperedBytes.Length - 1] -bxor 0x01
    [IO.File]::WriteAllBytes($tamperedReadme, $tamperedBytes)
    $invalidResult = Invoke-CapturedPowerShell (Join-Path $PSScriptRoot 'install-rust-windows-preview.ps1') @('-Action', 'Install', '-PackageDirectory', $package, '-InstallDirectory', $invalidTarget, '-TransactionDirectory', $transactionRoot)
    if ($invalidResult.ExitCode -eq 0 -or [IO.File]::ReadAllText($invalidSentinel) -cne 'unmodified') {
        $invalidResult.Output | Write-Output
        throw 'The installer accepted a modified package payload or changed the isolated destination.'
    }
} finally {
    [IO.File]::WriteAllBytes($tamperedReadme, $originalReadmeBytes)
}

$originalHelperBytes = [IO.File]::ReadAllBytes($packagedHelperPath)
try {
    $tamperedHelperBytes = [IO.File]::ReadAllBytes($packagedHelperPath)
    $tamperedHelperBytes[$tamperedHelperBytes.Length - 1] = $tamperedHelperBytes[$tamperedHelperBytes.Length - 1] -bxor 0x01
    [IO.File]::WriteAllBytes($packagedHelperPath, $tamperedHelperBytes)
    $helperTamperResult = Invoke-CapturedPowerShell (Join-Path $PSScriptRoot 'install-rust-windows-preview.ps1') @('-Action', 'Install', '-PackageDirectory', $package, '-InstallDirectory', $invalidTarget, '-TransactionDirectory', $transactionRoot)
    if ($helperTamperResult.ExitCode -eq 0 -or [IO.File]::ReadAllText($invalidSentinel) -cne 'unmodified') {
        $helperTamperResult.Output | Write-Output
        throw 'The installer accepted a modified Linux helper or changed the isolated destination.'
    }
} finally {
    [IO.File]::WriteAllBytes($packagedHelperPath, $originalHelperBytes)
}

$vntDigestPath = Join-Path $package 'resources\vnt\bridge-vnt.sha256'
$originalVntDigest = [IO.File]::ReadAllBytes($vntDigestPath)
$currentManifestPath = Join-Path $package 'preview-manifest.json'
$originalCurrentManifest = [IO.File]::ReadAllBytes($currentManifestPath)
try {
    [IO.File]::WriteAllText($vntDigestPath, ('0' * 64) + "`n", [Text.UTF8Encoding]::new($false))
    $badVntManifest = Get-Content -LiteralPath $currentManifestPath -Raw | ConvertFrom-Json
    $sidecar = @($badVntManifest.files | Where-Object path -CEQ 'resources/vnt/bridge-vnt.sha256')[0]
    $sidecar.sha256 = Get-Sha256Hex $vntDigestPath
    $sidecar.size = (Get-Item -LiteralPath $vntDigestPath).Length
    [IO.File]::WriteAllText($currentManifestPath, (($badVntManifest | ConvertTo-Json -Depth 8) + "`n"), [Text.UTF8Encoding]::new($false))
    $vntTamperResult = Invoke-CapturedPowerShell (Join-Path $PSScriptRoot 'install-rust-windows-preview.ps1') @(
        '-Action', 'Install', '-PackageDirectory', $package, '-InstallDirectory', $invalidTarget,
        '-TransactionDirectory', $transactionRoot
    )
    if ($vntTamperResult.ExitCode -eq 0 -or [IO.File]::ReadAllText($invalidSentinel) -cne 'unmodified') {
        $vntTamperResult.Output | Write-Output
        throw 'The installer accepted a VNT checksum inconsistent with its executable.'
    }
} finally {
    [IO.File]::WriteAllBytes($vntDigestPath, $originalVntDigest)
    [IO.File]::WriteAllBytes($currentManifestPath, $originalCurrentManifest)
}

$null = New-Item -ItemType Directory -Path $invalidMetadataPackage -Force
Copy-Item -Path (Join-Path $package '*') -Destination $invalidMetadataPackage -Recurse -Force
$invalidPreviewManifestPath = Join-Path $invalidMetadataPackage 'preview-manifest.json'
$invalidPreviewManifest = Get-Content -LiteralPath $invalidPreviewManifestPath -Raw | ConvertFrom-Json
$invalidPreviewManifest.formatVersion = 4
[IO.File]::WriteAllText($invalidPreviewManifestPath, (($invalidPreviewManifest | ConvertTo-Json -Depth 8) + "`n"), [Text.UTF8Encoding]::new($false))
$null = New-Item -ItemType Directory -Path $invalidMetadataTarget -Force
$invalidMetadataSentinel = Join-Path $invalidMetadataTarget 'must-remain.txt'
[IO.File]::WriteAllText($invalidMetadataSentinel, 'unmodified')
$invalidMetadataResult = Invoke-CapturedPowerShell (Join-Path $PSScriptRoot 'install-rust-windows-preview.ps1') @('-Action', 'Install', '-PackageDirectory', $invalidMetadataPackage, '-InstallDirectory', $invalidMetadataTarget, '-TransactionDirectory', $transactionRoot)
if ($invalidMetadataResult.ExitCode -eq 0 -or [IO.File]::ReadAllText($invalidMetadataSentinel) -cne 'unmodified') {
    $invalidMetadataResult.Output | Write-Output
    throw 'The installer accepted an obsolete Windows package manifest or changed the isolated destination.'
}

$installer = Join-Path $PSScriptRoot 'install-rust-windows-preview.ps1'
$null = New-Item -ItemType Directory -Path $invalidHelperVersionPackage -Force
Copy-Item -Path (Join-Path $package '*') -Destination $invalidHelperVersionPackage -Recurse -Force
$invalidHelperManifestPath = Join-Path $invalidHelperVersionPackage 'preview-manifest.json'
$invalidHelperManifest = Get-Content -LiteralPath $invalidHelperManifestPath -Raw | ConvertFrom-Json
$invalidHelperManifest.helperVersion = $syntheticProductVersion
[IO.File]::WriteAllText($invalidHelperManifestPath, (($invalidHelperManifest | ConvertTo-Json -Depth 8) + "`n"), [Text.UTF8Encoding]::new($false))
$null = New-Item -ItemType Directory -Path $invalidHelperVersionTarget -Force
$invalidHelperVersionSentinel = Join-Path $invalidHelperVersionTarget 'must-remain.txt'
[IO.File]::WriteAllText($invalidHelperVersionSentinel, 'unmodified')
$invalidHelperVersionResult = Invoke-CapturedPowerShell $installer @(
    '-Action', 'Install', '-PackageDirectory', $invalidHelperVersionPackage,
    '-InstallDirectory', $invalidHelperVersionTarget, '-TransactionDirectory', $transactionRoot
)
if ($invalidHelperVersionResult.ExitCode -eq 0 -or
    [IO.File]::ReadAllText($invalidHelperVersionSentinel) -cne 'unmodified') {
    $invalidHelperVersionResult.Output | Write-Output
    throw 'The installer accepted a v6 helper version that differs from its sidecar manifest.'
}

$null = New-Item -ItemType Directory -Path $legacyTarget -Force
[IO.File]::WriteAllText((Join-Path $legacyTarget 'legacy-sentinel.txt'), 'preserved v5 test installation')
$legacyManifestCrash = Invoke-CapturedPowerShell $installer @(
    '-Action', 'Install', '-PackageDirectory', $legacyPackage, '-InstallDirectory', $legacyTarget,
    '-TransactionDirectory', $legacyTransactionRoot
) 'install-after-preview-move'
if ($legacyManifestCrash.ExitCode -ne 91) {
    $legacyManifestCrash.Output | Write-Output
    throw 'The synthetic v5 manifest did not reach its v2 transaction crash point.'
}
$legacyManifestRecord = Get-OnlyTransactionRecord $legacyTransactionRoot
$legacyManifestRecordData = Get-Content -LiteralPath $legacyManifestRecord -Raw | ConvertFrom-Json
if ($legacyManifestRecordData.formatVersion -ne 2 -or
    $legacyManifestRecordData.productVersion -cne $helperVersion -or
    $legacyManifestRecordData.helperVersion -cne $helperVersion -or
    $legacyManifestRecordData.PSObject.Properties.Name -contains 'previewVersion') {
    throw 'The v5-to-v2 transaction did not preserve the legacy version while keeping explicit v2 fields.'
}
$legacyManifestRecovery = Invoke-InstallRecovery $legacyTransactionRoot $legacyManifestRecord $legacyTarget
if ($legacyManifestRecovery.ExitCode -ne 0 -or
    -not (Test-Path -LiteralPath (Join-Path $legacyTarget 'Codex Mobile Bridge.exe')) -or
    (Get-Content -LiteralPath $legacyManifestRecord -Raw | ConvertFrom-Json).state -cne 'installed') {
    $legacyManifestRecovery.Output | Write-Output
    throw 'Recovery failed for a synthetic v5 package recorded as transaction v2.'
}
$legacyManifestRollback = Invoke-CapturedPowerShell $installer @(
    '-Action', 'Rollback', '-Record', $legacyManifestRecord, '-InstallDirectory', $legacyTarget,
    '-TransactionDirectory', $legacyTransactionRoot
)
if ($legacyManifestRollback.ExitCode -ne 0 -or
    [IO.File]::ReadAllText((Join-Path $legacyTarget 'legacy-sentinel.txt')) -cne 'preserved v5 test installation') {
    $legacyManifestRollback.Output | Write-Output
    throw 'Rollback failed for a synthetic v5 package recorded as transaction v2.'
}

$v6Target = Join-Path $fixture 'v6-installation\Codex Mobile Bridge'
$v6Transactions = Join-Path $fixture 'v6-transactions'
$v6Install = Invoke-CapturedPowerShell $installer @(
    '-Action', 'Install', '-PackageDirectory', $v6Package, '-InstallDirectory', $v6Target,
    '-TransactionDirectory', $v6Transactions
)
if ($v6Install.ExitCode -ne 0 -or -not (Test-Path -LiteralPath (Join-Path $v6Target 'Codex Mobile Bridge.exe'))) {
    $v6Install.Output | Write-Output
    throw 'The earlier six-file v6 package was not accepted for installation and recovery.'
}
$v6Record = Get-OnlyTransactionRecord $v6Transactions
$v6Rollback = Invoke-CapturedPowerShell $installer @(
    '-Action', 'Rollback', '-Record', $v6Record, '-InstallDirectory', $v6Target,
    '-TransactionDirectory', $v6Transactions
)
if ($v6Rollback.ExitCode -ne 0 -or (Test-Path -LiteralPath $v6Target)) {
    $v6Rollback.Output | Write-Output
    throw 'The earlier six-file v6 package did not roll back its first installation.'
}

$v7Target = Join-Path $fixture 'v7-installation\Codex Mobile Bridge'
$v7Transactions = Join-Path $fixture 'v7-transactions'
$v7Install = Invoke-CapturedPowerShell $installer @(
    '-Action', 'Install', '-PackageDirectory', $v7Package, '-InstallDirectory', $v7Target,
    '-TransactionDirectory', $v7Transactions
)
if ($v7Install.ExitCode -ne 0 -or -not (Test-Path -LiteralPath (Join-Path $v7Target 'Codex Mobile Bridge.exe'))) {
    $v7Install.Output | Write-Output
    throw 'The earlier eight-file v7 package was not accepted for installation.'
}
$v7Record = Get-OnlyTransactionRecord $v7Transactions
$v7Rollback = Invoke-CapturedPowerShell $installer @(
    '-Action', 'Rollback', '-Record', $v7Record, '-InstallDirectory', $v7Target,
    '-TransactionDirectory', $v7Transactions
)
if ($v7Rollback.ExitCode -ne 0 -or (Test-Path -LiteralPath $v7Target)) {
    $v7Rollback.Output | Write-Output
    throw 'The earlier eight-file v7 package did not roll back its first installation.'
}

$null = New-Item -ItemType Directory -Path $target -Force
[IO.File]::WriteAllText((Join-Path $target 'legacy.txt'), 'old installation')
[IO.File]::WriteAllText((Join-Path $target 'uninstaller.exe'), 'preserved old uninstall payload')
[IO.File]::WriteAllBytes((Join-Path $target 'empty.dat'), [byte[]]@())
$null = New-Item -ItemType Directory -Path (Join-Path $target 'resources') -Force
[IO.File]::WriteAllText((Join-Path $target 'resources\payload.dat'), 'legacy resource')

$unsafeOverride = Invoke-CapturedPowerShell $installer @(
    '-Action', 'Install', '-PackageDirectory', $package, '-InstallDirectory', $unsafeTarget,
    '-TransactionDirectory', $transactionRoot
)
if ($unsafeOverride.ExitCode -eq 0 -or (Test-Path -LiteralPath $unsafeTarget)) {
    $unsafeOverride.Output | Write-Output
    throw 'The explicit test transaction root was accepted for a target outside its isolated fixture.'
}
$result = Invoke-CapturedPowerShell $installer @('-Action', 'Install', '-PackageDirectory', $package, '-InstallDirectory', $target, '-TransactionDirectory', $transactionRoot)
if ($result.ExitCode -ne 0) {
    $result.Output | Write-Output
    throw 'Isolated install test failed.'
}
$result.Output | Write-Output
$recordLine = $result.Output | Where-Object { $_ -match 'Rollback record:' } | Select-Object -Last 1
if (-not $recordLine) {
    throw 'Installer did not report its rollback record.'
}
$record = ([string]$recordLine -replace '^.*Rollback record:\s*', '').Trim()
$recordData = Get-Content -LiteralPath $record -Raw | ConvertFrom-Json
if ($recordData.formatVersion -ne 2 -or $recordData.productVersion -cne $syntheticProductVersion -or
    $recordData.helperVersion -cne $helperVersion -or
    $recordData.PSObject.Properties.Name -contains 'previewVersion') {
    throw 'The v6 install transaction does not preserve distinct product and helper versions.'
}
if (-not (Test-Path -LiteralPath (Join-Path $target 'Codex Mobile Bridge.exe'))) {
    throw 'Preview executable is missing from the isolated installation.'
}
$installedHelperFiles = @(Get-ChildItem -LiteralPath $target -File -Recurse | Where-Object Name -Match 'bridge-(?:gatewayd|remote)')
if ($installedHelperFiles.Count -ne 2 -or
    -not (Test-Path -LiteralPath (Join-Path $target $helperRelativePath) -PathType Leaf) -or
    -not (Test-Path -LiteralPath (Join-Path $target $helperManifestRelativePath) -PathType Leaf)) {
    throw 'The installed Tauri package omitted or duplicated its pinned remote helper payload.'
}
$installedHelperManifest = Get-Content -LiteralPath (Join-Path $target $helperManifestRelativePath) -Raw | ConvertFrom-Json
if ($installedHelperManifest.sha256 -cne (Get-Sha256Hex (Join-Path $target $helperRelativePath)) -or
    $installedHelperManifest.version -cne $previewManifest.helperVersion) {
    throw 'The installed remote helper does not match its manifest.'
}
if (Test-Path -LiteralPath (Join-Path $target 'preview-manifest.json')) {
    throw 'Unexpected package manifest copied into the installation directory.'
}
foreach ($name in @('legacy.txt', 'uninstaller.exe', 'resources\payload.dat')) {
    if (-not (Test-Path -LiteralPath (Join-Path (Split-Path $record) "previous-installation\$name"))) {
        throw "Backup omitted $name."
    }
}

$rollbackResult = Invoke-CapturedPowerShell $installer @('-Action', 'Rollback', '-Record', $record, '-InstallDirectory', $target, '-TransactionDirectory', $transactionRoot)
if ($rollbackResult.ExitCode -ne 0) {
    $rollbackResult.Output | Write-Output
    throw 'Isolated rollback test failed.'
}
foreach ($expected in @(
    @('legacy.txt', 'old installation'),
    @('uninstaller.exe', 'preserved old uninstall payload'),
    @('resources\payload.dat', 'legacy resource')
)) {
    if ([IO.File]::ReadAllText((Join-Path $target $expected[0])) -cne $expected[1]) {
        throw "Rollback content mismatch: $($expected[0])"
    }
}
if ((Get-Content -LiteralPath $record -Raw | ConvertFrom-Json).state -cne 'rolledBack') {
    throw 'The rollback record did not reach the rolledBack state.'
}
if (Test-Path -LiteralPath (Join-Path $target $helperRelativePath) -PathType Leaf) {
    throw 'Rollback left the remote helper in the restored legacy installation.'
}
if (-not (Test-Path -LiteralPath (Join-Path $target 'empty.dat') -PathType Leaf) -or
    (Get-Item -LiteralPath (Join-Path $target 'empty.dat')).Length -ne 0) {
    throw 'Rollback did not preserve an empty previous-installation file.'
}

$initialJournalRoot = Join-Path $fixture 'transactions-initial-journal'
$journalCrash = Invoke-CapturedPowerShell $installer @(
    '-Action', 'Install', '-PackageDirectory', $package, '-InstallDirectory', $target,
    '-TransactionDirectory', $initialJournalRoot
) 'install-after-record-publish'
if ($journalCrash.ExitCode -ne 91) {
    $journalCrash.Output | Write-Output
    throw 'The initial journal publication crash injection did not run.'
}
$journalRecord = Get-OnlyTransactionRecord $initialJournalRoot
$journalRecovery = Invoke-InstallRecovery $initialJournalRoot $journalRecord
if ($journalRecovery.ExitCode -ne 0 -or
    (Get-Content -LiteralPath $journalRecord -Raw | ConvertFrom-Json).state -cne 'aborted' -or
    [IO.File]::ReadAllText((Join-Path $target 'legacy.txt')) -cne 'old installation') {
    $journalRecovery.Output | Write-Output
    throw 'Recovery did not safely abort a transaction interrupted after initial journal publication.'
}
$journalStage = Join-Path (Split-Path $target -Parent) ('.cmb-rust-preview-' + (Get-Content -LiteralPath $journalRecord -Raw | ConvertFrom-Json).transactionId)
if (Test-Path -LiteralPath $journalStage) {
    throw 'Recovery left the unbuilt initial install stage behind.'
}

$lockRoot = Join-Path $fixture 'transactions-lock-test'
$null = New-Item -ItemType Directory -Path $lockRoot -Force
$lockStream = [IO.FileStream]::new((Join-Path $lockRoot '.transaction.lock'), [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
try {
    $lockedInstall = Invoke-CapturedPowerShell $installer @(
        '-Action', 'Install', '-PackageDirectory', $package, '-InstallDirectory', $target,
        '-TransactionDirectory', $lockRoot
    )
} finally {
    $lockStream.Dispose()
}
if ($lockedInstall.ExitCode -eq 0 -or [IO.File]::ReadAllText((Join-Path $target 'legacy.txt')) -cne 'old installation') {
    throw 'A concurrent preview transaction was not rejected before file changes.'
}

$legacyPreviewVariants = @(
    [pscustomobject]@{
        name = 'legacy-four-file'
        files = @('Codex Mobile Bridge.exe', 'LICENSE', 'NOTICE', 'README.md')
    },
    [pscustomobject]@{
        name = 'legacy-six-file'
        files = @(
            'Codex Mobile Bridge.exe', 'LICENSE', 'NOTICE', 'README.md',
            'resources/remote/bridge-remote-linux-x64/bridge-remote',
            'resources/remote/bridge-remote-linux-x64/bridge-remote.manifest.json'
        )
    }
)
foreach ($variant in $legacyPreviewVariants) {
    $legacyTarget = Join-Path $fixture "$($variant.name)\Codex Mobile Bridge"
    $legacyRoot = Join-Path $fixture ("transactions-$($variant.name)")
    $legacyId = if ($variant.name -eq 'legacy-four-file') { '20261218-000001-001' } else { '20261218-000002-002' }
    $legacyTransaction = Join-Path $legacyRoot $legacyId
    $legacyBackup = Join-Path $legacyTransaction 'previous-installation'
    $legacyRecord = Join-Path $legacyTransaction 'record.json'
    $null = New-Item -ItemType Directory -Path $legacyTarget -Force
    $null = New-Item -ItemType Directory -Path $legacyBackup -Force
    foreach ($relative in $variant.files) {
        $destination = Join-Path $legacyTarget $relative.Replace('/', '\')
        $destinationDirectory = Split-Path $destination -Parent
        $null = New-Item -ItemType Directory -Path $destinationDirectory -Force
        if ($relative -eq 'resources/remote/bridge-remote-linux-x64/bridge-remote' -or
            $relative -eq 'resources/remote/bridge-remote-linux-x64/bridge-remote.manifest.json') {
            continue
        } elseif ($relative -eq 'Codex Mobile Bridge.exe') {
            [IO.File]::WriteAllBytes($destination, [byte[]](0x4D, 0x5A, 0x00, 0x01))
        } else {
            [IO.File]::WriteAllText($destination, $relative)
        }
    }
    if ($variant.name -eq 'legacy-six-file') {
        New-LegacyRemoteHelperFixture $legacyTarget $helperVersion
    }
    [IO.File]::WriteAllText((Join-Path $legacyBackup 'old-installation.txt'), 'preserved legacy installation')
    $legacyRecordData = [ordered]@{
        formatVersion = 1
        transactionId = $legacyId
        state = 'installed'
        createdAt = [DateTime]::UtcNow.ToString('o')
        installDirectory = $legacyTarget
        packageDirectory = $package
        previewVersion = $helperVersion
        previewFiles = @(Get-TestFileManifest $legacyTarget $variant.files)
        previousInstallationExisted = $true
        previousInstallationDirectory = $legacyBackup
        previousFiles = @(Get-TestFileManifest $legacyBackup @('old-installation.txt'))
    }
    $null = New-Item -ItemType Directory -Path $legacyTransaction -Force
    [IO.File]::WriteAllText($legacyRecord, (($legacyRecordData | ConvertTo-Json -Depth 8) + "`n"), [Text.UTF8Encoding]::new($false))
    $legacyRollback = Invoke-CapturedPowerShell $installer @(
        '-Action', 'Rollback', '-Record', $legacyRecord, '-InstallDirectory', $legacyTarget,
        '-TransactionDirectory', $legacyRoot
    )
    if ($legacyRollback.ExitCode -ne 0 -or
        [IO.File]::ReadAllText((Join-Path $legacyTarget 'old-installation.txt')) -cne 'preserved legacy installation') {
        $legacyRollback.Output | Write-Output
        throw "Rollback compatibility failed for the $($variant.name) transaction format."
    }
}

$firstInstallTarget = Join-Path $fixture 'first-install\Codex Mobile Bridge'
$firstInstallRoot = Join-Path $fixture 'transactions-first-install'
$firstInstallCrash = Invoke-CapturedPowerShell $installer @(
    '-Action', 'Install', '-PackageDirectory', $package, '-InstallDirectory', $firstInstallTarget,
    '-TransactionDirectory', $firstInstallRoot
) 'install-after-preview-move'
if ($firstInstallCrash.ExitCode -ne 91) {
    $firstInstallCrash.Output | Write-Output
    throw 'First-install crash injection did not run.'
}
$firstInstallRecord = Get-OnlyTransactionRecord $firstInstallRoot
$firstInstallRecovery = Invoke-InstallRecovery $firstInstallRoot $firstInstallRecord $firstInstallTarget
if ($firstInstallRecovery.ExitCode -ne 0 -or
    (Get-Content -LiteralPath $firstInstallRecord -Raw | ConvertFrom-Json).state -cne 'installed') {
    $firstInstallRecovery.Output | Write-Output
    throw 'Recovery failed for a first-time install with no previous installation.'
}
$firstRollback = Invoke-CapturedPowerShell $installer @(
    '-Action', 'Rollback', '-Record', $firstInstallRecord, '-InstallDirectory', $firstInstallTarget,
    '-TransactionDirectory', $firstInstallRoot
) 'rollback-after-preview-move'
if ($firstRollback.ExitCode -ne 91) {
    $firstRollback.Output | Write-Output
    throw 'First-install rollback crash injection did not run.'
}
$firstRollbackRecovery = Invoke-InstallRecovery $firstInstallRoot $firstInstallRecord $firstInstallTarget
if ($firstRollbackRecovery.ExitCode -ne 0 -or
    (Get-Content -LiteralPath $firstInstallRecord -Raw | ConvertFrom-Json).state -cne 'rolledBack' -or
    (Test-Path -LiteralPath $firstInstallTarget)) {
    $firstRollbackRecovery.Output | Write-Output
    throw 'Recovery failed for rollback after a first-time install.'
}

foreach ($crashPoint in @('install-after-previous-move', 'install-after-preview-move')) {
    $crashRoot = Join-Path $fixture ('transactions-' + $crashPoint)
    $crashResult = Invoke-CapturedPowerShell $installer @(
        '-Action', 'Install', '-PackageDirectory', $package, '-InstallDirectory', $target,
        '-TransactionDirectory', $crashRoot
    ) $crashPoint
    if ($crashResult.ExitCode -ne 91) {
        $crashResult.Output | Write-Output
        throw "Install crash injection did not stop at $crashPoint."
    }
    $crashRecord = Get-OnlyTransactionRecord $crashRoot
    $blockedInstall = Invoke-CapturedPowerShell $installer @(
        '-Action', 'Install', '-PackageDirectory', $package, '-InstallDirectory', $target,
        '-TransactionDirectory', $crashRoot
    )
    if ($blockedInstall.ExitCode -eq 0) {
        throw 'A new install bypassed an unfinished transaction.'
    }
    $recoverResult = Invoke-InstallRecovery $crashRoot $crashRecord
    if ($recoverResult.ExitCode -ne 0 -or (Get-Content -LiteralPath $crashRecord -Raw | ConvertFrom-Json).state -cne 'installed') {
        $recoverResult.Output | Write-Output
        throw "Install recovery failed after $crashPoint."
    }
    $repeatRecover = Invoke-InstallRecovery $crashRoot $crashRecord
    if ($repeatRecover.ExitCode -ne 0) {
        $repeatRecover.Output | Write-Output
        throw 'Install recovery was not idempotent.'
    }
}

$rollbackRecord = Get-OnlyTransactionRecord (Join-Path $fixture 'transactions-install-after-preview-move')
$rollbackCrashRoot = Join-Path $fixture 'transactions-rollback-after-preview-move'
$rollbackCrash = Invoke-CapturedPowerShell $installer @(
    '-Action', 'Rollback', '-Record', $rollbackRecord, '-InstallDirectory', $target,
    '-TransactionDirectory', (Split-Path $rollbackRecord -Parent | Split-Path -Parent)
) 'rollback-after-preview-move'
if ($rollbackCrash.ExitCode -ne 91) {
    $rollbackCrash.Output | Write-Output
    throw 'Rollback crash injection did not stop after moving the preview.'
}
$rollbackRecordData = Get-Content -LiteralPath $rollbackRecord -Raw | ConvertFrom-Json
if ($rollbackRecordData.state -cne 'rollback-started') {
    throw 'Rollback did not durably record its pending state before moving files.'
}
$rollbackRecovery = Invoke-InstallRecovery (Split-Path $rollbackRecord -Parent | Split-Path -Parent) $rollbackRecord
if ($rollbackRecovery.ExitCode -ne 0 -or (Get-Content -LiteralPath $rollbackRecord -Raw | ConvertFrom-Json).state -cne 'rolledBack') {
    $rollbackRecovery.Output | Write-Output
    throw 'Rollback recovery failed after moving the preview.'
}
$rollbackRepeatRecovery = Invoke-InstallRecovery (Split-Path $rollbackRecord -Parent | Split-Path -Parent) $rollbackRecord
if ($rollbackRepeatRecovery.ExitCode -ne 0) {
    $rollbackRepeatRecovery.Output | Write-Output
    throw 'Rollback recovery was not idempotent.'
}

$restoreCrashRoot = Join-Path $fixture 'transactions-rollback-after-previous-restore'
$restoreInstall = Invoke-CapturedPowerShell $installer @(
    '-Action', 'Install', '-PackageDirectory', $package, '-InstallDirectory', $target,
    '-TransactionDirectory', $restoreCrashRoot
)
if ($restoreInstall.ExitCode -ne 0) {
    $restoreInstall.Output | Write-Output
    throw 'Could not prepare the previous-restore rollback test.'
}
$restoreRecord = Get-OnlyTransactionRecord $restoreCrashRoot
$restoreCrash = Invoke-CapturedPowerShell $installer @(
    '-Action', 'Rollback', '-Record', $restoreRecord, '-InstallDirectory', $target,
    '-TransactionDirectory', $restoreCrashRoot
) 'rollback-after-previous-restore'
if ($restoreCrash.ExitCode -ne 91) {
    $restoreCrash.Output | Write-Output
    throw 'Rollback crash injection did not stop after restoring the previous installation.'
}
$restoreRecovery = Invoke-InstallRecovery $restoreCrashRoot $restoreRecord
if ($restoreRecovery.ExitCode -ne 0 -or (Get-Content -LiteralPath $restoreRecord -Raw | ConvertFrom-Json).state -cne 'rolledBack') {
    $restoreRecovery.Output | Write-Output
    throw 'Rollback recovery failed after restoring the previous installation.'
}
$restoredFiles = (Get-Content -LiteralPath $restoreRecord -Raw | ConvertFrom-Json).previousFiles
foreach ($file in $restoredFiles) {
    $restoredPath = Join-Path $target ([string]$file.path).Replace('/', '\')
    if (-not (Test-Path -LiteralPath $restoredPath -PathType Leaf) -or
        (Get-Sha256Hex $restoredPath) -cne [string]$file.sha256) {
        throw "Recovery did not restore the recorded previous file: $($file.path)"
    }
}
$passed = $true
Write-Output 'Isolated install, crash recovery, idempotency and rollback passed.'

if ($passed) {
    $fixturePath = (Resolve-Path -LiteralPath $fixture).ProviderPath
    $tmpPrefix = [IO.Path]::GetFullPath((Join-Path $repo '.tmp')).TrimEnd('\') + '\'
    if (-not $fixturePath.StartsWith($tmpPrefix, [StringComparison]::OrdinalIgnoreCase)) {
        throw "Refusing cleanup outside .tmp: $fixturePath"
    }
    $transactionPath = (Resolve-Path -LiteralPath $transactionRoot).ProviderPath
    $transactionPrefix = $fixturePath.TrimEnd('\') + '\'
    if (-not $transactionPath.StartsWith($transactionPrefix, [StringComparison]::OrdinalIgnoreCase)) {
        throw "Refusing cleanup outside the preview transaction directory: $transactionPath"
    }
    Remove-Item -LiteralPath $fixturePath -Recurse -Force
}
