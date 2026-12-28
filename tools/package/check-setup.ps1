# Installs the app with its installer, uses it, updates it and removes it again.
#
#   pwsh tools/package/check-setup.ps1 [-AsNewUser]
#
# For CI, after `windows.ps1`. It changes the account that runs it, so it stops where the app is
# installed or was used before. With -AsNewUser it makes an account without administrator rights,
# which most people don't have and CI always has, and does all of it there. That account stays.
param([switch] $AsNewUser)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-Location (Join-Path $PSScriptRoot '../..')

if ($AsNewUser) {
    $password = ConvertTo-SecureString "aA1!$(New-Guid)" -AsPlainText -Force
    $user = New-LocalUser 'check-setup' -Password $password
    Add-LocalGroupMember -SID 'S-1-5-32-545' -Member $user
    $said = Join-Path ([IO.Path]::GetTempPath()) 'check-setup'
    $run = @{
        FilePath = (Get-Process -Id $PID).Path
        ArgumentList = '-NoProfile', '-NonInteractive', '-File', "`"$PSCommandPath`""
        Credential = [pscredential]::new("$env:COMPUTERNAME\$user", $password)
        LoadUserProfile = $true
        UseNewEnvironment = $true # Else it gets the folders of this account.
        RedirectStandardOutput = "$said.out"
        RedirectStandardError = "$said.err"
        PassThru = $true
    }
    $process = Start-Process @run
    $null = $process.Handle # Without it there is no exit code.
    $hasEnded = $process.WaitForExit(300000)
    if (-not $hasEnded) { $process.Kill($true) }
    Get-Content "$said.out", "$said.err"
    if (-not $hasEnded -or $process.ExitCode -ne 0) { throw 'it does not work without administrator rights' }
    return
}

$names = Get-Content -Raw crates/core/src/app.rs
$name = [regex]::Match($names, 'pub const APP_NAME: &str = "(.*)";').Groups[1].Value
$id = [regex]::Match($names, 'pub const APP_ID: &str = "(.*)";').Groups[1].Value
$version = [regex]::Match((Get-Content -Raw Cargo.toml), '(?s)\[workspace\.package\].*?\nversion = "([^"]*)"').Groups[1].Value
$setup = @(Get-Item "out/*-$version-windows-*-setup.exe")
$zip = @(Get-Item "out/*-$version-windows-*.zip")
if ($setup.Count -ne 1 -or $zip.Count -ne 1) { throw "one installer and one .zip, not: $setup $zip" }
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }

$folder = Join-Path $env:LOCALAPPDATA "Programs\$name"
$program = Join-Path $folder "$name.exe"
$data = Join-Path $HOME ".local\share\$id"
$log = Join-Path ([IO.Path]::GetTempPath()) 'setup.log'
trap {
    if ($log -and (Test-Path $log)) { Get-Content $log -Tail 40 }
    break
}
# A new account may not have these folders yet.
$menu = Join-Path ([Environment]::GetFolderPath('Programs', 'DoNotVerify')) "$name.lnk"
$desktop = Join-Path ([Environment]::GetFolderPath('DesktopDirectory', 'DoNotVerify')) "$name.lnk"
$entry = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\${id}_is1"
foreach ($place in $folder, $data, $menu, $entry) {
    if (Test-Path $place) { throw "$place is there already. This is only for a computer without $name" }
}

function Confirm([string] $what, [bool] $isTrue) {
    if (-not $isTrue) { throw "FAIL: $what" }
    Write-Host "ok: $what"
}

# Without questions. The answer is the exit code.
function Start-Quietly([string] $file) {
    $switches = '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "/LOG=`"$log`""
    $process = Start-Process $file $switches -PassThru
    $null = $process.Handle # Without it there is no exit code.
    if (-not $process.WaitForExit(120000)) { $process.Kill($true); throw "$file does not end" }
    $process.ExitCode
}

function Wait-Until([scriptblock] $question, [int] $seconds) {
    $end = (Get-Date).AddSeconds($seconds)
    while (-not (& $question)) {
        if ((Get-Date) -gt $end) { return $false }
        Start-Sleep -Milliseconds 200
    }
    $true
}

function Test-Open {
    $mutex = $null
    $isThere = [Threading.Mutex]::TryOpenExisting($id, [ref] $mutex)
    if ($mutex) { $mutex.Dispose() }
    $isThere
}

Write-Host "As $([Environment]::UserName)"
Confirm 'it installs' ((Start-Quietly $setup[0]) -eq 0)
# Many folders of users have a space or such a letter in their name.
$unpacked = Join-Path ([IO.Path]::GetTempPath()) "$name of Zoë"
Expand-Archive -Force $zip[0] $unpacked
$expected = Get-ChildItem -Recurse -File $unpacked
Confirm 'the .zip has two programs' ($expected.Count -eq 2)
foreach ($file in $expected) {
    $installed = Join-Path $folder $file.Name
    Confirm "$($file.Name) is the one of the .zip" ((Get-FileHash $installed).Hash -eq (Get-FileHash $file).Hash)
}
$shell = New-Object -ComObject WScript.Shell
Confirm 'the start menu leads to it' ($shell.CreateShortcut($menu).TargetPath -eq $program)
Confirm 'nothing is put on the desktop unasked' (-not (Test-Path $desktop))
$shown = Get-ItemProperty $entry
Confirm 'Windows lists it with its version' ($shown.DisplayName -eq $name -and $shown.DisplayVersion -eq $version)
foreach ($place in $folder, ($expected | Where-Object Name -eq 'script-host.exe').DirectoryName) {
    & "$target/release/examples/prove_lock.exe" (Join-Path $place 'script-host.exe')
}

$app = Start-Process $program -PassThru
$null = $app.Handle
Confirm 'it starts' (Wait-Until { Test-Open } 30)
# By its title: there is also a window without one, which only passes messages on.
Confirm 'it opens its window' (Wait-Until { $app.Refresh(); $app.MainWindowTitle -like "*$name*" } 30)
$before = (Get-Item $program).LastWriteTimeUtc
Confirm 'the installer does not touch an open application' ((Start-Quietly $setup[0]) -ne 0)
Confirm 'nor does the uninstaller' ((Start-Quietly (Join-Path $folder 'unins000.exe')) -ne 0)
Confirm 'which still runs' (-not $app.HasExited -and (Get-Item $program).LastWriteTimeUtc -eq $before)
$app.CloseMainWindow() | Out-Null
Confirm 'it closes' ($app.WaitForExit(20000))
Confirm "without an error ($($app.ExitCode))" ($app.ExitCode -eq 0)
Confirm 'its data is where the uninstaller does not look' (Test-Path $data)

Confirm 'it installs over itself' ((Start-Quietly $setup[0]) -eq 0)
Confirm 'and is still listed once' (@(Get-ChildItem (Split-Path $entry) | Where-Object { $_.GetValue('DisplayName') -eq $name }).Count -eq 1)
Confirm 'it uninstalls' ((Start-Quietly (Join-Path $folder 'unins000.exe')) -eq 0)
# The uninstaller removes itself last, from a copy of itself.
Confirm 'its folder is gone' (Wait-Until { -not (Test-Path $folder) } 30)
foreach ($place in $menu, $entry) { Confirm "$place is gone" (-not (Test-Path $place)) }
Confirm 'the data is still there' ((Get-ChildItem -File $data).Count -gt 0)
Remove-Item -Recurse -Force $unpacked
