# What NVDA must say while Byron is driven from the keyboard.
# Run with jethaForge's tools\ui-harness\Test-Nvda.ps1; see README.md here.
# The app is started on the self-test's scratch project, scene "Arrival".
@{
    Steps = @(
        # Panels are brought up by shortcuts, so the focus does not move:
        # the panel says its own name.
        @{ Name = 'Ctrl+2 announces the Checkpoints panel'; Press = 'ctrl+2'; Expect = 'Checkpoints' }
        @{ Name = 'Ctrl+E goes back to the scene editor, which is announced'; Press = 'ctrl+e'; Expect = 'Scene text', 'edit' }

        # The Desk.
        @{ Name = 'a typed character is echoed'; Type = 'q'; Expect = 'q' }
        @{ Name = 'saving with Ctrl+S is announced'; Press = 'ctrl+s'; Expect = 'Scene saved' }
        @{ Name = 'the character is deleted and the scene saved again'; Press = 'backspace', 'ctrl+s'; Expect = 'Scene saved' }

        # The Ledger: one shortcut, then type the idea.
        @{ Name = 'Ctrl+6 announces the Ledger with its counts and lands in a text field'; Press = 'ctrl+6'; Expect = 'Ledger', 'idea', 'open', 'edit' }
        # One key to a step: two keys sent together can both be handled
        # before the screen reader is told of the first move.
        @{ Name = 'Tab moves on to the notes field'; Press = 'tab'; Expect = 'Notes', 'edit' }
        @{ Name = 'Shift+Tab comes back, and the field says its name'; Press = 'shift+tab'; Expect = 'New idea', 'edit' }
        @{ Name = 'typing an idea is echoed'; Type = 'Lamp'; Expect = 'p' }
        @{ Name = 'Enter keeps the idea and says so, with the new counts'; Press = 'enter'; Expect = 'Idea kept', 'idea' }

        # The notebook: one shortcut, then type the note.
        @{ Name = 'Ctrl+7 announces the notebook with its count and lands in a text field'; Press = 'ctrl+7'; Expect = 'Notebook', 'note', 'edit' }
        @{ Name = 'Tab leaves the note field'; Press = 'tab' }
        @{ Name = 'Shift+Tab comes back, and the field says its name'; Press = 'shift+tab'; Expect = 'New note', 'edit' }
        @{ Name = 'typing a note is echoed'; Type = 'Tide'; Expect = 'e' }
        @{ Name = 'Enter keeps the note and says so, with the count'; Press = 'enter'; Expect = 'Note kept', 'note' }

        # Canon: its fields say their names, and the reader preview says
        # what it found. The fields are reached with Tab, so the counts
        # follow the form: Canon's first three stops are the new-scene
        # fields beside it.
        @{ Name = 'Ctrl+4 announces Canon'; Press = 'ctrl+4'; Expect = 'Canon' }
        @{ Name = 'Tab reaches the entity field, which says its name'; Press = 'tab'; Times = 4; Expect = 'New entity', 'edit' }
        @{ Name = 'Tab reaches the end of a fact, which says its name'; Press = 'tab'; Times = 7; Expect = 'True until', 'edit' }
        @{ Name = 'Tab reaches the name field, which says its name'; Press = 'tab'; Times = 8; Expect = 'Name the reader learns', 'edit' }
        @{ Name = 'Tab reaches the preview field, which says its name'; Press = 'tab'; Times = 3; Expect = 'What does a reader know at', 'edit' }
        @{ Name = 'Enter in the preview field says what a reader knows there'; Press = 'enter'; Expect = 'A reader at 1.1.1 knows', 'facts' }

        # The command palette and a registry action.
        @{ Name = 'the palette is announced as a dialog'; Press = 'ctrl+k'; Expect = 'Command palette', 'dialog', 'Search commands', 'edit' }
        @{ Name = 'typing in the palette is echoed'; Type = 'continuity'; Expect = 'y' }
        @{ Name = 'the highlighted action is read'; Press = 'down'; Expect = 'Check continuity' }
        @{ Name = 'Enter runs it and the result is said in a line'; Press = 'enter'; Expect = 'Check continuity', 'findings' }

        # Back to writing.
        @{ Name = 'Ctrl+1 returns to the Desk and the editor'; Press = 'ctrl+1'; Expect = 'Desk', 'Scene text', 'edit' }

        # Story Lines (B-33): the map has the focus, arrows read the beats
        # in story words, and Enter opens the scene on the Desk.
        @{ Name = 'Ctrl+0 announces Story Lines with its counts'; Press = 'ctrl+0'; Expect = 'Story Lines', 'threads' }
        @{ Name = 'Right reads the next beat on the thread'; Press = 'right'; Expect = 'The keeper knows' }
        @{ Name = 'the map uses story words only'; Press = 'down'; Absent = 'station', 'track', 'railway' }
        @{ Name = 'Enter opens the beat''s scene on the Desk and says so'; Press = 'enter'; Expect = 'Opened', 'on the Desk' }

        # Story Lines in its own window (B-49): opened from the palette, the
        # new window takes the keyboard and says what it is; its map reads
        # the beats; closing it returns to the main window.
        @{ Name = 'the palette finds the second-screen command'; Press = 'ctrl+k'; Expect = 'Command palette' }
        @{ Name = 'typing narrows to it'; Type = 'other screen'; Expect = 'n' }
        @{ Name = 'Enter opens Story Lines in its own window, which says its name'; Press = 'enter'; Expect = 'Story Lines' }
        @{ Name = 'Up in the window moves to the other thread and reads its beat'; Press = 'up'; Expect = 'The keeper knows' }
        @{ Name = 'Alt+F4 closes the window and the main window is back'; Press = 'alt+f4'; Expect = 'Byron' }
        @{ Name = 'a menu button is announced'; Focus = 'Actions'; Expect = 'Actions', 'button' }
    )
}
