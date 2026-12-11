# SPDX-License-Identifier: Apache-2.0
param(
    [int]$AppPid,
    [string]$Target,
    [string]$Payload,
    [string]$Executable,
    [string]$Work,
    [string]$Mode,
    [string]$Backend,
    [string]$Manager
)
$ErrorActionPreference = 'Stop'
$backup = "$Payload.previous"
$merged = "$Payload.ready"
$managerBackup = "$manager.$AppPid.previous"
$managerStaged = "$manager.$AppPid.pending"
$managerInstalled = $false
try {
    $process = Get-Process -Id $AppPid -ErrorAction SilentlyContinue
    if ($process -and !$process.WaitForExit(30000)) { throw 'LaLune did not exit.' }
    robocopy.exe $Target $merged /E /SL /SJ /R:1 /W:1 | Out-Null
    if ($LASTEXITCODE -ge 8) { throw 'Could not stage the existing installation.' }
    robocopy.exe $Payload $merged /E /IS /IT /R:1 /W:1 | Out-Null
    if ($LASTEXITCODE -ge 8) { throw 'Could not stage the new files.' }
    [void][System.IO.Directory]::CreateDirectory((Split-Path -Parent $manager))
    Copy-Item -LiteralPath $Backend -Destination $managerStaged
    Move-Item -LiteralPath $Target -Destination $backup
    try {
        Move-Item -LiteralPath $merged -Destination $Target
        if (Test-Path -LiteralPath $manager) {
            # The backend can still be releasing its executable after /shutdown.
            for ($attempt = 0; ; $attempt++) {
                try {
                    Move-Item -LiteralPath $manager -Destination $managerBackup
                    break
                } catch {
                    if ($attempt -ge 24) { throw }
                    Start-Sleep -Milliseconds 250
                }
            }
        }
        Move-Item -LiteralPath $managerStaged -Destination $manager
        $managerInstalled = $true
        Start-Process -FilePath $Executable -WorkingDirectory $Target
    } catch {
        if ($managerInstalled) {
            Move-Item -LiteralPath $manager -Destination $managerStaged
        }
        if (Test-Path -LiteralPath $managerBackup) {
            Move-Item -LiteralPath $managerBackup -Destination $manager
        }
        if (Test-Path -LiteralPath $Target) {
            Move-Item -LiteralPath $Target -Destination $merged
        }
        Move-Item -LiteralPath $backup -Destination $Target
        throw
    }
} catch {
    $_ | Out-File -LiteralPath (Join-Path $Work 'update-error.log')
    Add-Type -AssemblyName System.Windows.Forms
    [void][System.Windows.Forms.MessageBox]::Show($_.Exception.Message, 'LaLune')
    if ((Test-Path -LiteralPath $Executable) -and !(Get-Process -Id $AppPid -ErrorAction SilentlyContinue)) {
        Start-Process -FilePath $Executable -WorkingDirectory $Target
    }
    exit 1
}
