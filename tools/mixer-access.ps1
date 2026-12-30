# Local test with two explicitly selected loopbacks. No playback, recording or test signals.
# Requires the English desktop client. UIA chooses the buttons. Only the test PID
# receives synthetic window messages and each edit is checked through engine IPC.
[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidateNotNullOrEmpty()][string[]]$Loopback,
    [Parameter(Mandatory)][ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$Run
)
$ErrorActionPreference = 'Stop'
if ($Loopback.Count -ne 2 -or $Loopback[0] -eq $Loopback[1] -or
    ($Loopback | Where-Object { !$_.Trim() -or $_.Contains('"') -or $_.StartsWith('-') })){
    throw 'Choose two distinct render endpoint IDs'
}
$root=(Resolve-Path "$PSScriptRoot/..").Path
$engine="$root/target/release/rustmixer-engine.exe"
$ui="$root/target/release/slint-lab.exe"
$folder="$root/measurements/$Run"
if (Test-Path -LiteralPath $folder){throw 'Use a fresh case name'}
[void][IO.Directory]::CreateDirectory($folder)
if($env:OS -ne 'Windows_NT'){ throw 'Run on Windows in a desktop session' }
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
# Deliver synthetic input to the window we started. No global cursor or SendKeys.
if(!('RustMixerWindowProbe' -as [type])){
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class RustMixerWindowProbe {
    [StructLayout(LayoutKind.Sequential)] public struct Point { public int x, y; }
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr handle, out uint pid);
    [DllImport("user32.dll")] static extern bool ScreenToClient(IntPtr handle, ref Point pt);
    [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr handle, uint message, UIntPtr key, IntPtr data);
    static void Send(IntPtr window, uint pid, uint msg, uint key, int data) {
        uint actual;
        if (window == IntPtr.Zero || GetWindowThreadProcessId(window, out actual) == 0 || actual != pid)
            throw new InvalidOperationException("Test window closed or PID changed");
        if (!PostMessageW(window,msg,(UIntPtr)key,(IntPtr)data))
            throw new InvalidOperationException("Window event failed");
    }
    public static void Space(IntPtr window, uint pid) {
        Send(window,pid,0x100,0x20,0x390001);
        Send(window,pid,0x101,0x20,unchecked((int)0xC0390001));
    }
    public static void Click(IntPtr window,uint pid,int x,int y) {
        Point p = new Point{x=x,y=y};
        if(!ScreenToClient(window,ref p) || p.x<0 || p.y<0 || p.x>=32768 || p.y>=32768)
            throw new InvalidOperationException("Invalid client position");
        int pt=p.x|(p.y<<16);
        Send(window,pid,0x200,0,pt);
        Send(window,pid,0x201,1,pt);
        Send(window,pid,0x202,0,pt);
    }
}
'@
}
$scope=[Windows.Automation.TreeScope]::Descendants
$buttonRole=[Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ControlTypeProperty,[Windows.Automation.ControlType]::Button)

function Find-Button([string]$name) {
    foreach ($button in $node.FindAll($scope,$buttonRole)) {
        if ($button.Current.Name -ceq $name -and $button.Current.ProcessId -eq $client.Id) {
            return $button
        }
    }
    return $null
}

function Wait-Button([string]$name,[bool]$enabled=$true) {
    $timer=[Diagnostics.Stopwatch]::StartNew()
    while ($timer.ElapsedMilliseconds -lt 2400) {
        $found=Find-Button $name
        if ($found -and $found.Current.IsEnabled -eq $enabled) {return $found}
        Start-Sleep -Milliseconds 80
    }
    throw "Expected $name enabled=$enabled"
}

function Activate([string]$name, [ValidateSet('invoke','toggle','space','pointer')][string]$kind) {
    $button=Wait-Button $name
    if($button.Current.ProcessId -ne $client.Id){throw 'Unexpected owner'}
    $handle=$client.MainWindowHandle
    switch($kind){
        'invoke' {$button.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()}
        'toggle' {$button.GetCurrentPattern([Windows.Automation.TogglePattern]::Pattern).Toggle()}
        'space' {
            $button.SetFocus()
            Start-Sleep -Milliseconds 120
            if(!$button.Current.HasKeyboardFocus){throw "Missing focus on $name"}
            [RustMixerWindowProbe]::Space($handle,$client.Id)
        }
        'pointer' {
            $rect=$button.Current.BoundingRectangle
            if($rect.Width -le 2 -or $rect.Height -le 2){throw 'Missing button geometry'}
            [RustMixerWindowProbe]::Click($handle,$client.Id,[int]($rect.Left+$rect.Width/2),[int]($rect.Top+$rect.Height/2))
        }
        default {throw 'Unknown action'}
    }
    Start-Sleep -Milliseconds 240
    "action=$kind button=$name"
}

function Check-View([string]$label) {
    $match=[Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::NameProperty,$label)
    $text=$node.FindFirst($scope,$match)
    if(!$text -or $text.Current.ProcessId -ne $client.Id){throw "View heading missing: $label"}
}

function Check-Row([int]$id,[int]$count,[int]$version) {
    $clock=[Diagnostics.Stopwatch]::StartNew()
    do {
        $data=& $engine --bus $id mixer $server.Id
        if($LASTEXITCODE -or $data -notmatch 'xruns=0 discontinuities=0 revision=(\d+) applied=(\d+) '){
            throw 'Missing bus, dropped frames or invalid report'
        }
        if([int]$Matches[1] -gt $version){throw "Unexpected edit after $version"}
        if([int]$Matches[1] -eq $version -and [int]$Matches[2] -eq $version -and
           $data.Contains(" bus=$id buses=$count ")){return $data}
        Start-Sleep -Milliseconds 40
    } while($clock.ElapsedMilliseconds -lt 2400)
    throw "Missing applied revision $version on bus $id"
}

$arguments=@('--seconds',42,'--analyze','--aux','--aux')
foreach($endpoint in $Loopback){$arguments+=@('--loopback',('"'+$endpoint+'"'),'500')}
$client=$null
$server=Start-Process $engine -ArgumentList $arguments -NoNewWindow -PassThru -RedirectStandardOutput "$folder/engine.txt"
try {
    Start-Sleep -Milliseconds 750
    $trace="$folder/trace.log"
    $client=Start-Process $ui -PassThru -NoNewWindow -ArgumentList @('--engine',$server.Id,'--seconds=25','--trace-ipc') -RedirectStandardOutput $trace
    $clock=[Diagnostics.Stopwatch]::StartNew()
    do {
        Start-Sleep -Milliseconds 120
        $client.Refresh()
    } while(!$client.HasExited -and !$client.MainWindowHandle -and $clock.ElapsedMilliseconds -lt 4000)
    if($client.HasExited -or !$client.MainWindowHandle){throw 'Missing mixer window'}
    $node=[Windows.Automation.AutomationElement]::FromHandle($client.MainWindowHandle)
    if($node.Current.ProcessId -ne $client.Id){throw 'Unexpected process'}
    $null=Wait-Button 'Add muted bus'
    $null=Wait-Button 'Previous bus' $false
    Check-View 'Input strips'
    $null=Check-Row 0 3 0
    Activate 'Add muted bus' pointer
    $null=Wait-Button 'Remove Aux 3'
    $added=Check-Row 3 4 1
    if($added -notmatch 'strips=\[7e8:[0-9a-f]+, 7e8:'){throw 'New sends should start muted'}
    Activate 'Remove Aux 3' space
    $null=Wait-Button 'Confirm removal of Aux 3'
    Activate 'Cancel removal of Aux 3' invoke
    $null=Wait-Button 'Remove Aux 3'
    $null=Check-Row 3 4 1

    # Exercise a concurrent link from the CLI while the client is armed.
    Activate 'Remove Aux 3' invoke
    $null=Wait-Button 'Confirm removal of Aux 3'
    $null=& $engine bus-send $server.Id 0 3 on
    if($LASTEXITCODE){throw 'Attach failed'}
    $null=Wait-Button 'Disconnect bus sends to remove Aux 3' $false
    $null=Check-Row 3 4 2
    $null=& $engine bus-send $server.Id 0 3 off
    if($LASTEXITCODE){throw 'Disconnect failed'}
    $null=Wait-Button 'Remove Aux 3'
    $null=Check-Row 3 4 3
    Activate 'Previous bus' pointer
    $null=Wait-Button 'Remove Aux 2'
    Activate 'Next bus' space
    Activate 'Remove Aux 3' pointer
    Activate 'Confirm removal of Aux 3' space
    $null=Wait-Button 'Next bus'
    $null=Check-Row 0 3 4

    Activate 'Matrix' pointer
    Check-View 'Routing matrix'
    Activate 'Add muted bus' space
    $null=Wait-Button 'Remove Aux 4'
    $null=Check-Row 4 4 5
    Activate 'Previous bus' space
    $null=Wait-Button 'Remove Aux 2'
    Activate 'Next bus' pointer
    Activate 'Remove Aux 4' space
    Activate 'Cancel removal of Aux 4' pointer
    Activate 'Remove Aux 4' space
    Activate 'Confirm removal of Aux 4' pointer
    $null=Wait-Button 'Previous bus' $false
    $null=Check-Row 0 3 6
    Activate 'Mixer' toggle
    Check-View 'Input strips'
    $null=Check-Row 0 3 6
    $null=Wait-Button 'Main output, Mute'
    $null=Wait-Button 'Input 1 to Main, Mute'
    $null=Wait-Button 'Input 2 to Main, Solo'
    $null=Wait-Button 'Input 1 to Main, Invert'

    # A second controller edits the selected bus and then a different bus.
    $null=& $engine bus-gain $server.Id 1 620
    if($LASTEXITCODE){throw 'Aux level failed'}
    Activate 'Next bus' pointer
    $null=Wait-Button 'Aux 1 output, Mute'
    $null=Wait-Button 'Input 2 to Aux 1, Solo'
    $null=& $engine bus-gain $server.Id 0 750
    if($LASTEXITCODE){throw 'Main level failed'}
    $null=& $engine bus-gain $server.Id 1 510
    if($LASTEXITCODE){throw 'Second Aux level failed'}
    Activate 'Aux 1 output, Mute' toggle
    $null=Wait-Button 'Aux 1 output, Unmute'
    if((Check-Row 1 3 10) -notmatch ' master=1534 '){throw 'Lost Aux level while muting'}
    Check-View '51 %'
    Activate 'Previous bus' space
    $null=Wait-Button 'Main output, Mute'
    if((Check-Row 0 3 10) -notmatch ' master=750 '){throw 'Changed the wrong output'}
    Check-View '75 %'
    Activate 'Matrix' toggle
    $null=Wait-Button 'Input 1 to Main, Left to left'
    $null=Wait-Button 'Input 2 to Main, Right to left, Post-fader' $false
    Activate 'Input 1 to Main, Left to left, Post-fader' toggle
    $null=Wait-Button 'Input 1 to Main, Left to left, Pre-fader'
    $null=Wait-Button 'Input 2 to Main, Left to left, Post-fader'
    Activate 'Input 2 to Main, Right to left' toggle
    Activate 'Input 2 to Main, Right to left, Post-fader' toggle
    Activate 'Input 2 to Main, Left to right' toggle
    Activate 'Input 2 to Main, Left to right, Post-fader' toggle
    Activate 'Input 2 to Main, Right to right, Post-fader' toggle
    $matrix=Check-Row 0 3 16
    if($matrix -notmatch 'strips=\[([0-9a-f]+):[0-9a-f]+, ([0-9a-f]+):'){
        throw 'Missing matrix words'
    }
    $first=[Convert]::ToUInt32($Matches[1],16)
    $second=[Convert]::ToUInt32($Matches[2],16)
    # The wire format XORs route bits with the default stereo diagonal.
    if(($first -shr 28) -ne 1 -or ($second -shr 28) -ne 14 -or
       (($first -shr 13) -band 15) -ne 0 -or (($second -shr 13) -band 15) -ne 6){
        throw 'Matrix direction or tap changed on the wrong input'
    }
    'Layout, bus selection and matrix controls reached revision 16'
}
finally {
    if(!$server.HasExited){$null=& $engine stop $server.Id}
    if(!$server.WaitForExit(4000)){throw 'Service did not exit'}
    if($client -and !$client.WaitForExit(28000)){throw 'Test window did not exit'}
}
if($client.ExitCode -or $server.ExitCode){throw 'Unexpected process exit'}
$stats=Get-Content "$folder/engine.txt" -Raw
if($stats -notmatch 'xruns=0 discontinuities=0 revision=16 applied=16 ' -or
    $stats -notmatch 'timeouts: 0,' -or $stats -notmatch 'gaps: 0,' -or
    $stats -notmatch 'missed: 0,' -or $stats -notmatch 'dropped: 0,' -or
    $stats -notmatch 'service_over_period: 0 \}'){throw 'Review service quality'}
$seen=@(Get-Content $trace | Where-Object {$_ -match '^engine_frames=\d+ applied=16 master=750 ipc_us=\d+$'})
if(!$seen.Count){throw 'Main view did not receive the last revision'}
"UI snapshots on Main at revision 16: $($seen.Count)"
