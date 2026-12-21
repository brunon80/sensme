# Phase 5 stress: repeated startup / render / shutdown cycles with RSS.
$ErrorActionPreference = 'Stop'
$root = 'C:\Users\bruno\projects\sensme-macroquad-poc-win'
1..3 | ForEach-Object {
    Start-Process -FilePath "$root\target\release\sensme-poc.exe" -WorkingDirectory $root
    Start-Sleep 4
    $p = Get-Process -Name sensme-poc | Sort-Object StartTime -Descending | Select-Object -First 1
    Write-Output ("cycle {0}: pid={1} rss={2}MB window={3}" -f $_, $p.Id, [math]::Round($p.WorkingSet64/1MB), ($p.MainWindowHandle -ne 0))
    Stop-Process -Id $p.Id
    Start-Sleep 1
}
Write-Output ("leftover: " + (Get-Process sensme-poc -ErrorAction SilentlyContinue).Count)
