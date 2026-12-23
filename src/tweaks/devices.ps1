# Read installed devices and the small set of tasks tracked by the catalog.
# Names and desired states arrive as data, never as PowerShell expressions.
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$action = $env:DOPAMINE_ACTION
$target = $env:DOPAMINE_TARGET
$desired = $env:DOPAMINE_VALUE

function Get-Task($path) {
    $cut = $path.LastIndexOf('\')
    try {
        $folder = $scheduler.GetFolder($path.Substring(0, $cut))
        return $folder.GetTask($path.Substring($cut + 1))
    } catch [System.IO.FileNotFoundException], [System.IO.DirectoryNotFoundException] {
        return $null
    } catch {
        if ($_.Exception.HResult -in -2147024894, -2147024893) { return $null }
        throw
    }
}

function Get-Hubs {
    Get-CimInstance -Namespace root\wmi -ClassName MSPower_DeviceEnable -OperationTimeoutSec 8 |
        Where-Object { $_.InstanceName -like 'USB\ROOT*' }
}

function Report($kind, $name, $value) {
    [Console]::WriteLine($kind + [char]9 + $name + [char]9 + $value)
}

if ($action -eq 'scan') {
    $os = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
    Report 'os' 'build' $os.CurrentBuildNumber
    try {
        $system = Get-CimInstance Win32_ComputerSystem -OperationTimeoutSec 8
        Report 'os' 'memory' ([math]::Ceiling($system.TotalPhysicalMemory / 1KB))
        foreach ($gpu in Get-CimInstance Win32_VideoController -OperationTimeoutSec 8) {
            if ($gpu.PNPDeviceID -notmatch '^PCI\\VEN_(1002|10DE|8086)&') { continue }
            $vendor = $Matches[1]
            $device = Get-ItemProperty -LiteralPath ('HKLM:\SYSTEM\CurrentControlSet\Enum\' + $gpu.PNPDeviceID)
            if ($device.Driver -match '^\{4d36e968-e325-11ce-bfc1-08002be10318\}\\[0-9]{4}$') {
                Report 'gpu' $vendor $device.Driver
            }
        }
    } catch { Report 'error' 'gpu' $_.Exception.Message }

    try {
        $network = 'HKLM:\SYSTEM\CurrentControlSet\Control\Class\{4d36e972-e325-11ce-bfc1-08002be10318}'
        # Class keys can outlive removed hardware. Match present physical NICs by GUID.
        $present = @{}
        foreach ($adapter in Get-NetAdapter -Physical -ErrorAction Stop) {
            if ($adapter.InterfaceGuid) {
                $present[([guid]$adapter.InterfaceGuid).ToString('B')] = $true
            }
        }
        foreach ($key in Get-ChildItem -LiteralPath $network) {
            if ($key.PSChildName -notmatch '^[0-9]{4}$' -or -not ($key.GetValue('Characteristics') -band 4)) { continue }
            $id = [string]$key.GetValue('NetCfgInstanceId')
            if ($present.ContainsKey($id)) {
                Report 'nic' $id $key.PSChildName
            }
        }
    } catch { Report 'error' 'nic' $_.Exception.Message }

    try {
        $guard = Get-CimInstance -Namespace root\Microsoft\Windows\DeviceGuard -ClassName Win32_DeviceGuard -OperationTimeoutSec 8
        if ($guard.AvailableSecurityProperties -contains 1) {
            Report 'os' 'integrity' ([int]($guard.SecurityServicesRunning -contains 2))
        }
    } catch { Report 'error' 'integrity' $_.Exception.Message }

    try {
        foreach ($hub in Get-Hubs) {
            if ($null -ne $hub.Enable) { Report 'usb' $hub.InstanceName ([int]$hub.Enable) }
        }
    } catch { Report 'error' 'usb' $_.Exception.Message }
    try {
        $scheduler = New-Object -ComObject Schedule.Service
        $scheduler.Connect()
        foreach ($name in $target.Split('|')) {
            try {
                $task = Get-Task $name
                if ($null -ne $task) { Report 'task' $name ([int]$task.Enabled) }
            } catch { Report 'error' $name $_.Exception.Message }
        }
    } catch { Report 'error' 'task' $_.Exception.Message }
} elseif ($action -eq 'task') {
    $scheduler = New-Object -ComObject Schedule.Service
    $scheduler.Connect()
    $task = Get-Task $target
    if ($null -eq $task) { throw 'Scheduled task unavailable.' }
    if ($desired -in '0', '1') {
        $task.Enabled = ($desired -eq '1')
        $task = Get-Task $target
    }
    if ($null -eq $task) { throw 'Cannot verify scheduled task.' }
    [Console]::WriteLine([int]$task.Enabled)
} elseif ($action -eq 'usb') {
    $hub = @(Get-Hubs | Where-Object { $_.InstanceName -eq $target })
    if ($hub.Count -ne 1) { throw 'USB root hub unavailable.' }
    if ($desired -in '0', '1') {
        Set-CimInstance -InputObject $hub[0] -Property @{ Enable = ($desired -eq '1') } -OperationTimeoutSec 8
        $hub = @(Get-Hubs | Where-Object { $_.InstanceName -eq $target })
    }
    if ($hub.Count -ne 1 -or $null -eq $hub[0].Enable) { throw 'Cannot verify USB hub.' }
    [Console]::WriteLine([int]$hub[0].Enable)
}
