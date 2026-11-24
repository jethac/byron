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

Last run: 2026-11-24, Windows 11, app on jethaForge `72e41e1` (Slint
`688a805`), harness from jethaForge main `72e41e1`:

- Google Japanese Input: 23 passed, 0 failed.
- Microsoft's Japanese IME (`-JapaneseIme Microsoft` added to the command
  above): 18 passed, 0 failed. The harness makes Microsoft's the only
  Japanese input method for the run and puts the user's list back, which
  it checks. Its candidate list is not checked: that IME draws it where
  the harness cannot find it.

The run before it, on jethaForge `085e26f` (Slint `53d838e`), was 21 passed,
1 failed: the candidate list did not open straight after switching to
Japanese. That was a Slint bug (Windows forgets the IME's candidate position
on a layout switch) and is fixed from Slint `3818b09`.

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

Last run: 2026-11-24, Windows 11, app on jethaForge `72e41e1`, harness
from jethaForge main `72e41e1`: 27 passed, 0 failed, no known gaps. Text
fields now say their names ("New idea"); on `085e26f` they were read as
"edit, blank", which jethaForge fixed in `86fa16e`.

The harness stops if another window takes the foreground, so a run can end
early on a busy desktop ("the app under test is not in the foreground").
Run it again when the machine is quiet.

What the first runs found and Byron fixed: after a shortcut swapped the
editor for another panel, nothing had the focus and every later shortcut
was dead. The focus now goes to the workspace on a panel change, to the
idea field when the Ledger opens, and back to the scene editor on return
to the Desk.

Seen and not fixed: the "Scene saved" toast is read again, several times,
when the panel changes after a save. That is the shell's toast region.
