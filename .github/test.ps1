# Runs the tests of the workspace for CI. A test that fails gets a second chance, with nothing else
# running beside it: some need an answer within a fixed time, which a shared computer does not
# always give. What is really broken fails again, and what passes then is reported as a warning.
# The tests that guard the locked processes get no second chance: a leak now and then is a leak.
param([Parameter(Mandatory)][string] $Features)

$cargo = 'test', '--workspace', '--locked', '--features', $Features, '--no-fail-fast', '--'
$log = Join-Path ([IO.Path]::GetTempPath()) 'tests.log'

# Nobody is logged in at a desktop there, so no window can come to the front.
$env:API_APP_SKIP_WINDOW_TESTS = '1'
# Only the Macs have a graphics card.
if (-not $IsMacOS) { $env:ICED_TEST_BACKEND = 'tiny-skia' }

# Too slow for these computers even when they run alone. Run them on a computer of your own.
$slow = @(
    'a_file_that_grows_stops_at_the_limit'          # a file has to grow while it is read
    'hostile_expressions_do_not_hang_or_panic'      # 3 s to stop a search
    'a_name_of_a_megabyte_does_not_stop_the_window' # 250 ms for the first frame
)
if (-not $IsLinux) {
    $slow += @(
        'cancel_closes_the_connection'       # 200 ms to get as far as TLS, full buffers
        'impatient_server_is_kept'           # reads that must not stop for long
    )
}
if ($IsMacOS) {
    $slow += @(
        'floods'                             # scripts with 10 million values
        'hostile_scripts_end_in_time_and_the_next_one_works' # 2 s for each
        'a_page_that_never_ends_is_reported' # 500 ms until a page is busy
        'a_slow_page_shows_nothing_at_first_and_then_that_it_is_loading'      # 200 ms
        'a_page_that_comes_late_leaves_the_keyboard_where_the_person_uses_it' # the same
    )
}
$skip = $slow | ForEach-Object { '--skip'; $_ }

Set-Content $log ''
cargo @cargo @skip | Tee-Object -FilePath $log -Append
if ($LASTEXITCODE -eq 0) { exit 0 }

$lines = Get-Content $log
$failed = @($lines | ForEach-Object { if ($_ -match '^test (\S+)( - should panic)? \.\.\. FAILED$') { $Matches[1] } } |
    Sort-Object -Unique)
$started = @($lines -match '^running \d+ tests?$').Count
$ended = @($lines -match '^test result: ').Count
$guards = Select-String -Path bins/*/tests/*hostile*.rs, bins/*/tests/lock_*.rs -Pattern '^\s*(?:async )?fn (\w+)' |
    ForEach-Object { $_.Matches[0].Groups[1].Value }
$leaks = @($failed | Where-Object { ($_ -split '::')[-1] -in $guards })
if ($leaks) {
    Write-Host "::error::These guard a locked process: $($leaks -join ', ')"
    exit 1
}
# Without names it did not compile, and a program without a result has crashed. More than a few is
# not chance.
if (-not $failed -or $started -ne $ended -or $failed.Count -gt 10) {
    Write-Host "::error::$($failed.Count) tests failed, $($started - $ended) programs crashed (0 and 0: it did not compile)"
    exit 1
}

Write-Host "::group::Once more, alone: $($failed -join ', ')"
cargo @cargo --exact --test-threads 1 @failed
$code = $LASTEXITCODE
Write-Host '::endgroup::'
if ($code -eq 0) { Write-Host "::warning::Passed only at the second try: $($failed -join ', ')" }
exit $code
