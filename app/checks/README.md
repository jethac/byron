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

A field on another panel is checked by starting the app on that panel:
add `'--panel', 'notebook'` (or `canon`, `ledger`, `kits`, `checkpoints`,
`returns`: the name after `go.` in the Go menu's commands) to `-Arguments`,
name the field in `-EditName`, and leave `-ComposingLike` out, because the
status-bar item follows the scene editor only. `--panel` exists for these
checks.

Last run: 2026-11-24, Windows 11, Byron main `8a43b5c`, app on jethaForge
`72e41e1` (Slint `688a805`), harness from jethaForge main `50e535a` (the
same harness files as `72e41e1`):

| Field | Google Japanese Input | Microsoft's Japanese IME |
| --- | --- | --- |
| `Scene text` (the Desk's editor) | 23 passed, 0 failed | 18 passed, 0 failed |
| `New note` (`--panel notebook`) | 15 passed, 0 failed | 12 passed, 0 failed |
| `Name the reader learns` (`--panel canon`) | 15 passed, 0 failed | 12 passed, 0 failed |

The two panel fields were run on the build that adds `--panel`. In a
one-line field the Enter that commits a composition does not also submit
the field: the note was not kept and the text stayed in the field.

For Microsoft's IME (`-JapaneseIme Microsoft` added to the command above)
the harness makes it the only Japanese input method for the run and puts
the user's list back, which it checks. Its candidate list is not checked:
that IME draws it where the harness cannot find it. In a one-line field
the harness also does not check where Google's list opens ("the text is
empty or ends a line").

The run before it, on jethaForge `085e26f` (Slint `53d838e`), was 21 passed,
1 failed: the candidate list did not open straight after switching to
Japanese. That was a Slint bug (Windows forgets the IME's candidate position
on a layout switch) and is fixed from Slint `3818b09`.

## Screen reader

`byron-nvda.psd1` is the steps file for the harness's `Test-Nvda.ps1`. It
runs Byron under NVDA (a portable copy with no synthesiser; nothing is
heard), presses real keys, and checks what NVDA says: the panel a shortcut
brings up, the scene editor, a typed character, a save, the Ledger and
catching an idea, the notebook and keeping a note, Canon's text fields and
the reader preview, the command palette, running the continuity check from
it, and a menu button.

```powershell
$env:UI_HARNESS_LANE = 'byron'
& <jethaforge>\tools\ui-harness\Test-Nvda.ps1 `
    -Exe D:\build-cache\byron-slint-target\debug\byron-studio.exe `
    -Arguments @('--open', 'D:\build\byron-harness\st\selftest.byron', '--scene', 'Arrival', '--journal', 'D:\build\byron-harness\nvda-journal') `
    -Steps app\checks\byron-nvda.psd1 -WorkDirectory D:\build\byron-harness\nvda -ReportPath D:\build\byron-harness\nvda.txt
```

The NVDA steps open `moved.byron`, the project the self-test ends on: it is
the one with threads and a shared scene, so Story Lines has beats to read.
From Git Bash, clear `PSModulePath` (`PSModulePath= powershell ...`), or the
harness cannot load `Import-PowerShellDataFile`.

Last run: 2026-11-26, a quiet machine (the Housecat lane paused, no builds),
release build of Byron main `ecb5e13`, harness from jethaForge main `9ba4f5f`:

| Check | Result |
|---|---|
| IME `Scene text`, Google Japanese Input | 23 passed, 0 failed |
| IME `Scene text`, Microsoft's IME | 18 passed, 0 failed |
| IME `New note` (`--panel notebook`), Google | 15 passed, 0 failed |
| IME `New note`, Microsoft | 12 passed, 0 failed |
| NVDA, with Story Lines and its second window | 62 passed, 0 failed |

Story Lines' own window (B-49) passes the harness's foreground guard as it
is: the guard checks that the foreground window belongs to the app's
process, and the new window takes the foreground when it opens. In it the
map says "Story Lines, list" and its beat, arrows read beats, and Alt+F4
returns to the main window ("Story Lines is back in the main window only").
The first runs failed four Story Lines steps on the test data, not the app:
`selftest.byron` has no threads, and the steps expected the word "Chapter"
where Byron's labels say "ch 1".

Everything NVDA said is in `<WorkDirectory>\speech.txt`. The run adds an
idea called "Lamp" and a note "Tide" to the scratch project; running it
again on the same project is fine.

Last run: 2026-11-24, Windows 11, harness from jethaForge main `50e535a`:

- Byron main `8a43b5c` with the steps as they were: 27 passed, 0 failed.
- With the notebook and Canon steps added: 47 passed, 0 failed, on two
  runs in a row, no known gaps.
- One run between those two failed a step and is recorded here as the
  rule asks: "the field says its name" sent Tab and Shift+Tab together in
  the Ledger; NVDA's log shows it received both keys, 63 ms apart, and it
  spoke neither focus move. Each key is now its own step with its own
  expectation. The same run stopped at a `Focus` step on a text field: the
  harness finds a jethaForge `TextField` by name as its label, which
  cannot take the focus. Canon's fields are reached with Tab instead, so
  those steps count Tab stops and need updating when the form changes.

Text fields say their names ("New idea"); on `085e26f` they were read as
"edit, blank", which jethaForge fixed in `86fa16e`.

Story Lines steps (Ctrl+0, Right, Down, Enter opens the scene) were
added on 2026-11-25 and have not been run yet: the machine was busy.

Seen and not fixed: Tab from the notebook's field, when "Keep note" is
disabled and there are no notes, lands on a stop NVDA reads as the window
("Byron, window"). Shift+Tab comes back.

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
