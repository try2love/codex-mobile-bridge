# Acceptance only. The caller supplies the verified, visible window elements and
# rechecks the original process generation in Assert-Owner before every action.
function Invoke-CodexWelcomeStep($visible, $state) {
    $buttons = @($visible | Where-Object { $_.Current.ControlType -eq [Windows.Automation.ControlType]::Button -and $_.Current.IsEnabled })
    $names = @($buttons | ForEach-Object { $_.Current.Name })
    $texts = @($visible | Where-Object { $_.Current.ControlType -eq [Windows.Automation.ControlType]::Text } | ForEach-Object { $_.Current.Name })
    if (!$state.continued -and $texts -ccontains 'What type of work do you do?' -and $names -ccontains 'About personalized suggestions') {
        $step = 'Skip role'
        $button = 'Skip'
    } elseif (!$state.skipped -and $names -ccontains 'Leave a note on my Desktop' -and $names -ccontains 'Turn this spreadsheet into a chart') {
        $step = $button = 'Skip'
    } elseif (($state.continued -or $state.skipped) -and !$state.confirmed -and $texts -ccontains 'Skip setup?' -and
        $texts -ccontains ("You"+[char]0x2019+"ll go straight to ChatGPT") -and $names -ccontains 'Keep setting up') {
        $step = $button = 'Go to ChatGPT'
    } else {
        return
    }
    $next = @($buttons | Where-Object { $_.Current.Name -ceq $button })
    $invoke = $null
    if ($next.Count -eq 1 -and $next[0].TryGetCurrentPattern([Windows.Automation.InvokePattern]::Pattern,[ref]$invoke)) {
        Assert-Owner
        $invoke.Invoke()
        return $step
    }
}
