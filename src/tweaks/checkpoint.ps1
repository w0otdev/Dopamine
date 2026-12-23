$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)

try {
    Checkpoint-Computer -Description 'Dopamine' -RestorePointType MODIFY_SETTINGS -WarningVariable notices -WarningAction SilentlyContinue
} catch {
    # The error ID is stable across Windows display languages.
    if ($_.FullyQualifiedErrorId -eq 'ServiceDisabled,Microsoft.PowerShell.Commands.CheckpointComputerCommand') {
        [Console]::WriteLine('disabled')
        exit 0
    }
    [Console]::Error.WriteLine(($_.Exception.Message -replace '\s+', ' ').Trim())
    exit 1
}

# Windows can report that a recent restore point already exists.
if ($notices) {
    [Console]::WriteLine($notices -join ' ')
} else {
    [Console]::WriteLine('accepted')
}
