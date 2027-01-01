# Runs in Windows PowerShell on the disposable hosted desktop. Only copy the
# manifest's selected executable for verification. Installation uses the MSIX.
Add-Type -AssemblyName System.Net.Http,System.IO.Compression.FileSystem
Get-Command Add-AppxPackage,Get-AppxPackage,Remove-AppxPackage,Get-AuthenticodeSignature | Out-Null
if (@(Get-AppxPackage -Name OpenAI.Codex).Count -ne 0) { throw 'Existing Codex package' }
foreach ($key in 'CODEX_CLI_PATH','CODEX_HOME','CODEX_APP_SERVER_WS_URL','CODEX_APP_SERVER_FORCE_CLI') {
    if ([Environment]::GetEnvironmentVariable($key,'User') -or [Environment]::GetEnvironmentVariable($key)) {
        throw 'Existing Codex launch environment'
    }
}
$archive = Join-Path $params.work 'official.msix'
$handler = [Net.Http.HttpClientHandler]::new()
$handler.AllowAutoRedirect = $false
$client = [Net.Http.HttpClient]::new($handler)
$client.Timeout = [TimeSpan]::FromSeconds(180)
$client.DefaultRequestHeaders.UserAgent.ParseAdd('Codex-Mobile-Bridge-Release-Acceptance/2.2.3')
try {
    $response = $client.GetAsync($params.url,[Net.Http.HttpCompletionOption]::ResponseHeadersRead).GetAwaiter().GetResult()
    if ([int]$response.StatusCode -ne 200 -or ($response.Headers.GetValues('x-ms-meta-package_identity') -join '') -cne 'OpenAI.Codex') {
        throw 'Unexpected official package identity'
    }
    $version = $response.Headers.GetValues('x-ms-meta-package_version') -join ''
    $output = [IO.File]::Open($archive,'CreateNew','Write','None')
    try { $response.Content.CopyToAsync($output).GetAwaiter().GetResult() | Out-Null }
    finally { $output.Dispose() }
} finally { $client.Dispose() }
$zip = [IO.Compression.ZipFile]::OpenRead($archive)
try {
    $manifest = @($zip.Entries | Where-Object FullName -eq 'AppxManifest.xml')
    if ($manifest.Count -ne 1 -or $manifest[0].Length -gt 1MB) { throw 'Invalid MSIX manifest' }
    $xml = [Xml.XmlDocument]::new()
    $xml.XmlResolver = $null
    $inputStream = $manifest[0].Open()
    try { $xml.Load($inputStream) } finally { $inputStream.Dispose() }
    if ($xml.Package.Identity.Name -cne 'OpenAI.Codex' -or $xml.Package.Identity.ProcessorArchitecture -ne 'x64') { throw 'Invalid MSIX identity' }
    $apps = @($xml.Package.Applications.Application | Where-Object {
        $_.VisualElements -and $_.VisualElements.AppListEntry -ne 'none' -and
        [IO.Path]::GetFileName($_.Executable) -in 'Codex.exe','ChatGPT.exe'
    })
    if ($apps.Count -ne 1 -or $apps[0].Id -cnotmatch '^[A-Za-z0-9._-]+$') { throw 'Ambiguous desktop entry' }
    $relative = $apps[0].Executable.Replace('/','\')
    if ([IO.Path]::IsPathRooted($relative) -or $relative.Contains(':') -or ($relative.Split('\') | Where-Object { $_ -in '.', '..' })) {
        throw 'Invalid executable path'
    }
    $entries = @($zip.Entries | Where-Object { $_.FullName.Replace('/','\') -eq $relative })
    if ($entries.Count -ne 1 -or $entries[0].Length -gt 1GB) { throw 'Invalid GUI image' }
    $gui = Join-Path $params.work 'verified-gui.exe'
    [IO.Compression.ZipFileExtensions]::ExtractToFile($entries[0],$gui)
} finally { $zip.Dispose() }
$sig = Get-AuthenticodeSignature -LiteralPath $gui
if ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notmatch '\bOpenAI\b') { throw 'Invalid official signature' }
$expected = (Get-FileHash -LiteralPath $gui).Hash
$installed = $null
try {
    Add-AppxPackage -Path $archive
    $registered = @(Get-AppxPackage -Name OpenAI.Codex)
    if ($registered.Count -ne 1) { throw 'Official registration is not unique' }
    $installed = $registered[0]
    $application = Join-Path $installed.InstallLocation $relative
    if ((Get-FileHash -LiteralPath $application).Hash -ne $expected) { throw 'Registered GUI identity mismatch' }
    $resources = Join-Path (Split-Path $application) 'resources'
    if (!(Test-Path -LiteralPath (Join-Path $resources 'app.asar') -PathType Leaf) -and
        !(Test-Path -LiteralPath (Join-Path $resources 'app\package.json') -PathType Leaf)) { throw 'Missing GUI resources' }
    $runtime = @('codex.exe','codex-cli\bin\codex.exe' | ForEach-Object { Join-Path $resources $_ } |
        Where-Object { Test-Path -LiteralPath $_ -PathType Leaf })
    if (!$runtime.Count) { throw 'Missing official runtime' }
    @{
        package = $installed.PackageFullName
        application = $application
        runtime = $runtime[0]
        applicationId = $apps[0].Id
        version = $version
        sha256 = (Get-FileHash -LiteralPath $archive).Hash.ToLowerInvariant()
        signature = @{status = [string]$sig.Status; subject = $sig.SignerCertificate.Subject}
    } | ConvertTo-Json -Compress
} catch {
    if ($installed) { Remove-AppxPackage -Package $installed.PackageFullName }
    throw
}
