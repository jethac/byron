# Writing with Byron

**Status note (2026-10-10):** Byron is still being delivered and verified — the
combined packaged workflow check has not finished yet. This guide describes the
controls that exist in the current desktop build today; it is not a claim that
everything in the product design ships. For building and launching the
development app on Linux, see [Development](../README.md#development) in the
README.

Byron is a local writing desk for a fix-it you write yourself. Each project
folder keeps its prose and canon together; the reference and your fix-it live
in separate folders. Writing works fully without
a model, an account, or a network.

Everything lives in seven panels: **Desk** (writing), **Map** (plans), **Canon**
(reference records and divergence review), **Ledger** (threads and plot
bunnies), **Queue** (continuity findings and reviews), **Kits** (export, import,
publish, checkpoints), and **Providers** (optional model assistance).

Positions are written `book.chapter.scene`, for example `1.2.0`.

## 1. Start a project

On the launch screen:

1. In **Series path**, choose a new empty folder (or use **Browse…**), for
   example `/home/writer/reference.byron`.
2. In **Series title**, name your project.
3. In **Series kind**, pick **Reference canon** for the project that records
   the source material, or **Original series** for a story with no separate
   reference. The third option, **Fix-it fork**, creates a standalone fix-it
   without a linked reference. For reference comparisons and recorded divergences,
   use the reference-to-fix-it fork workflow in section 3 instead.
4. Click **Create**. Next time, click **Open** on the same folder.

After restarting the app, use **Open** to reopen your saved project folder.

## 2. Record the source canon (Canon panel)

Record what the source actually establishes — nothing more. If the source does
not say, leave it unknown instead of filling the gap.

1. Under **Entities**, enter an **Entity name**, pick an **Entity kind**
   (Character, Place, Object, Faction, Concept, Rule), optionally add
   **Entity notes (author only)**, and click **Add entity**.
2. With an entity selected, add its **Aliases**: an **Alias name**, the
   position it is **known from** (for example `1.1.0`), an optional **known
   until** (blank = always), and an optional **register** ("formal, pet
   name…"). Click **Add alias**.
3. Add **Facts** about the selected entity:
   - **Fact predicate** — what the fact says, for example a relationship or
     an event.
   - **Fact object kind** — **Literal text** or **Another entity**.
   - **Fact true from** (blank = revealed at) and **Fact true until** (blank =
     still true) — when the fact is actually true in the story.
   - **Fact revealed at** — the position where the story first reveals it.
     A fact can be true long before the reader learns it.
   - **Fact provenance** — **Authored (my own claim)** or **Imported from a
     source**; for imported facts, name the **Fact source** (book, episode,
     document…).
   - **Fact note (source)** — your citation or source note.
   - **Fact confidence** — **Asserted**, **Proposed**, or **Disputed**.
   - **Known by (in-world)** — tick which characters know the fact.
   - **Fact when (in-world)** — an optional in-world date.
4. Click **Add fact**. Facts and aliases keep their identity when edited.

Use the **Reader-position preview** (preview book/chapter/scene) to see exactly
what a reader knows at a given chapter: only aliases known and facts revealed
by then are shown. This is the same view your exported kits use.

## 3. Fork the reference into your fix-it

When you are ready to write your own version:

1. Click **Fork to fix_it** (top right, or Project menu → **Fork to fix_it…**).
2. Choose a **Fork path** (a new empty folder) and a **Fork title**, then click
   **Fork**.

The fork keeps every canon ID and the recorded provenance, and the original
reference project stays untouched on disk. Divergence review compares with
that reference; checkpoint restore uses the open project's own history.
If the scene has unsaved changes, Byron asks first
(**Discard and continue** / **Keep editing**).

## 4. Write (Desk panel)

1. In **Scenes**, enter a **New scene title** and its book/chapter/scene
   numbers (positive numbers, for example 1, 1, 1) and click **Add scene**.
2. Click a scene to open it and type in the **Scene text** area.
3. Save with **Save** or **Ctrl+S**. The save indicator next to the title shows
   **Saved**, **Unsaved changes**, **Saving…**, or **Save failed**. A failed
   save keeps your text and shows the reason; try again.
4. Switching scenes, closing the project, or closing the window with unsaved
   changes always asks first — nothing discards a draft silently.

To bring in existing writing, use Kits → **Import manuscript** (a folder of
sorted Markdown files, one chapter per file).

## 5. Review intentional divergences (Canon panel, bottom)

In a fix-it fork, the **Divergences from reference** section compares your
canon against the reference it forked from:

1. Click **Compare with reference**. Rows are grouped into **Changed vs
   reference**, **Added in fix-it**, **Removed from reference**, and
   **Unchanged**, each with clear **Reference** and **Fix-it** sides and their
   citations.
2. For each difference, write a **Decision reason** and click **Record as
   intentional** or **Record as unintentional**. A written reason is required;
   recording never changes canon.
3. If a fact changes after you recorded a decision, the decision is shown as
   stale — compare again and re-record.

## 6. Notebooks, bunnies and threads (Ledger and Desk)

- **Notebook** (Desk): use **Notebook quick note** and **To notebook** to keep
  free-floating notes. A notebook entry has no position and never affects
  continuity checks.
- **Bunnies** (Ledger): **Capture bunny** records an idea with **Bunny notes**
  but no position. Promote it with **Promote to thread** once you know where it
  lands — enter the landing position, for example `2.5.1`.
- **Threads** (Ledger): **Open thread** records a storyline with a title, its
  **Opens at** position (for example `1.2.0`), an optional **Max gap**
  (chapters), a **Load-bearing** flag, notes, and the entities it mentions.
  Edit threads with **Edit thread** → **Save thread**. Settle an open thread
  with **Mark paid** (an optional **Paid at** position, for example `1.9.0`) or
  **Drop thread**. Settled threads move under **Paid and dropped**; their
  recorded payoff dates are preserved.

## 7. Plan ahead (Map panel) and mark the text (Desk)

**Map** holds your plan tree. **Add plan node** records a labelled plan with a
parent, an order, a status (Planned, Drafted, Written, Cut), a span (**Plan
span from**, for example `1.1.0`, and an optional **Plan span until** — blank =
open-ended), and a **Plan summary**. In the node editor you can explicitly
link **Plan threads**, **Facts to establish**, and **Facts to plant** by
ticking them. **Add voice phase** records a character's voice for a stretch of
story (**Voice from**/**Voice until**). Editing a node keeps everything the
form does not show.

While writing, the Desk shows a **Plan context** section for the open scene:
the covering plan nodes with their summaries and linked facts.

**Mark a selection** (Desk): highlight prose in the editor, choose a **Marker
kind** (Foreshadow, Payoff, Motif, Wordplay, Meaningful name, Load-bearing,
Note), optionally add a **Marker note** and link a **Marker thread** or
**Marker fact**, then click **Add marker from selection**. The marker anchors
to exactly the highlighted text; unsaved changes are saved first, and a failed
save blocks the marker so anchors always match saved prose.

## 8. Review continuity (Queue panel)

Click **Run check** (Queue) or Check menu → **Run continuity check**. The check
is deterministic — it reads your structured canon, threads, and markers, not a
guess about your prose. Findings are grouped by severity (error, warning,
info) with their positions, the rule that fired (for example `early_reveal`,
`dropped_thread`, `overdue_payoff`, `missed_beat`), and a suggested fix where
one exists. Run it again after changes; the same finding keeps the same
identity.

Under **Pending review** you decide what happens to markers that need
reattaching: select the new prose in the **Reattach selection** area, optionally
change or remove the **Reattach thread link**/**Reattach fact link**, and click
**Reattach to selection**, or **Reject** the proposal. Links are kept unless
you change them.

## 9. Translator returns (Queue panel)

If you sent a **Reader kit** or **Translator kit** to a translator and they
sent back a notes file (JSONL), import it under **Translator returns**:

1. Choose the **Returns file** (type the path or use **Browse…**) and click
   **Import notes**.
2. Each note is listed with its target and a status: **target verified**,
   **target unverified (no evidence supplied)**, **target edited since
   export**, or **target missing — original target preserved**.
3. Decide each note with **Resolve** or **Reject**. Decided notes stay visible
   as history.

Importing notes never changes your prose or canon, and notes are never
re-exported to readers or translators.

## 10. Recovery and checkpoints (Desk and Kits)

If the app exits unexpectedly, unsaved typing is kept in a draft journal. On
reopening the scene, the Desk shows an **Unsaved draft recovered** banner with
**Restore draft** and **Discard draft** — nothing is restored or deleted
without your explicit choice, and saved prose is never replaced
automatically. Other scenes' pending drafts appear under **Recovered drafts**
in the Scenes list. If the journal cannot be read, the Desk says so; editing
continues either way.

**Checkpoints** (Kits, bottom) record your project's human-readable state
(Author archive + manuscript) in local history. Enter a **Checkpoint message**
and click **Checkpoint**; **Show pending changes** shows what would be
recorded. Restoring never rewrites the open project: click **Restore to new
folder…**, enter a **Destination folder** that is empty or new, then
**Restore here** — a new copy of the project is created from that checkpoint
and opened. (Recovery and checkpoint restore are staged functionality; final
combined verification is still in progress.)

## 11. Export kits and publish (Kits panel)

Your project folder holds saved prose, canon, and local checkpoint history in
its `.git` directory. An Author archive carries the saved project records and
prose; it does not carry that Git history or unsaved crash drafts. Keep the whole
project folder when you want to preserve its checkpoint history.

On Linux, crash drafts live separately in `$XDG_DATA_HOME/byron/drafts/`, or
`~/.local/share/byron/drafts/` when that variable is unset. Provider settings live
in `$XDG_CONFIG_HOME/com.jethac.byron/providers.json` (normally
`~/.config/com.jethac.byron/providers.json`); API keys live in the operating
system's Secret Service keychain. Moving a project or an Author archive does
not move those application settings, keys, or unsaved drafts.

- **Export kit** with **Kit scope**:
  - **Author archive** — your complete project for backup or moving between
    machines. Import it back with **Import kit**.
  - **Reader kit** / **Translator kit** — scoped exports for other people.
    Set a **Kit bound** to clip the kit at a position (`2` = whole chapter 2,
    `1.2.3` = before that scene, `1.2.3.4` = through stored chunk 4). The
    fourth number follows stored chunks: the chunker groups short paragraphs,
    so one chunk can contain several paragraphs. These
    kits never contain your notebooks, future canon, or proposed facts.
  A Reader/Translator kit cannot be imported over an open author project
  (Byron refuses it to protect your full prose); scoped kits are for separate
  copies, and translator observations come back through **Translator returns**.
- **Kit diff** compares two exported kits by their content IDs and lists what
  changed.
- **Publish** writes your manuscript for reading: **Markdown (lossless
  manuscript folder)**, **HTML (manuscript.html)**, or **DOCX
  (manuscript.docx)** into a **Publish destination** (a fresh directory;
  existing non-empty directories are never overwritten).

All of these work on the saved state: unsaved changes are saved first, and a
failed save stops the operation instead of exporting stale text.

## 12. Optional model assistance (Providers panel)

Assistance is optional; you never need it to write.

1. **Configured providers** → add a provider: **Provider name**, **Kind**
   (OpenAI-compatible endpoint or Ollama (/v1)), **Endpoint URL**, **Model**.
   An API **Key value** is stored in the operating system keychain and is never
   displayed again.
2. **Bindings** assign a provider, model, and token budget to the **Ask**,
   **Critique**, and **Extraction** roles.
3. Under **Assistance**, pick an **Operation** — **Ask the canon** (a question
   plus a position), **Critique a scene**, or **Extract facts** (a scene) — and
   click **Prepare request**.
4. The preview shows the exact context that would be sent. Only clicking
   **Send to …** performs a request; **Cancel request** aborts a running one.
5. Responses land in **Scratch** and nowhere else — never your prose, never
   your canon. For Ask/Critique you can edit the response text and click
   **Save note to notebook**; what you save is your own edited note. For
   Extract, each suggested fact is listed with **Accept**/**Reject**;
   accepting stores it as a **proposed** fact with extracted provenance —
   review it in the Canon panel before asserting it.

## Limitations

Honest boundaries of the current build, so nothing here oversells:

- The Map is a text plan tree. Graphical thread lines, zoom, and collapse are
  planned, not present.
- Planning, synopsising, and drafting are manual. Byron does not draft prose,
  generate plans, or backfill canon on its own, and there is no automatic
  extraction running in the background — extraction only happens when you
  explicitly send a request (section 12).
- The review queue is mouse-driven; there is no keyboard-only queue flow yet.
- Crash recovery and checkpoint restore are staged and still under final
  verification (see the status note at the top).
- The development-status note above is the accurate scope statement: several
  further items in the product design remain future work.
