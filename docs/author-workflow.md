# The author workflow (#92), scripted

On 2026-10-11 the author workflow agreed in
[#92](https://github.com/jethac/byron/issues/92) was checked by hand on the
former Linux AppImage. It is now a mode of the desktop app, so it can be
repeated on every build:

```sh
byron-studio --workflow <empty folder>
scripts/selftest-artifact.sh <unpacked release folder> <out> --workflow
```

It drives the real window through one continuous piece of work. At each step
it checks the files on disk, not only what the window shows:

1. A reference project with two scenes.
2. Source canon recorded with citations (Canon, Ctrl+4).
3. The reference closed, and every one of its files fingerprinted (size and
   hash).
4. A fix-it fork that remembers its source and copies its canon. Compared
   with its source, nothing differs.
5. Unicode prose saved, closed and reopened. The text is byte-identical in
   the editor and on disk, as another reader of the folder sees it. It has
   leading and trailing spaces, a blank line, a tab, CJK, an emoji, a ZWJ
   sequence and a combining accent.
6. A changed fact reviewed against its source, with the citation shown,
   and decided with a reason.
7. A private note in the notebook (Ctrl+7), typed with real key events.
8. A translator kit through chapter 1. It holds that chapter's prose byte
   for byte and nothing past it: no notebook note, no citation, no
   divergence reason.
9. A second kit after an edit, and the kit diff names exactly that scene.
10. Markdown, HTML and DOCX published. Each holds the prose and no note; the
    HTML keeps whitespace.
11. Two checkpoints, and the first restored into a new copy. The copy has the
    old text; the project keeps the new.
12. The reference's files, fingerprinted again, are identical to step 3.

The run writes `report.txt`, `evidence.txt` (the fingerprints, the sizes of
what was published, the build and platform) and a screenshot per step into
the folder. It keeps its projects, journal, settings and keys there; nothing
of the author's is read or written. The run stops at the first failure,
because each step builds on the one before.

The release workflow runs it on the unpacked archive for every platform it
builds, and keeps the report and evidence as the `author-workflow-<platform>`
artifact. Runs recorded in this repository are in
[`docs/evidence/author-workflow/`](evidence/author-workflow/).
