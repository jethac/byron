# Automated input checks for the Byron window

These replace checks a person used to do by hand. They use the shared
harness in jethaForge (`tools/ui-harness`), which sends real key presses to
the app window. The harness takes the machine-wide run lock itself
(`D:\build\ui-harness.lock`) and refuses to type unless Byron's window is
in the foreground; set `UI_HARNESS_LANE=byron` so the lock names the run.
Do not create the lock by hand, and run one check at a time.

Both checks start the app on a scratch project with its own journal:

```
byron-studio.exe --selftest D:\build\byron-harness\st      # creates the scratch project
```

## Japanese IME

Types through the real Microsoft Japanese IME into the Desk's editor:
compose, convert, commit, undo, cancel.

```powershell
$env:UI_HARNESS_LANE = 'byron'
& <jethaforge>\tools\ui-harness\Test-Ime.ps1 `
    -Exe D:\build-cache\byron-slint-target\debug\byron-studio.exe `
    -Arguments @('--open', 'D:\build\byron-harness\st\selftest.byron', '--scene', 'Arrival', '--journal', 'D:\build\byron-harness\ime-journal') `
    -EditName 'Scene text' -ComposingLike 'IME composing*' -ReportPath D:\build\byron-harness\ime.txt
```

`Scene text` is the editor's accessible label, and `IME composing…` is the
status-bar item Byron shows while a composition is in progress.

Pass `-Arguments` as a PowerShell array. From another shell use
`powershell -Command "& '…\Test-Ime.ps1' -Arguments @('--open', …)"`; with
`powershell -File`, the list arrives as one string and the app starts on
the launcher.

Last run: 2026-11-24, Windows 11, Google Japanese Input, app on jethaForge
`085e26f`, harness at jethaForge `eb23fce`: 21 passed, 1 failed. The harness
gained candidate-list checks since the previous run (2026-11-23, harness
`eb635f9`: 17 passed, 0 failed); those 17 still pass. The failure is "straight
after switching to Japanese, the candidate list of Google Japanese Input opens
on the second Space". The same check passes once the caret has moved. Run
once; not yet known whether it is flaky or a shell gap. Asked the jethaForge
lane.

## Screen reader

Not written yet. `Test-Nvda.ps1` takes a steps file; Byron's goes here as
`byron-nvda.psd1` once the lists have accessible roles and announcements.
