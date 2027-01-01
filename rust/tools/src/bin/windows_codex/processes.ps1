# Return only attested process identities. Never include a command line in the result.
$identity = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$session = [Diagnostics.Process]::GetCurrentProcess().SessionId
if (!$session) { throw 'Non-interactive session' }
$leaf = [IO.Path]::GetFileName($params.application)
if ($leaf -notin 'Codex.exe','ChatGPT.exe') { throw 'Invalid desktop name' }
$filter = "Name='$leaf'"
foreach ($id in $params.pids) { $filter += ' OR ProcessId=' + [uint32]$id }
$rows = @(Get-CimInstance Win32_Process -Filter $filter)
$matchesApp = @($rows | Where-Object { $_.ExecutablePath -eq $params.application })
if ($matchesApp.Count) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class AcceptanceArguments {
    [DllImport("shell32.dll", CharSet=CharSet.Unicode)]
    static extern IntPtr CommandLineToArgvW(string command, out int count);
    [DllImport("kernel32.dll")] static extern IntPtr LocalFree(IntPtr memory);
    public static string[] Read(string command) {
        int count;
        IntPtr argv=CommandLineToArgvW(command,out count);
        if(argv==IntPtr.Zero)throw new ArgumentException();
        try {
            string[] result=new string[count];
            for(int i=0;i<count;i++)result[i]=Marshal.PtrToStringUni(Marshal.ReadIntPtr(argv,i*IntPtr.Size));
            return result;
        } finally { LocalFree(argv); }
    }
}
'@
}
$members = @(foreach ($row in $rows) {
    if (!$row.ExecutablePath) { throw 'Image identity unavailable' }
    $isApp = $row.ExecutablePath -eq $params.application
    if (!$isApp -and $row.ProcessId -notin $params.pids) { continue }
    $proc = Get-Process -Id $row.ProcessId
    if ($proc.SessionId -ne $session -or $proc.Path -ne $row.ExecutablePath -or
        (Invoke-CimMethod -InputObject $row -MethodName GetOwnerSid).Sid -ne $identity) {
        throw 'Process owner mismatch'
    }
    $main = $false
    if ($isApp) {
        if (!$row.CommandLine) { throw 'Unclassified application process' }
        $arguments = [AcceptanceArguments]::Read($row.CommandLine)
        if ($arguments[0] -ne $params.application) { throw 'Unrecognized application image' }
        $kinds = @(for ($i=1; $i -lt $arguments.Count; $i++) {
            if ($arguments[$i] -ceq '--type') { [string]$arguments[$i+1] }
            elseif ($arguments[$i].StartsWith('--type=')) { $arguments[$i].Substring(7) }
        })
        if ($kinds.Count -gt 1 -or ($kinds.Count -eq 1 -and $kinds[0] -cnotin
            'renderer','gpu-process','utility','zygote','broker','crashpad-handler','ppapi','ppapi-broker')) {
            throw 'Unknown application role'
        }
        $main = $kinds.Count -eq 0
    }
    $created = $proc.StartTime.ToFileTimeUtc()
    if ($proc.HasExited -or [Math]::Abs($created - $row.CreationDate.ToFileTimeUtc()) -ge 10) { throw 'Unstable process' }
    @{pid=$row.ProcessId; created=$created; session=$session; image=$proc.Path.ToLowerInvariant(); parent=$row.ParentProcessId; main=$main; app=$isApp}
})
ConvertTo-Json -InputObject $members -Compress
