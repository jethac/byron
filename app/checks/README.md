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
on the second Space". The same check passes once the caret has moved.

That failure is a shell bug, confirmed by the jethaForge lane on 2026-11-24:
Windows forgets the IME's candidate position when the input language is
switched, and Slint `53d838e` gives it again only on a caret move or a text
change. It fails the same way in jethaForge's own spike on this pin and is
fixed in the next one (jethaForge PR 75, Slint `3818b09`). Byron has nothing
to change. Until the re-pin, `-CandidateListKnownMissing` turns the check
into a known-gap note.

## Screen reader

`byron-nvda.psd1` is the steps file for the harness's `Test-Nvda.ps1`. It
runs Byron under NVDA (a portable copy with no synthesiser; nothing is
heard), presses real keys, and checks what NVDA says: the panel a shortcut
brings up, the scene editor, a typed character, a save, the Ledger and
catching an idea, the command palette, running the continuity check from
it, and a menu button.

```powershell
$env:UI_HARNESS_LANE = 'byron'
& <jethaforge>\tools\ui-harness\Test-Nvda.ps1 `
    -Exe D:\build-cache\byron-slint-target\debug\byron-studio.exe `
    -Arguments @('--open', 'D:\build\byron-harness\st\selftest.byron', '--scene', 'Arrival', '--journal', 'D:\build\byron-harness\nvda-journal') `
    -Steps app\checks\byron-nvda.psd1 -WorkDirectory D:\build\byron-harness\nvda -ReportPath D:\build\byron-harness\nvda.txt
```

Everything NVDA said is in `<WorkDirectory>\speech.txt`. The run adds an
idea called "Lamp" to the scratch project; running it again on the same
project is fine.

Last run: 2026-11-24, Windows 11, app on jethaForge `085e26f`, harness at
jethaForge `eb23fce`: 26 passed, 0 failed, 1 known gap.

The known gap: a text field does not say its name. NVDA says "edit, blank"
for the Ledger's "New idea" field, because the shell's `TextField` gives
its input no accessible name. Reported to the jethaForge lane; the step
will report when it starts passing.

What the first runs found and Byron fixed: after a shortcut swapped the
editor for another panel, nothing had the focus and every later shortcut
was dead. The focus now goes to the workspace on a panel change, and to
the idea field when the Ledger opens.

Seen and not fixed: the "Scene saved" toast is read again, several times,
when the panel changes after a save. That is the shell's toast region.
