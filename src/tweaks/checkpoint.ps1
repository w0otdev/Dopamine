$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)

$policyKey = 'HKLM:\SOFTWARE\Policies\Microsoft\Windows NT\SystemRestore'
if (Test-Path $policyKey) {
    $policy = Get-ItemProperty -Path $policyKey -ErrorAction SilentlyContinue
    if ($policy.DisableSR -eq 1 -or $policy.DisableConfig -eq 1) {
        [Console]::WriteLine('disabled')
        exit 0
    }
}

foreach ($svcName in @('vss', 'swprv', 'Schedule')) {
    $svc = Get-Service -Name $svcName -ErrorAction SilentlyContinue
    if ($null -ne $svc -and $svc.StartType -eq 'Disabled') {
        [Console]::WriteLine('disabled')
        exit 0
    }
}

$srKey = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\SystemRestore'
$drive = [IO.Path]::GetPathRoot([Environment]::SystemDirectory)
if ([string]::IsNullOrEmpty($drive)) {
    $drive = "$env:SystemDrive\"
}

$hadFreq = $false
$prevFreq = $null
try {
    $sr = Get-ItemProperty -Path $srKey -ErrorAction SilentlyContinue
    if ($null -eq $sr -or $sr.RPSessionInterval -eq 0) {
        Enable-ComputerRestore -Drive $drive -ErrorAction Stop
    }
    if (Test-Path $srKey) {
        $prop = Get-ItemProperty -Path $srKey -Name 'SystemRestorePointCreationFrequency' -ErrorAction SilentlyContinue
        if ($null -ne $prop) {
            $hadFreq = $true
            $prevFreq = $prop.SystemRestorePointCreationFrequency
        }
        Set-ItemProperty -Path $srKey -Name 'SystemRestorePointCreationFrequency' -Type DWord -Value 0 -ErrorAction SilentlyContinue
    }
    Checkpoint-Computer -Description 'Dopamine' -RestorePointType MODIFY_SETTINGS -WarningVariable notices -WarningAction SilentlyContinue
} catch {
    if ($_.FullyQualifiedErrorId -like 'ServiceDisabled,*' -or $_.Exception.Message -match '0x80070422') {
        [Console]::WriteLine('disabled')
        exit 0
    }
    [Console]::Error.WriteLine(($_.Exception.Message -replace '\s+', ' ').Trim())
    exit 1
} finally {
    if (Test-Path $srKey) {
        if ($hadFreq) {
            Set-ItemProperty -Path $srKey -Name 'SystemRestorePointCreationFrequency' -Type DWord -Value $prevFreq -ErrorAction SilentlyContinue
        } else {
            Remove-ItemProperty -Path $srKey -Name 'SystemRestorePointCreationFrequency' -ErrorAction SilentlyContinue
        }
    }
}

if ($notices) {
    [Console]::WriteLine($notices -join ' ')
} else {
    [Console]::WriteLine('accepted')
}
