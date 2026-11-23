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
        @{ Name = 'the field says its name'; Press = 'tab', 'shift+tab'; Expect = 'New idea'; KnownGap = 'jethaForge TextField gives its input no accessible name, so NVDA says "edit, blank" for every text field' }
        @{ Name = 'typing an idea is echoed'; Type = 'Lamp'; Expect = 'p' }
        @{ Name = 'Enter keeps the idea and says so, with the new counts'; Press = 'enter'; Expect = 'Idea kept', 'idea' }

        # The command palette and a registry action.
        @{ Name = 'the palette is announced as a dialog'; Press = 'ctrl+k'; Expect = 'Command palette', 'dialog', 'Search commands', 'edit' }
        @{ Name = 'typing in the palette is echoed'; Type = 'continuity'; Expect = 'y' }
        @{ Name = 'the highlighted action is read'; Press = 'down'; Expect = 'Check continuity' }
        @{ Name = 'Enter runs it and the result is said in a line'; Press = 'enter'; Expect = 'Check continuity', 'findings' }

        # Back to writing.
        @{ Name = 'Ctrl+1 returns to the Desk and the editor'; Press = 'ctrl+1'; Expect = 'Desk', 'Scene text', 'edit' }
        @{ Name = 'a menu button is announced'; Focus = 'Actions'; Expect = 'Actions', 'button' }
    )
}
