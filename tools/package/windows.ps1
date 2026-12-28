# Builds the app for this Windows computer and packs it.
#
#   pwsh tools/package/windows.ps1
#
# Result: out/repost-<version>-windows-<processor>.zip and, where Inno Setup 6.7 or a newer 6 is
# installed, an installer next to it that ends in -setup.exe. Nothing outside the project is
# changed. It fails unless `script-host` in the finished package proves its lock; that check must
# stay.
# `web-host` is not in it: there is no window for HTML on Windows yet.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-Location (Join-Path $PSScriptRoot '../..')

# The name and the version live in one place each.
$names = Get-Content -Raw crates/core/src/app.rs
$name = [regex]::Match($names, 'pub const APP_NAME: &str = "(.*)";').Groups[1].Value
$id = [regex]::Match($names, 'pub const APP_ID: &str = "(.*)";').Groups[1].Value
$version = [regex]::Match((Get-Content -Raw Cargo.toml), '(?s)\[workspace\.package\].*?\nversion = "([^"]*)"').Groups[1].Value
if (-not $name -or -not $id -or -not $version) { throw 'no name, id or version' }
$processor = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { 'arm64' } else { 'x64' }

$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
$folder = "$($name.ToLower())-$version-windows-$processor"
$work = 'out/work'
$zip = "out/$folder.zip"
$setup = "out/$folder-setup.exe"
# Only what this script made.
foreach ($old in $work, $zip, $setup) { if (Test-Path $old) { Remove-Item -Recurse -Force $old } }
New-Item -ItemType Directory -Force "$work/$folder" | Out-Null

# The places in the source that a panic names would tell the folders and the account of whoever
# builds the app, and so would the place of the debug file, which is only named here. With the C
# library inside, nothing has to be installed first.
$project = (Get-Location).Path
$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
$env:CARGO_ENCODED_RUSTFLAGS = @(
    "--remap-path-prefix=$cargo=/cargo", "--remap-path-prefix=$project=/$name", '-Ctarget-feature=+crt-static',
    '-Clink-arg=/PDBALTPATH:%_PDB%'
) -join [char]0x1f
# The same for the C libraries: their compiler writes the full path of a header into the program.
$env:CL = "/d1trimfile:$project\ $env:CL".Trim()
cargo build --release --locked -p desktop -p script-host
cargo build --release --locked -p api-scripts --example prove_lock

$program = "$work/$folder/$name.exe"
Copy-Item "$target/release/desktop.exe" $program
# The application looks for it under this name, next to itself.
Copy-Item "$target/release/script-host.exe" "$work/$folder/script-host.exe"

$shown = (Get-Item $program).VersionInfo
if ($shown.FileDescription -ne $name) { throw "$name.exe has no name for the task manager" }

# The folders of this computer stay out of the files.
foreach ($file in Get-ChildItem "$work/$folder/*.exe") {
    $text = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($file.FullName))
    foreach ($place in $project, $HOME) {
        foreach ($form in $place, $place.Replace('\', '/')) {
            $found = [regex]::Matches($text, '[ -~]*' + [regex]::Escape($form) + '[ -~]*', 'IgnoreCase')
            if ($found.Count) {
                $found | Select-Object -First 5 | ForEach-Object { Write-Host $_.Value }
                throw "$($file.Name) names a folder of this computer: $form"
            }
        }
    }
}

Compress-Archive -Path "$work/$folder" -DestinationPath $zip
Expand-Archive -Path $zip -DestinationPath "$work/unpacked"
& "$target/release/examples/prove_lock.exe" "$work/unpacked/$folder/script-host.exe"

$places = ${env:ProgramFiles(x86)}, $env:ProgramFiles, (Join-Path $env:LOCALAPPDATA 'Programs')
$compiler = $places | ForEach-Object { "$_\Inno Setup 6\ISCC.exe" } | Where-Object { Test-Path $_ } | Select-Object -First 1
if ($compiler) {
    # The same files as in the .zip.
    & $compiler "/DName=$name" "/DId=$id" "/DVersion=$version" "/DProcessor=$processor" `
        "/DSource=$project\$work\unpacked\$folder" "/DOutput=$project\out\$folder-setup" tools/package/windows.iss |
        Tee-Object -Variable said
    if ($said -match '^\s*(Line \d+( of .+?)?: )?Warning: ') { throw 'Inno Setup has a warning' }
} else {
    Write-Host 'No installer: Inno Setup 6 is not on this computer.'
}
Remove-Item -Recurse -Force $work
Get-Item $zip, $setup -ErrorAction SilentlyContinue | Select-Object Name, Length
