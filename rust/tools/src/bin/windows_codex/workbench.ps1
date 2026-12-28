Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
$target = [int]$params.pid
function Assert-Owner {
    $proc = Get-Process -Id $target
    if ($proc.StartTime.ToFileTimeUtc() -ne $params.created -or $proc.Path -ne $params.application -or
        $proc.SessionId -ne [Diagnostics.Process]::GetCurrentProcess().SessionId) { throw 'Window owner changed' }
}
Assert-Owner
$type = [Reflection.Assembly]::LoadFrom($params.helper).GetType('CodexQuit')
$flags = [Reflection.BindingFlags]'NonPublic,Static'
$windows = $type.GetMethod('Windows',$flags).Invoke($null,@($target))
$selected = @($windows | Where-Object { $_.Visible -and $type.GetMethod('MainWindow',$flags).Invoke($null,@($_)) })
if ($selected.Count -ne 1) { '[]'; return }
$root = [Windows.Automation.AutomationElement]::FromHandle($selected[0].Handle)
$items = $root.FindAll([Windows.Automation.TreeScope]::Descendants,[Windows.Automation.Condition]::TrueCondition)
$visible = @($items | Where-Object { $_.Current.ProcessId -eq $target -and !$_.Current.IsOffscreen })
$menus = @($visible | Where-Object { $_.Current.AutomationId -eq 'application-menu-trigger-file-menu' } | ForEach-Object {
    $entry = @{id=$_.Current.AutomationId; type=$_.Current.ControlType.ProgrammaticName; enabled=$_.Current.IsEnabled;
        offscreen=$_.Current.IsOffscreen; pidMatches=$_.Current.ProcessId -eq $target;
        patterns=@($_.GetSupportedPatterns() | ForEach-Object { $_.ProgrammaticName })}
    $pattern = $null
    if ($_.TryGetCurrentPattern([Windows.Automation.ExpandCollapsePattern]::Pattern,[ref]$pattern)) {
        $entry.expandState = $pattern.Current.ExpandCollapseState.ToString()
    }
    $entry
})
$row = @{visible=$true; selected=$true; menus=$menus}
if (!$menus.Count -and $params.onboarding) {
    $buttons = @($visible | Where-Object { $_.Current.ControlType -eq [Windows.Automation.ControlType]::Button -and $_.Current.IsEnabled })
    $names = @($buttons | ForEach-Object { $_.Current.Name })
    $texts = @($visible | Where-Object { $_.Current.ControlType -eq [Windows.Automation.ControlType]::Text } | ForEach-Object { $_.Current.Name })
    $button = $null
    if (!$params.continued -and $names -contains 'About personalized suggestions') {
        $roles = @($visible | Where-Object { $_.Current.ControlType -eq [Windows.Automation.ControlType]::RadioButton -and $_.Current.IsEnabled })
        $choice = $null
        if ($roles.Count -and $roles[0].TryGetCurrentPattern([Windows.Automation.SelectionItemPattern]::Pattern,[ref]$choice) -and !$choice.Current.IsSelected) {
            Assert-Owner
            $choice.Select()
        }
        $button = 'Continue'
    } elseif (!$params.skipped -and $names -contains 'Leave a note on my Desktop' -and $names -contains 'Turn this spreadsheet into a chart') {
        $button = 'Skip'
    } elseif ($params.skipped -and !$params.confirmed -and $texts -contains 'Skip setup?' -and
        $texts -contains ("You"+[char]0x2019+"ll go straight to ChatGPT") -and $names -contains 'Keep setting up') {
        $button = 'Go to ChatGPT'
    }
    if ($button) {
        $next = @($buttons | Where-Object { $_.Current.Name -ceq $button })
        $invoke = $null
        if ($next.Count -eq 1 -and $next[0].TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern,[ref]$invoke)) {
            Assert-Owner
            $invoke.Invoke()
            $row.advanced = $button
        }
    }
}
Assert-Owner
ConvertTo-Json -InputObject @($row) -Depth 6 -Compress
