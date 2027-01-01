$ErrorActionPreference = 'Stop'
# This observer is only used with the private, hash-checked App copy.
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
$expected = ConvertFrom-Json $env:CMB_TEST_OWNER
$process = Get-Process -Id $expected.pid
function Assert-Owner {
    $process.Refresh()
    if ($process.HasExited -or $process.StartTime.ToFileTimeUtc() -ne $expected.creationTime100ns -or
        $process.Path -ne $expected.imagePath.Replace('\\?\','') -or
        $process.SessionId -ne [Diagnostics.Process]::GetCurrentProcess().SessionId -or
        $process.MainWindowHandle -ne $window) { throw 'Isolated official App owner changed' }
}
$state = @{ continued = $false; skipped = $false; confirmed = $false }
$until = [DateTime]::UtcNow.AddSeconds(60)
while ([DateTime]::UtcNow -lt $until) {
    Start-Sleep -Milliseconds 300
    $process.Refresh()
    $window = $process.MainWindowHandle
    Assert-Owner
    if ($window -eq [IntPtr]::Zero) { continue }
    $root = [Windows.Automation.AutomationElement]::FromHandle($window)
    if ($root.Current.ProcessId -ne $expected.pid -or $root.Current.ClassName -cne 'Chrome_WidgetWin_1') {
        throw 'Isolated App window mismatch'
    }
    $items = $root.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition)
    $visible = @($items | Where-Object { $_.Current.ProcessId -eq $expected.pid -and !$_.Current.IsOffscreen })
    $menus = @($visible | Where-Object { $_.Current.AutomationId -ceq 'application-menu-trigger-file-menu' })
    if ($menus.Count -eq 1 -and $menus[0].Current.IsEnabled) {
        Assert-Owner
        exit 0
    }
    if ($menus.Count) { continue }
    switch (Invoke-CodexWelcomeStep $visible $state) {
        'Skip role' { $state.continued = $true }
        'Skip' { $state.skipped = $true }
        'Go to ChatGPT' { $state.confirmed = $true }
    }
}
throw ("Isolated App File menu unavailable. Elements={0}, role={1}, skip={2}, confirmed={3}" -f
    $visible.Count, $state.continued, $state.skipped, $state.confirmed)
