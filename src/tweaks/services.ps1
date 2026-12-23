$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$target = $env:DOPAMINE_TARGET
$desired = $env:DOPAMINE_VALUE

function Test-OptionalService($service) {
    try {
        switch ($service.ServiceName) {
            'ShellHWDetection' {
                $key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\AutoplayHandlers'
                return (Get-ItemPropertyValue -LiteralPath $key -Name DisableAutoplay) -eq 1
            }
            'Spooler' {
                # Query only a running spooler. Include network and virtual queues.
                if ($service.Status -ne 'Running') { return $false }
                $printers = @(Get-Printer -ErrorAction Stop)
                return $printers.Count -eq 0
            }
            default { return $true }
        }
    } catch {
        return $false
    }
}

$disabling = $target.Split(',')
$pending = @{}
# Only these services may be disabled while running. Startup changes
# take effect on reboot, without interrupting the current session.
$automatic = @(
    'TrkWks', 'DiagTrack', 'MapsBroker', 'CDPSvc',
    'whesvc', 'WSAIFabricSvc', 'ShellHWDetection', 'Spooler'
)
$personal = $false
if ($desired -eq 'quick' -and ($disabling | Where-Object { $_ -in $automatic })) {
    try {
        $computer = Get-CimInstance Win32_ComputerSystem -OperationTimeoutSec 8
        $personal = $computer.PartOfDomain -eq $false -and $computer.DomainRole -eq 0
    } catch {
        $personal = $false
    }
}
foreach ($name in $disabling) {
    $service = Get-Service -Name $name -ErrorAction Stop
    if ($desired -eq 'quick') {
        if ($name -in $automatic) {
            $eligible = $personal -and $service.StartType -eq 'Automatic' -and
                $service.Status -in 'Running', 'Stopped' -and (Test-OptionalService $service)
        } else {
            $eligible = $service.Status -eq 'Stopped' -and $service.StartType -eq 'Manual'
        }
        if (-not $eligible) {
            [Console]::WriteLine($name)
            continue
        }
    }
    $pending[$name] = $service.DependentServices
}
# If a peer service is kept, keep its prerequisites too, regardless of order.
do {
    $before = $pending.Count
    foreach ($name in @($pending.Keys)) {
        foreach ($dependent in $pending[$name]) {
            if ($pending.ContainsKey($dependent.ServiceName)) { continue }
            if ($dependent.StartType -eq 'Disabled' -and $dependent.Status -eq 'Stopped') { continue }
            if ($desired -ne 'quick') {
                throw "Cannot disable $name because $($dependent.ServiceName) depends on it."
            }
            $pending.Remove($name)
            [Console]::WriteLine($name)
            break
        }
    }
} while ($pending.Count -lt $before)
