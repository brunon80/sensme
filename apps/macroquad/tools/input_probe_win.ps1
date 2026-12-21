# Phase 5/6: native Windows input probe (counterpart of tools/x_input_probe.py).
#
# Drives the interactive PoC window's real Win32 event loop (the same
# wndproc path miniquad uses for physical keyboard/mouse: WM_KEYDOWN /
# WM_KEYUP / WM_LBUTTONDOWN / WM_LBUTTONUP) and asserts:
#   A. channel-screen navigation (arrows, row toggle) via the S-key
#      channel snapshot seam (Phase 6),
#   B. letterbox hit-testing after a live resize: the app logs its
#      viewport fit to stderr ("viewport fit x= y= w= h="); clicks are
#      posted at client pixels computed from the snapshot's logical
#      tile rects, and must select the right tile; clicks in the bars
#      must do nothing,
#   C. Now-Playing two-step pending semantics (Phase 5 regression),
#   D. focus loss/restoration and rapid input stress,
#   E. Phase 7 options menu: O opens, Up/Down/Enter navigation,
#      toggles flip settings (clock/captions/all-day), Left backs to
#      root, Esc/✕ close, row clicks activate, scrim click closes
#      (menu state seam: "menu open=... page=... rows=[...]" on stderr),
#   F. Phase 8 now-playing furniture: Space pause/resume, F favourite
#      toggle, state-dependent caption sets, idle collapse to
#      [O] Options, action re-show, and chip click hit-testing
#      (np seam: "np playing=... favourite=... caption=... track=[...] chips=[...]
#      rects=[...]" on stderr, emitted on Space/F and on S).
#   G. Phase 9: the app boots on the real engine. The probe points it at a
#      scratch music dir (MOODWAVE_MUSIC_DIR, six 60 s synthetic WAVs under
#      probe_music\) and a scratch data dir (MOODWAVE_DATA_DIR), waits for
#      the "counts [...]" seam to show a populated channel, and navigates
#      to it (row-aware) before entering Now-Playing.
#
# Note: SendInput is deliberately NOT used. Processes launched from a
# WSL shell run in a non-interactive Windows session, so injected input
# never reaches the console-session window (verified: SendInput returns
# 1, window is foreground, but its queue receives nothing). PostMessageW
# targets the window directly and still exercises the app's full input
# handling (wParam vk + lParam scancode decoding, hit-testing, scene
# transitions); only the OS-level input routing is bypassed.
$ErrorActionPreference = 'Stop'
Add-Type -Name U32c -Namespace W -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
[DllImport("user32.dll")] public static extern bool BringWindowToTop(IntPtr h);
[DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
[DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
[DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint msg, IntPtr wp, IntPtr lp);
[DllImport("user32.dll")] public static extern bool GetCursorPos(out PPOINT p);
[DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr h, uint msg, IntPtr wp, IntPtr lp);
[StructLayout(LayoutKind.Sequential)] public struct PPOINT { public int X, Y; }
'@

$root = 'C:\Users\bruno\projects\sensme-macroquad-poc-win'
$snap = Join-Path $root 'snapshot.json'
$plog = Join-Path $root 'logs\probe_stderr.log'
# Phase 9: scratch engine inputs (never the user's library).
$music = Join-Path $root 'probe_music'
$data = Join-Path $root 'probe_data'
if (Test-Path $data) { Remove-Item -Recurse -Force $data }
New-Item -ItemType Directory $data | Out-Null
$env:MOODWAVE_MUSIC_DIR = $music
$env:MOODWAVE_DATA_DIR = $data
$log = @()
function Check($name, $cond) {
    $script:log += ("{0}: {1}" -f $name, $(if ($cond) { 'PASS' } else { 'FAIL' }))
}

# key message builder: WM_KEYDOWN=0x100 WM_KEYUP=0x0101
# lParam: repeat=1 | scancode<<16 | (extended<<24); keyup adds transition(0x40)+prev(0x80) <<16
function KeyMsg($vk, $scan, $ext, $up) {
    $l = 1 -bor ($scan -shl 16)
    if ($ext) { $l = $l -bor (1 -shl 24) }
    if ($up) { $l = $l -bor (0xC0 -shl 16) }
    [IntPtr][long]$l
}
function Tap($vk, $scan, $ext = 0) {
    [void][W.U32c]::PostMessageW($h, 0x0100, [IntPtr]$vk, (KeyMsg $vk $scan $ext $false))
    Start-Sleep -Milliseconds 60
    [void][W.U32c]::PostMessageW($h, 0x0101, [IntPtr]$vk, (KeyMsg $vk $scan $ext $true))
}
function PressS {
    if (Test-Path $snap) { Remove-Item $snap -Force }
    Tap 0x53 0x1F
    $t0 = Get-Date
    while (-not (Test-Path $snap)) { if (((Get-Date) - $t0).TotalSeconds -gt 3) { break }; Start-Sleep -Milliseconds 100 }
    if (Test-Path $snap) { Get-Content $snap -Raw | ConvertFrom-Json } else { $null }
}
function ClickClient($x, $y) {
    $lp = [IntPtr][long]($x -bor ($y -shl 16))
    # miniquad's button events read payload.mouse_x/y, updated only by
    # WM_MOUSEMOVE (native/windows.rs): post a move first, then the click.
    [void][W.U32c]::PostMessageW($h, 0x0200, [IntPtr]0, $lp)         # WM_MOUSEMOVE
    Start-Sleep -Milliseconds 60
    [void][W.U32c]::PostMessageW($h, 0x0201, [IntPtr]0x0001, $lp)  # WM_LBUTTONDOWN, MK_LBUTTON
    Start-Sleep -Milliseconds 60
    [void][W.U32c]::PostMessageW($h, 0x0202, [IntPtr]0, $lp)       # WM_LBUTTONUP
}
# Last "viewport fit x= y= w= h=" line the app logged to stderr.
function GetFit {
    $line = (Get-Content $plog | Where-Object { $_ -match '^viewport fit ' } | Select-Object -Last 1)
    if (-not $line) { return $null }
    if ($line -match 'x=(\S+) y=(\S+) w=(\S+) h=(\S+)') {
        return [pscustomobject]@{ x = [double]$Matches[1]; y = [double]$Matches[2]; w = [double]$Matches[3]; h = [double]$Matches[4] }
    }
    return $null
}
# Phase 9: last "counts [entry=n;...]" seam line -> hashtable entry->count.
function GetCounts {
    $line = (Get-Content $plog | Where-Object { $_ -match '^counts \[' } | Select-Object -Last 1)
    if (-not $line) { return $null }
    $body = $line.Substring(8, $line.Length - 9)
    $h = @{}
    foreach ($part in ($body -split ';')) {
        $kv = $part.Trim() -split '='
        if ($kv.Count -eq 2) { $h[$kv[0]] = [int]$kv[1] }
    }
    return $h
}
# Phase 9: wait for the engine to populate a channel, then navigate the
# two-row grid to it (Up/Down to the tile's row, Left clamp, Right steps).
function NavigateToPopulated {
    $utility = @('shuffle_all', 'new_additions', 'favorite')
    $target = $null
    for ($i = 0; $i -lt 120; $i++) {
        $c = PressS
        $counts = GetCounts
        if ($counts) {
            $pop = $counts.Keys | Where-Object { $counts[$_] -ge 2 -and $utility -notcontains $_ }
            if ($c -and $pop) {
                $tile = $c.tiles | Where-Object { $pop -contains $_.entry -and -not $_.selected } | Select-Object -First 1
                if ($tile) { $target = $tile; break }
            }
        }
        Start-Sleep -Milliseconds 300
    }
    if (-not $target) { return $null }
    Tap $(if ($target.row -eq 1) { 0x26 } else { 0x28 }) $(if ($target.row -eq 1) { 0x48 } else { 0x50 }) 1
    Start-Sleep -Milliseconds 250
    1..8 | ForEach-Object { Tap 0x25 0x4B 1; Start-Sleep -Milliseconds 150 }
    for ($i = 0; $i -lt 14; $i++) {
        $c = PressS
        if ($c -and $c.selectedEntry -eq $target.name) { return $target.name }
        Tap 0x27 0x4D 1; Start-Sleep -Milliseconds 250
    }
    return $null
}
# Press M and parse the last menu-state seam line from stderr.
function PressM {
    Tap 0x4D 0x32
    Start-Sleep -Milliseconds 150
    $line = (Get-Content $plog | Where-Object { $_ -match '^menu ' } | Select-Object -Last 1)
    if (-not $line) { return $null }
    if ($line -match 'open=(\S+) page=(\S+) sel=(\d+) clock=(\S+) captions=(\S+) allday=(\S+) normalizer=(\S+) panel=(\S+) rows=\[(.*)\]') {
        $rows = @()
        if ($Matches[9]) { $rows = ($Matches[9] -split ';') }
        return [pscustomobject]@{
            open = $Matches[1] -eq 'true'; page = $Matches[2]; sel = [int]$Matches[3]
            clock = $Matches[4] -eq 'true'; captions = $Matches[5] -eq 'true'
            allday = $Matches[6] -eq 'true'; normalizer = $Matches[7] -eq 'true'
            panel = $Matches[8]; rows = $rows
        }
    }
    return $null
}
function ClickMenuRow($m, $fit, $i) {
    $p = $m.rows[$i] -split ','
    $cx = [int]($fit.x + ([double]$p[0] + [double]$p[2] / 2) * ($fit.w / 480))
    $cy = [int]($fit.y + ([double]$p[1] + [double]$p[3] / 2) * ($fit.h / 272))
    ClickClient $cx $cy
}

$exe = Join-Path $root 'target\release\sensme-poc.exe'
if (-not (Test-Path (Join-Path $root 'logs'))) { New-Item -ItemType Directory (Join-Path $root 'logs') | Out-Null }
Start-Process -FilePath $exe -WorkingDirectory $root -RedirectStandardError $plog
Start-Sleep 3
$proc = Get-Process -Name sensme-poc -ErrorAction SilentlyContinue | Sort-Object StartTime -Descending | Select-Object -First 1
if (-not $proc) { Write-Output 'process not running'; exit 1 }
$h = $proc.MainWindowHandle
if (-not $h) { Write-Output 'no window handle'; Stop-Process -Id $proc.Id; exit 1 }
[void][W.U32c]::SetWindowPos($h, [IntPtr]::Zero, 100, 100, 962, 571, 0)  # fixed position/size (960x544 client)
Start-Sleep 1
[void][W.U32c]::BringWindowToTop($h); [void][W.U32c]::SetForegroundWindow($h)
Start-Sleep 1

# ---- A. channel screen (boot state) ------------------------------------
$c0 = PressS
Check 'boot on channels screen' ($c0 -and $c0.screen -eq 'channels' -and $c0.phase -eq 'on')
$entry0 = $c0.selectedEntry
Check 'boot selection is a populated channel' ($c0 -and $c0.tiles.Count -ge 2 -and $entry0)

Tap 0x27 0x4D 1; Start-Sleep -Milliseconds 700   # Right (extended), past the step tween
$c1 = PressS
$entryR = $c1.selectedEntry
Check 'Right changes selection entry' ($c1 -and $entryR -ne $entry0)

Tap 0x25 0x4B 1; Start-Sleep -Milliseconds 700   # Left back to the boot column
$cR = PressS
Check 'Left returns to boot entry' ($cR -and $cR.selectedEntry -eq $entry0)

Tap 0x27 0x4D 1; Start-Sleep -Milliseconds 700   # Right again
Tap 0x28 0x50 1; Start-Sleep -Milliseconds 700   # Down (extended): row toggle within column
$c2 = PressS
Check 'Down toggles row (entry changes, column kept)' ($c2 -and $c2.selectedEntry -ne $entryR)

Tap 0x26 0x48 1; Start-Sleep -Milliseconds 700   # Up (extended): row back
$c3 = PressS
Check 'Up restores the row (entry back)' ($c3 -and $c3.selectedEntry -eq $entryR)

# ---- B. live resize + letterbox hit-testing ----------------------------
# 640x480 client (642x507 window: +2 border, +27 caption): pillarbox-free,
# letterboxed (fit h = 480*480/640... scale = min(640/480, 480/272) = 4/3).
[void][W.U32c]::SetWindowPos($h, [IntPtr]::Zero, 50, 50, 642, 507, 0)
Start-Sleep -Milliseconds 800
$fit = GetFit
Check 'fit logged after resize' ($null -ne $fit)
# Uniform scale (no distortion): the letterbox fit must keep the 480x272
# aspect. Exact client px depend on Win11 window borders, so assert the
# invariant, not absolute numbers.
Check 'fit keeps 480x272 aspect (uniform scale)' ($fit -and [math]::Abs($fit.w / 480 - $fit.h / 272) -lt 0.001 -and $fit.w -gt 0 -and $fit.y -ge 0)

$c4 = PressS
Check 'snapshot ok after resize' ($c4 -and $c4.screen -eq 'channels')
# Pick a visible unselected tile and click its center (logical -> client px).
$target = $c4.tiles | Where-Object { -not $_.selected -and [math]::Abs($_.colOff) -lt 1.5 } | Select-Object -First 1
if ($target -and $fit) {
    $tx = [int]($fit.x + ($target.rect.x + $target.rect.w / 2) * ($fit.w / 480))
    $ty = [int]($fit.y + ($target.rect.y + $target.rect.h / 2) * ($fit.h / 272))
    ClickClient $tx $ty
    Start-Sleep -Milliseconds 700
    $c5 = PressS
    Check 'click on unselected tile selects it' ($c5 -and $c5.selectedEntry -eq $target.name)
} else {
    Check 'click on unselected tile selects it' $false
}

# click inside the top letterbox bar must do nothing
if ($fit -and $fit.y -gt 4) {
    $before = (PressS).selectedEntry
    ClickClient ([int]($fit.x + 100)) ([int]($fit.y - 10))
    Start-Sleep -Milliseconds 400
    $c6 = PressS
    Check 'click in letterbox bar ignored' ($c6 -and $c6.selectedEntry -eq $before)
} else {
    Check 'click in letterbox bar ignored' $false
}

Tap 0x27 0x4D 1; Start-Sleep -Milliseconds 700   # keyboard still works after resize
$c7 = PressS
Check 'Right after resize changes selection' ($c7 -and $c7.selectedEntry -ne $c6.selectedEntry)

# ---- C. Now-Playing (enter channel, Phase 5 regression) ----------------
# Phase 9: enter a channel the real classifier actually populated.
$pop = NavigateToPopulated
Check 'engine populated a channel (counts seam)' ($null -ne $pop)
Tap 0x0D 0x1C; Start-Sleep -Milliseconds 900     # Enter -> enter selected channel -> NP
$n0 = PressS
Check 'Enter reaches Now-Playing snapshot' ($n0 -and $null -ne $n0.pos -and $null -eq $n0.pending)

Tap 0x27 0x4D 1; Start-Sleep -Milliseconds 700   # Right (extended), past the 520 ms transition
$n1 = PressS
Check 'Right -> pending=pos+1' ($n1 -and $n1.pending -eq ($n1.pos + 1))

Tap 0x0D 0x1C; Start-Sleep -Milliseconds 150     # Enter (confirm): 520 ms transition starts
$nm = PressS
Start-Sleep -Milliseconds 550
$n2 = PressS
# The snapshot's transitionProgress is max over all cards (unchanged
# cards pin it at 1), so verify the animation directly: the k=0 card's
# scale must still be mid-tween when sampled ~200 ms into the 520 ms
# transition, and settled afterwards.
$k0m = $nm.cards | Where-Object { $_.k -eq 0 } | Select-Object -First 1
$k0f = $n2.cards | Where-Object { $_.k -eq 0 } | Select-Object -First 1
Check 'confirm transition animates (k=0 scale mid-flight != settled)' ($k0m -and $k0f -and [math]::Abs($k0m.scale - $k0f.scale) -gt 0.001)
Check 'Enter -> pos advanced, pending null' ($n2 -and $n2.pos -eq ($n1.pos + 1) -and $null -eq $n2.pending)

Tap 0x25 0x4B 1; Start-Sleep -Milliseconds 700   # Left
$n3 = PressS
Check 'Left -> pending=pos-1' ($n3 -and $n3.pending -eq ($n3.pos - 1))

Tap 0x1B 0x01; Start-Sleep -Milliseconds 300     # Escape (cancel pending)
$n4 = PressS
Check 'Escape -> pending null' ($n4 -and $null -eq $n4.pending)

# mouse hit-test on NP: click the k=+1 side card's rect center
Tap 0x27 0x4D 1; Start-Sleep -Milliseconds 700          # Right -> pending=pos+1
$nb = PressS
$fit2 = GetFit
$target2 = $nb.cards | Where-Object { $_.k -eq 2 } | Select-Object -First 1
if ($target2 -and $fit2) {
    # Click the k=2 card's rect center: it sits right of the k=1 card's
    # bbox (no occlusion) and well inside the tilted k=2 quad.
    $tx = [int]($fit2.x + ($target2.rect.x + $target2.rect.w / 2) * ($fit2.w / 480))
    $ty = [int]($fit2.y + ($target2.rect.y + $target2.rect.h / 2) * ($fit2.h / 272))
    ClickClient $tx $ty
    Start-Sleep -Milliseconds 700
    $n5 = PressS
    Check 'NP click re-stages the clicked card (pending -> card id)' ($n5 -and $n5.pending -eq $target2.queueIdx)
} else {
    Check 'NP click re-stages the clicked card (pending -> card id)' $false
}
Tap 0x1B 0x01; Start-Sleep -Milliseconds 300

# ---- D. focus loss/restoration + rapid input ----------------------------
[void][W.U32c]::ShowWindow($h, 6)  # minimize
Start-Sleep -Milliseconds 600
[void][W.U32c]::ShowWindow($h, 9)  # restore
[void][W.U32c]::BringWindowToTop($h); [void][W.U32c]::SetForegroundWindow($h)
Start-Sleep -Milliseconds 800
Tap 0x27 0x4D 1; Start-Sleep -Milliseconds 700
$n6 = PressS
Check 'after focus loss/restoration input works' ($n6 -and $n6.pending -eq ($n6.pos + 1))

1..10 | ForEach-Object { Tap 0x27 0x4D 1; Start-Sleep -Milliseconds 80 }
Start-Sleep -Milliseconds 900
$n7 = PressS
Check 'repeated navigation settles (pending non-null, finite)' ($n7 -and $null -ne $n7.pending)

# ---- E. Phase 7: options menu ------------------------------------------
Tap 0x1B 0x01; Start-Sleep -Milliseconds 300      # Escape: cancel pending
Tap 0x1B 0x01; Start-Sleep -Milliseconds 900      # Escape: open the grid
$g0 = PressS
Check 'back on channels screen for menu tests' ($g0 -and $g0.screen -eq 'channels')

Tap 0x4F 0x18; Start-Sleep -Milliseconds 300      # O: open the menu
$m0 = PressM
Check 'O opens the menu (root, sel 0)' ($m0 -and $m0.open -and $m0.page -eq 'root' -and $m0.sel -eq 0)
Check 'menu seam reports 9 root rows' ($m0 -and $m0.rows.Count -eq 9)

Tap 0x28 0x50 1; Start-Sleep -Milliseconds 150    # Down
Tap 0x28 0x50 1; Start-Sleep -Milliseconds 150    # Down
$m1 = PressM
Check 'Down moves selection (sel 2)' ($m1 -and $m1.open -and $m1.sel -eq 2)
Tap 0x0D 0x1C; Start-Sleep -Milliseconds 200      # Enter on "Music Scan" (Noop)
$m2 = PressM
Check 'library Noop keeps page/sel (root, sel 2)' ($m2 -and $m2.page -eq 'root' -and $m2.sel -eq 2)

Tap 0x26 0x48 1; Start-Sleep -Milliseconds 150    # Up
Tap 0x26 0x48 1; Start-Sleep -Milliseconds 150    # Up -> View Settings
Tap 0x0D 0x1C; Start-Sleep -Milliseconds 200      # Enter -> view page
$m3 = PressM
Check 'Enter navigates to view page (sel reset)' ($m3 -and $m3.page -eq 'view' -and $m3.sel -eq 0)

Tap 0x0D 0x1C; Start-Sleep -Milliseconds 200      # Enter: toggle Time and Battery
$m4 = PressM
Check 'toggle flips clock off' ($m4 -and -not $m4.clock -and $m4.page -eq 'view')
Tap 0x0D 0x1C; Start-Sleep -Milliseconds 200      # toggle back
$m5 = PressM
Check 'toggle flips clock back on' ($m5 -and $m5.clock)

Tap 0x28 0x50 1; Start-Sleep -Milliseconds 150    # Down (Button Caption)
Tap 0x28 0x50 1; Start-Sleep -Milliseconds 150    # Down (All Day Channels)
Tap 0x0D 0x1C; Start-Sleep -Milliseconds 300      # Enter: all-day ON
$m6 = PressM
$g1 = PressS
Check 'All Day toggle flips setting' ($m6 -and $m6.allday)
Check 'grid rebuilds with all-day composition' ($g1 -and $g1.screen -eq 'channels')
Tap 0x0D 0x1C; Start-Sleep -Milliseconds 300      # Enter: all-day OFF again
$m7 = PressM
Check 'All Day toggle flips back' ($m7 -and -not $m7.allday)

Tap 0x25 0x4B 1; Start-Sleep -Milliseconds 200    # Left: back to root
$m8 = PressM
Check 'Left returns to root (still open)' ($m8 -and $m8.open -and $m8.page -eq 'root')

Tap 0x1B 0x01; Start-Sleep -Milliseconds 200      # Escape closes
$m9 = PressM
Check 'Escape closes the menu' ($m9 -and -not $m9.open)

Tap 0x4F 0x18; Start-Sleep -Milliseconds 300      # reopen
$ma = PressM
$fit3 = GetFit
if ($ma -and $ma.open -and $fit3) {
    ClickMenuRow $ma $fit3 0                        # click "View Settings"
    Start-Sleep -Milliseconds 250
    $mb = PressM
    Check 'row click activates (view page)' ($mb -and $mb.open -and $mb.page -eq 'view')
    # scrim click (left of the panel) closes
    $sx = [int]($fit3.x + 40 * ($fit3.w / 480))
    $sy = [int]($fit3.y + 136 * ($fit3.h / 272))
    ClickClient $sx $sy
    Start-Sleep -Milliseconds 250
    $mc = PressM
    Check 'scrim click closes the menu' ($mc -and -not $mc.open)
} else {
    Check 'row click activates (view page)' $false
    Check 'scrim click closes the menu' $false
}

Tap 0x4F 0x18; Start-Sleep -Milliseconds 300      # reopen
Tap 0x58 0x2D; Start-Sleep -Milliseconds 200      # X closes (production shortcut)
$md = PressM
Check 'X closes the menu' ($md -and -not $md.open)

# ---- F. Phase 8: now-playing furniture ---------------------------------
# Parse the last "np ..." seam line (emitted on Space/F and on S).
function PressNp {
    [void](PressS)
    $line = (Get-Content $plog | Where-Object { $_ -match '^np ' } | Select-Object -Last 1)
    if (-not $line) { return $null }
    if ($line -match 'playing=(\S+) favourite=(\S+) caption=(\S+) track=\[(.*?)\] chips=\[(.*)\] rects=\[(.*)\]') {
        $chips = @(); if ($Matches[5]) { $chips = ($Matches[5] -split ';') }
        $rects = @(); if ($Matches[6]) { $rects = ($Matches[6] -split ';') }
        return [pscustomobject]@{
            playing = $Matches[1] -eq 'true'; favourite = $Matches[2] -eq 'true'
            caption = $Matches[3]; track = $Matches[4]; chips = $chips; rects = $rects
        }
    }
    return $null
}
$pop2 = NavigateToPopulated
Check 'engine channel reachable for furniture tests' ($null -ne $pop2)
Tap 0x0D 0x1C; Start-Sleep -Milliseconds 900      # Enter -> Now-Playing
$f0 = PressNp
Check 'NP entry: playing, not favourite, full caption' ($f0 -and $f0.playing -and -not $f0.favourite -and $f0.caption -eq 'full')
Check 'NP track is a real library entry' ($f0 -and $f0.track -match 'id=\d+')
Check 'NP full set: 3 chips (Pause / Add to Favourites)' ($f0 -and $f0.chips.Count -eq 3 -and ($f0.chips -join '|') -match 'Space Pause' -and ($f0.chips -join '|') -match 'F Add to Favourites')

Tap 0x20 0x39; Start-Sleep -Milliseconds 150      # Space: pause
$f1 = PressNp
Check 'Space pauses (playing=false, Play label)' ($f1 -and -not $f1.playing -and ($f1.chips -join '|') -match 'Space Play')
Tap 0x20 0x39; Start-Sleep -Milliseconds 150      # Space: resume
$f2 = PressNp
Check 'Space resumes (playing=true, Pause label)' ($f2 -and $f2.playing -and ($f2.chips -join '|') -match 'Space Pause')

Tap 0x46 0x21; Start-Sleep -Milliseconds 150      # F: favourite
$f3 = PressNp
Check 'F favourites (Unfavourite label)' ($f3 -and $f3.favourite -and ($f3.chips -join '|') -match 'F Unfavourite')
Tap 0x46 0x21; Start-Sleep -Milliseconds 150      # F: unfavourite
$f4 = PressNp
Check 'F unfavourites (Add to Favourites label)' ($f4 -and -not $f4.favourite -and ($f4.chips -join '|') -match 'F Add to Favourites')

# Idle collapse: after CAPTION_FULL_MS (2000 ms) without an action the
# caption collapses to the single [O] Options chip. S is passive (it
# does not re-show the full set).
Start-Sleep -Milliseconds 2300
$f5 = PressNp
Check 'idle collapses caption to [O] Options' ($f5 -and $f5.caption -eq 'collapsed' -and $f5.chips.Count -eq 1 -and ($f5.chips -join '') -match 'O Options')

Tap 0x20 0x39; Start-Sleep -Milliseconds 150      # any action re-shows
$f6 = PressNp
Check 'action re-shows full caption' ($f6 -and $f6.caption -eq 'full' -and $f6.chips.Count -eq 3)
Tap 0x20 0x39; Start-Sleep -Milliseconds 150      # resume playing

$fit4 = GetFit
$f7 = $null
if ($f6 -and $fit4 -and $f6.rects.Count -ge 2) {
    $p = $f6.rects[1] -split ','                  # [Space] chip center
    $cx = [int]($fit4.x + ([double]$p[0] + [double]$p[2] / 2) * ($fit4.w / 480))
    $cy = [int]($fit4.y + ([double]$p[1] + [double]$p[3] / 2) * ($fit4.h / 272))
    ClickClient $cx $cy
    Start-Sleep -Milliseconds 200
    $f7 = PressNp
    Check 'Space chip click pauses' ($f7 -and -not $f7.playing)
    Tap 0x20 0x39; Start-Sleep -Milliseconds 150  # resume
} else {
    Check 'Space chip click pauses' $false
}
if ($f7 -and $fit4 -and $f7.rects.Count -ge 1) {
    $p = $f7.rects[0] -split ','                  # [Esc] chip center
    $cx = [int]($fit4.x + ([double]$p[0] + [double]$p[2] / 2) * ($fit4.w / 480))
    $cy = [int]($fit4.y + ([double]$p[1] + [double]$p[3] / 2) * ($fit4.h / 272))
    ClickClient $cx $cy
    Start-Sleep -Milliseconds 900
    $g2 = PressS
    Check 'Esc chip click returns to channels' ($g2 -and $g2.screen -eq 'channels')
} else {
    Check 'Esc chip click returns to channels' $false
}

$alive = -not $proc.HasExited
Check 'process alive through all interactions' $alive
Stop-Process -Id $proc.Id -ErrorAction SilentlyContinue

$log | ForEach-Object { Write-Output $_ }
$fails = ($log | Where-Object { $_ -match 'FAIL' }).Count
Write-Output ("input_probe_win: {0}/{1} PASS" -f ($log.Count - $fails), $log.Count)
