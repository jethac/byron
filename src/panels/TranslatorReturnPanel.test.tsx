/**
 * TranslatorReturnPanel behavior (#98): visible pending/decided notes with
 * derived target statuses, explicit resolve/reject, file import behind the
 * confirmed-save guard with visible errors that keep the typed path, and
 * report notices. The store's generation guard covers deferred responses;
 * here the visible outcomes are pinned.
 */
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { TranslatorReturnPanel } from "./TranslatorReturnPanel";
import { useProjectStore } from "../stores/projectStore";
import { useEditorStore } from "../stores/editorStore";
import { useTranslatorReturnStore } from "../stores/translatorReturnStore";
import { setApi } from "../stores/apiHolder";
import { apiWith } from "../lib/ipc";
import {
  resetTranslatorApi,
  setTranslatorApi,
} from "../lib/translatorReturnApi";
import {
  TranslatorReturnApi,
  type TranslatorNoteView,
} from "../lib/translatorReturnApi";
import {
  resetProjectStore,
  emptySnapshot,
  fakeInvoke,
  makeScene,
  type FakeResponder,
} from "../test/fixtures";
import type { ProjectSnapshot as Snapshot } from "@contract/snapshot";

function view(
  partial: Partial<TranslatorNoteView> & { id: string; note?: string },
): TranslatorNoteView {
  return {
    proposal_id: `translator_note:${partial.id}`,
    record: {
      note_id: partial.id,
      target_kind: "fact",
      target_id: "fact-status",
      note: partial.note ?? `note ${partial.id}`,
      source: partial.record?.source ?? null,
      expect: partial.record?.expect ?? null,
      format_version: 1,
    },
    decision: partial.decision ?? null,
    target_status: partial.target_status ?? "verified",
  };
}

function withScene(text: string): Snapshot {
  return emptySnapshot({
    scenes: [
      makeScene({
        id: "S1",
        position: { book: 1, chapter: 1, scene: 1 },
        title: "One",
        text,
      }),
    ],
  });
}

function defaultResponder(): FakeResponder {
  return (cmd, args) => {
    if (cmd === "list_translator_notes") {
      return [
        view({ id: "tn-1", target_status: "verified" }),
        view({ id: "tn-2", target_status: "edited", note: "edited note" }),
        view({ id: "tn-3", target_status: "missing" }),
        view({ id: "tn-4", target_status: "unverified" }),
        view({ id: "tn-5", target_status: "verified", decision: "rejected" }),
      ];
    }
    if (cmd === "decide_translator_note") return withScene("Saved prose.");
    if (cmd === "import_translator_notes") {
      return {
        report: { total: 2, imported: 1, duplicates: 1 },
        snapshot: withScene("Saved prose."),
      };
    }
    // The persisted save echoes the submitted text, like the real backend.
    if (cmd === "save_scene")
      return withScene(
        String((args as { text?: string }).text ?? "Saved prose."),
      );
    return withScene("Saved prose.");
  };
}

function setup(responder: FakeResponder = defaultResponder()) {
  const { fn, calls } = fakeInvoke(responder);
  setTranslatorApi(new TranslatorReturnApi(fn));
  // The confirmed-save guard saves through the generic editor api, exactly
  // like the Kits panel: both seams are bound to the same fake invoke.
  setApi(apiWith(fn));
  useProjectStore.getState().hydrate(withScene("Saved prose."));
  return { calls };
}

beforeEach(() => {
  useEditorStore.getState().reset();
  resetProjectStore();
  resetTranslatorApi();
  useTranslatorReturnStore.setState({
    notes: null,
    status: "idle",
    error: null,
    working: false,
    lastReport: null,
  });
});

describe("TranslatorReturnPanel display", () => {
  it("lists pending notes with their text, target and derived status", async () => {
    setup();
    render(<TranslatorReturnPanel />);
    await screen.findByText(/note tn-1/);
    expect(screen.getByText(/edited note/)).toBeTruthy();
    expect(screen.getAllByText(/fact-status/).length).toBeGreaterThan(0);
    expect(screen.getByText(/target edited since export/i)).toBeTruthy();
    expect(screen.getByText(/target missing/i)).toBeTruthy();
    expect(screen.getByText(/target unverified/i)).toBeTruthy();
  });

  it("keeps decided notes visible as history, separated from pending", async () => {
    setup();
    render(<TranslatorReturnPanel />);
    await screen.findByText(/note tn-1/);
    expect(screen.getByText(/decision: rejected/i)).toBeTruthy();
  });

  it("distinguishes notes from other queue content by scoped rendering", async () => {
    setup();
    render(<TranslatorReturnPanel />);
    await screen.findByText(/note tn-1/);
    // The panel never dumps raw payload JSON for translator notes.
    expect(screen.queryByText(/"note_id"/)).toBeNull();
  });
});

describe("TranslatorReturnPanel decisions", () => {
  it("resolves a pending note through the bound typed command", async () => {
    const { calls } = setup();
    render(<TranslatorReturnPanel />);
    await screen.findByText(/note tn-1/);
    fireEvent.click(screen.getByRole("button", { name: /resolve tn-1/i }));
    await waitFor(() =>
      expect(calls.some((c) => c.cmd === "decide_translator_note")).toBe(true),
    );
    const call = calls.find((c) => c.cmd === "decide_translator_note");
    expect(call?.args).toEqual({
      id: "translator_note:tn-1",
      decision: "resolve",
      project_path: "/tmp/test-series.byron",
    });
  });

  it("surfaces a refused decision as a visible alert", async () => {
    setup((cmd) => {
      if (cmd === "list_translator_notes") return [view({ id: "tn-1" })];
      if (cmd === "decide_translator_note")
        return Promise.reject("translator note is not pending");
      return withScene("Saved prose.");
    });
    render(<TranslatorReturnPanel />);
    await screen.findByText(/note tn-1/);
    fireEvent.click(screen.getByRole("button", { name: /resolve tn-1/i }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toMatch(/not pending/);
  });
});

describe("TranslatorReturnPanel corrective regressions (#98)", () => {
  it("keeps a failed import visible with a usable retry when it overtakes the initial load", async () => {
    let resolveList!: (value: unknown) => void;
    setup((cmd) => {
      if (cmd === "list_translator_notes") {
        return new Promise((done) => {
          resolveList = done;
        });
      }
      if (cmd === "import_translator_notes")
        return Promise.reject("line 3 is not valid JSON");
      return withScene("Saved prose.");
    });
    render(<TranslatorReturnPanel />);
    // The import fails while the initial list load is still on the wire.
    fireEvent.change(screen.getByLabelText(/returns file/i), {
      target: { value: "/r.jsonl" },
    });
    fireEvent.click(screen.getByRole("button", { name: /^import notes$/i }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toMatch(/line 3/);
    // The initial load settles: the queue must not dead-end in "Loading notes…".
    resolveList([view({ id: "tn-1" })]);
    await screen.findByText(/note tn-1/);
    expect(screen.getByRole("alert").textContent).toMatch(/line 3/);
    expect(
      (
        screen.getByRole("button", {
          name: /refresh statuses/i,
        }) as HTMLButtonElement
      ).disabled,
    ).toBe(false);
    expect(
      (
        screen.getByRole("button", {
          name: /^import notes$/i,
        }) as HTMLButtonElement
      ).disabled,
    ).toBe(false);
  });

  it("clears an old import error after a successful decision", async () => {
    setup((cmd) => {
      if (cmd === "list_translator_notes") return [view({ id: "tn-1" })];
      if (cmd === "save_scene") return Promise.reject("database is locked");
      if (cmd === "import_translator_notes") {
        return {
          report: { total: 1, imported: 1, duplicates: 0 },
          snapshot: withScene("Saved prose."),
        };
      }
      if (cmd === "decide_translator_note") return withScene("Saved prose.");
      return withScene("Saved prose.");
    });
    useEditorStore
      .getState()
      .openScene({ id: "S1", title: "One", text: "Saved prose." });
    useEditorStore.getState().edit("Saved prose. New ending.");
    render(<TranslatorReturnPanel />);
    await screen.findByText(/note tn-1/);
    fireEvent.change(screen.getByLabelText(/returns file/i), {
      target: { value: "/r.jsonl" },
    });
    fireEvent.click(screen.getByRole("button", { name: /^import notes$/i }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toMatch(/save failed|locked/i);
    // A successful resolve must clear the stale local error (M4).
    fireEvent.click(screen.getByRole("button", { name: /resolve tn-1/i }));
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  });
});

describe("TranslatorReturnPanel import", () => {
  it("imports through the typed command with the project binding and shows the report", async () => {
    const { calls } = setup();
    render(<TranslatorReturnPanel />);
    await screen.findByText(/note tn-1/);
    fireEvent.change(screen.getByLabelText(/returns file/i), {
      target: { value: "/home/writer/translator-returns.jsonl" },
    });
    fireEvent.click(screen.getByRole("button", { name: /^import notes$/i }));
    await waitFor(() =>
      expect(screen.getByText(/imported 1 new note/i)).toBeTruthy(),
    );
    expect(
      calls.find((c) => c.cmd === "import_translator_notes")?.args,
    ).toEqual({
      path: "/home/writer/translator-returns.jsonl",
      project_path: "/tmp/test-series.byron",
    });
  });

  it("saves unsaved prose before importing (confirmed-save guard)", async () => {
    const { calls } = setup();
    useEditorStore
      .getState()
      .openScene({ id: "S1", title: "One", text: "Saved prose." });
    useEditorStore.getState().edit("Saved prose. New ending.");
    render(<TranslatorReturnPanel />);
    await screen.findByText(/note tn-1/);
    fireEvent.change(screen.getByLabelText(/returns file/i), {
      target: { value: "/r.jsonl" },
    });
    fireEvent.click(screen.getByRole("button", { name: /^import notes$/i }));
    await waitFor(() =>
      expect(calls.some((c) => c.cmd === "import_translator_notes")).toBe(true),
    );
    const guarded = calls.filter((c) => c.cmd !== "list_translator_notes");
    expect(guarded[0]).toEqual({
      cmd: "save_scene",
      args: { id: "S1", text: "Saved prose. New ending." },
    });
  });

  it("shows a failed import as a visible error and keeps the typed path", async () => {
    setup((cmd) => {
      if (cmd === "list_translator_notes") return [];
      if (cmd === "import_translator_notes") {
        return Promise.reject(
          "note id tn-1 conflicts with the already-imported proposal",
        );
      }
      return withScene("Saved prose.");
    });
    render(<TranslatorReturnPanel />);
    await waitFor(() =>
      expect(useTranslatorReturnStore.getState().status).toBe("ready"),
    );
    fireEvent.change(screen.getByLabelText(/returns file/i), {
      target: { value: "/r.jsonl" },
    });
    fireEvent.click(screen.getByRole("button", { name: /^import notes$/i }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toMatch(/conflicts/);
    expect(
      (screen.getByLabelText(/returns file/i) as HTMLInputElement).value,
    ).toBe("/r.jsonl");
  });

  it("shows nothing stale after the project switches under a deferred import", async () => {
    let resolveImport!: (value: unknown) => void;
    setup((cmd) => {
      if (cmd === "list_translator_notes") return [];
      if (cmd === "import_translator_notes") {
        return new Promise((done) => {
          resolveImport = done;
        });
      }
      return withScene("Saved prose.");
    });
    render(<TranslatorReturnPanel />);
    await waitFor(() =>
      expect(useTranslatorReturnStore.getState().status).toBe("ready"),
    );
    fireEvent.change(screen.getByLabelText(/returns file/i), {
      target: { value: "/r.jsonl" },
    });
    fireEvent.click(screen.getByRole("button", { name: /^import notes$/i }));
    await waitFor(() =>
      expect(useTranslatorReturnStore.getState().working).toBe(true),
    );
    // The author opens a different project while the import is on the wire.
    useProjectStore.getState().hydrate(
      emptySnapshot({
        project: {
          path: "/tmp/other.byron",
          title: "Other",
          kind: "original",
          source_path: null,
        },
      }),
    );
    resolveImport({
      report: { total: 1, imported: 1, duplicates: 0 },
      snapshot: withScene("Saved prose."),
    });
    await waitFor(() =>
      expect(useTranslatorReturnStore.getState().working).toBe(false),
    );
    expect(useTranslatorReturnStore.getState().lastReport).toBeNull();
    expect(useProjectStore.getState().snapshot?.project.path).toBe(
      "/tmp/other.byron",
    );
    expect(screen.queryByText(/imported 1 new note/i)).toBeNull();
  });
});
