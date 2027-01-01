[CmdletBinding()]
param([string]$Distribution = 'Debian')

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$sourceRoot = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
Push-Location -LiteralPath $sourceRoot
try {
    $savedPreference = $ErrorActionPreference
    try {
        $ErrorActionPreference = 'Continue'
        $build = @(& cargo test --locked -p bridge-transport --lib --no-run --message-format=json 2>&1)
        $buildExit = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $savedPreference
    }
    if ($buildExit -ne 0) {
        $build | ForEach-Object {
            $line = [string]$_
            if ($line.StartsWith('{')) {
                $diagnostic = $line | ConvertFrom-Json
                if ($diagnostic.reason -eq 'compiler-message') { Write-Host $diagnostic.message.rendered }
            } else { Write-Host $line }
        }
        throw 'Windows transport test build failed.'
    }
    $executables = @($build | ForEach-Object {
        $line = [string]$_
        if ($line.StartsWith('{')) {
            $artifact = $line | ConvertFrom-Json
            if ($artifact.reason -eq 'compiler-artifact' -and $artifact.profile.test -and
                $artifact.target.name -eq 'bridge_transport' -and $artifact.executable) {
                $artifact.executable
            }
        }
    })
    if ($executables.Count -ne 1 -or -not (Test-Path -LiteralPath $executables[0] -PathType Leaf)) {
        throw 'Expected exactly one Windows transport test executable.'
    }
    $linuxRoot = (& wsl.exe --distribution $Distribution --exec wslpath -a $sourceRoot)
    if ($LASTEXITCODE -ne 0) { throw 'Cannot map the source tree to WSL.' }
    $linuxTest = (& wsl.exe --distribution $Distribution --exec wslpath -a $executables[0])
    if ($LASTEXITCODE -ne 0) { throw 'Cannot map the Windows test executable to WSL.' }
    $linuxArguments = @('--distribution', $Distribution, '--exec', 'env',
        "CMB_TERMINAL_SSH_WINDOWS_TEST=$($linuxTest.Trim())", 'bash',
        "$($linuxRoot.Trim())/scripts/cargo-linux.sh", 'test', '--locked',
        '-p', 'bridge-remote', '--test', 'terminal',
        'ssh::terminal_real_ssh_loopback_preserves_receipts_and_cleans_up',
        '--', '--ignored', '--exact', '--nocapture')
    & wsl.exe @linuxArguments
    if ($LASTEXITCODE -ne 0) { throw 'Native Windows OpenSSH terminal acceptance failed.' }
} finally {
    Pop-Location
}
