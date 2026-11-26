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

        # The Ledger: one shortcut, then type the idea and inspect the thread edit form.
        @{ Name = 'Ctrl+6 announces the Ledger with its counts and lands in a text field'; Press = 'ctrl+6'; Expect = 'Ledger', 'idea', 'open', 'edit' }
        # One key to a step: two keys sent together can both be handled
        # before the screen reader is told of the first move.
        @{ Name = 'Tab moves on to the notes field'; Press = 'tab'; Expect = 'Notes', 'edit' }
        @{ Name = 'Shift+Tab comes back, and the field says its name'; Press = 'shift+tab'; Expect = 'New idea', 'edit' }
        @{ Name = 'typing an idea is echoed'; Type = 'Lamp'; Expect = 'p' }
        @{ Name = 'Enter keeps the idea and says so, with the new counts'; Press = 'enter'; Expect = 'Idea kept', 'idea' }
        @{ Name = 'selecting the new idea opens the thread edit form'; Focus = 'Lamp, Idea'; Press = 'space'; Expect = 'Lamp, Idea' }
        @{ Name = 'thread edit Title field says its name'; Focus = 'Title'; ControlType = 'Edit'; Expect = 'Title', 'edit' }
        @{ Name = 'thread edit Notes field says its name'; Focus = 'Notes (author only)'; ControlType = 'Edit'; Expect = 'Notes (author only)', 'edit' }
        @{ Name = 'load-bearing checkbox says its name'; Focus = 'The plot rests on it (load-bearing)'; Expect = 'load-bearing' }

        # The notebook: one shortcut, then type the note.
        @{ Name = 'Ctrl+7 announces the notebook with its count and lands in a text field'; Press = 'ctrl+7'; Expect = 'Notebook', 'note', 'edit' }
        @{ Name = 'Tab leaves the note field'; Press = 'tab' }
        @{ Name = 'Shift+Tab comes back, and the field says its name'; Press = 'shift+tab'; Expect = 'New note', 'edit' }
        @{ Name = 'typing a note is echoed'; Type = 'Tide'; Expect = 'e' }
        @{ Name = 'Enter keeps the note and says so, with the count'; Press = 'enter'; Expect = 'Note kept', 'note' }

        # Canon (Wave 2 tabbed Master-Detail + Author | Reader at... scope):
        # focus controls by accessible name and ControlType rather than brittle Tab counts.
        @{ Name = 'Ctrl+4 announces Canon'; Press = 'ctrl+4'; Expect = 'Canon' }
        @{ Name = 'entity field says its name'; Focus = 'New entity'; ControlType = 'Edit'; Expect = 'New entity', 'edit' }
        @{ Name = 'fact end-position field says its name'; Focus = 'True until (optional)'; ControlType = 'Edit'; Expect = 'True until', 'edit' }
        @{ Name = 'switching to Names and Aliases sub-tab announces it'; Focus = 'Backfill'; Press = 'left', 'left'; Expect = 'Names & Aliases' }
        @{ Name = 'alias name field says its name'; Focus = 'Name the reader learns'; ControlType = 'Edit'; Expect = 'Name the reader learns', 'edit' }
        @{ Name = 'switching to Reader scope announces Reader preview'; Focus = 'Author'; Press = 'right'; Expect = 'Reader at' }
        @{ Name = 'preview position field says its name'; Focus = 'What does a reader know at (book.chapter.scene)'; ControlType = 'Edit'; Expect = 'What does a reader know at', 'edit' }
        @{ Name = 'Enter in the preview field says what a reader knows there'; Press = 'enter'; Expect = 'A reader at 1.1.1 knows', 'facts' }

        # Assist (Ctrl+Shift+A): preview-gated model assistance and operation switcher.
        @{ Name = 'Ctrl+Shift+A announces Assist'; Press = 'ctrl+shift+a'; Expect = 'Assist' }
        @{ Name = 'Assist question field says its name'; Focus = 'Question for the canon'; ControlType = 'Edit'; Expect = 'Question for the canon', 'edit' }
        @{ Name = 'Assist position field says its name'; Focus = 'As of position'; ControlType = 'Edit'; Expect = 'As of position', 'edit' }
        @{ Name = 'Assist operation tabs respond to arrow keys'; Focus = 'Ask'; Press = 'right'; Expect = 'Critique' }

        # The command palette and a registry action.
        @{ Name = 'the palette is announced as a dialog'; Press = 'ctrl+k'; Expect = 'Command palette', 'dialog', 'Search commands', 'edit' }
        @{ Name = 'typing in the palette is echoed'; Type = 'continuity'; Expect = 'y' }
        @{ Name = 'the highlighted action is read'; Press = 'down'; Expect = 'Check continuity' }
        @{ Name = 'Enter runs it and the result is said in a line'; Press = 'enter'; Expect = 'Check continuity', 'findings' }

        # Back to writing, plus Desk marker bar and thread/fact link pickers.
        @{ Name = 'Ctrl+1 returns to the Desk and the editor'; Press = 'ctrl+1'; Expect = 'Desk', 'Scene text', 'edit' }
        @{ Name = 'Ctrl+M opens the contextual marker bar'; Press = 'ctrl+m' }
        @{ Name = 'marker note field says its name'; Focus = 'Why (your note)'; ControlType = 'Edit'; Expect = 'Why (your note)', 'edit' }
        @{ Name = 'marker thread link picker says its name'; Focus = 'For the thread'; ControlType = 'ComboBox'; Expect = 'For the thread' }
        @{ Name = 'marker fact link picker says its name'; Focus = 'Resting on the fact'; ControlType = 'ComboBox'; Expect = 'Resting on the fact' }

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
