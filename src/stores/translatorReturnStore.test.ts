/**
 * Translator-return store (#98): the typed note list with derived target
 * statuses, imports and decisions — every async response bound to the
 * project it was started for. A response that arrives after a project
 * switch is dropped (the #95 async-generation ruling); the project store is
 * only hydrated by results that still belong to the open project.
 */
import { beforeEach, describe, expect, it } from "vitest";
import {
  resetTranslatorReturnStore,
  useTranslatorReturnStore,
} from "./translatorReturnStore";
import {
  resetTranslatorApi,
  setTranslatorApi,
} from "../lib/translatorReturnApi";
import {
  TranslatorReturnApi,
  type TranslatorNoteView,
} from "../lib/translatorReturnApi";
import { emptySnapshot, fakeInvoke, makeScene } from "../test/fixtures";
import { useProjectStore } from "./projectStore";
import type { ProjectSnapshot } from "@contract/snapshot";

function view(
  id: string,
  targetStatus: TranslatorNoteView["target_status"],
  decision: TranslatorNoteView["decision"] = null,
): TranslatorNoteView {
  return {
    proposal_id: `translator_note:${id}`,
    record: {
      note_id: id,
      target_kind: "fact",
      target_id: "fact-status",
      note: `note ${id}`,
      source: null,
      expect: null,
      format_version: 1,
    },
    decision,
    target_status: targetStatus,
  };
}

function series(path = "/tmp/series.byron"): ProjectSnapshot {
  return emptySnapshot({
    project: { path, title: "Series", kind: "original", source_path: null },
    scenes: [
      makeScene({
        id: "S1",
        position: { book: 1, chapter: 1, scene: 1 },
        title: "One",
      }),
    ],
  });
}

function hydrate(path = "/tmp/series.byron"): void {
  useProjectStore.getState().hydrate(series(path));
}

beforeEach(() => {
  resetTranslatorApi();
  resetTranslatorReturnStore();
  useProjectStore.setState({
    project: null,
    snapshot: null,
    status: "idle",
    error: null,
    mutating: false,
  });
});

describe("translatorReturnStore refresh", () => {
  it("loads the typed list bound to the open project", async () => {
    const { fn, calls } = fakeInvoke(() => [view("tn-1", "verified")]);
    setTranslatorApi(new TranslatorReturnApi(fn));
    hydrate();
    expect(await useTranslatorReturnStore.getState().refresh()).toBe(true);
    expect(calls[0]).toEqual({
      cmd: "list_translator_notes",
      args: { project_path: "/tmp/series.byron" },
    });
    const state = useTranslatorReturnStore.getState();
    expect(state.status).toBe("ready");
    expect(state.notes?.length).toBe(1);
    expect(state.notes?.[0]?.target_status).toBe("verified");
  });

  it("refuses to refresh without an open project and never calls IPC", async () => {
    const { fn, calls } = fakeInvoke(() => []);
    setTranslatorApi(new TranslatorReturnApi(fn));
    expect(await useTranslatorReturnStore.getState().refresh()).toBe(false);
    expect(calls).toHaveLength(0);
    expect(useTranslatorReturnStore.getState().error).toMatch(
      /open a project/i,
    );
  });

  it("surfaces a failed list as an error while keeping prior notes", async () => {
    hydrate();
    setTranslatorApi(
      new TranslatorReturnApi(fakeInvoke(() => [view("tn-1", "verified")]).fn),
    );
    await useTranslatorReturnStore.getState().refresh();
    setTranslatorApi(
      new TranslatorReturnApi(
        fakeInvoke(() => Promise.reject("database is locked")).fn,
      ),
    );
    expect(await useTranslatorReturnStore.getState().refresh()).toBe(false);
    const state = useTranslatorReturnStore.getState();
    expect(state.status).toBe("error");
    expect(state.error).toBe("database is locked");
    expect(state.notes?.length).toBe(1); // the previous list is not dropped silently
  });
});

describe("translatorReturnStore import", () => {
  it("imports through the bound command, hydrates the snapshot and refreshes statuses", async () => {
    const imported = series();
    const { fn, calls } = fakeInvoke((cmd) => {
      if (cmd === "import_translator_notes") {
        return {
          report: { total: 2, imported: 2, duplicates: 0 },
          snapshot: imported,
        };
      }
      if (cmd === "list_translator_notes") return [view("tn-1", "verified")];
      return {};
    });
    setTranslatorApi(new TranslatorReturnApi(fn));
    hydrate();
    const result = await useTranslatorReturnStore
      .getState()
      .importNotes("/returns.jsonl");
    expect(result?.report.total).toBe(2);
    expect(useProjectStore.getState().snapshot?.project.path).toBe(
      "/tmp/series.byron",
    );
    expect(useTranslatorReturnStore.getState().lastReport?.imported).toBe(2);
    expect(calls.filter((c) => c.cmd === "import_translator_notes")[0]).toEqual(
      {
        cmd: "import_translator_notes",
        args: { path: "/returns.jsonl", project_path: "/tmp/series.byron" },
      },
    );
    // The derived-status list is re-read after an import.
    await new Promise((done) => setTimeout(done, 0));
    expect(calls.some((c) => c.cmd === "list_translator_notes")).toBe(true);
  });

  it("drops an import response that arrives after a project switch", async () => {
    let resolveImport!: (value: unknown) => void;
    const pending = new Promise((done) => {
      resolveImport = done;
    });
    const { fn } = fakeInvoke((cmd) => {
      if (cmd === "import_translator_notes") return pending;
      if (cmd === "list_translator_notes") return [];
      return {};
    });
    setTranslatorApi(new TranslatorReturnApi(fn));
    hydrate("/tmp/first.byron");
    const operation = useTranslatorReturnStore
      .getState()
      .importNotes("/returns.jsonl");
    // The author opens a different project while the import is on the wire.
    hydrate("/tmp/second.byron");
    resolveImport({
      report: { total: 1, imported: 1, duplicates: 0 },
      snapshot: series("/tmp/first.byron"),
    });
    expect(await operation).toBeNull();
    // Nothing from the old project leaked into the new one.
    expect(useProjectStore.getState().snapshot?.project.path).toBe(
      "/tmp/second.byron",
    );
    const state = useTranslatorReturnStore.getState();
    expect(state.lastReport).toBeNull();
    expect(state.notes).toBeNull();
    expect(state.working).toBe(false);
  });

  it("refuses to import without an open project and never calls IPC", async () => {
    const { fn, calls } = fakeInvoke(() => ({}));
    setTranslatorApi(new TranslatorReturnApi(fn));
    expect(
      await useTranslatorReturnStore.getState().importNotes("/r"),
    ).toBeNull();
    expect(calls).toHaveLength(0);
    expect(useTranslatorReturnStore.getState().error).toMatch(
      /open a project/i,
    );
  });

  it("keeps a failed import visible with working reset", async () => {
    setTranslatorApi(
      new TranslatorReturnApi(
        fakeInvoke(() =>
          Promise.reject(
            "note id tn-1 conflicts with the already-imported proposal",
          ),
        ).fn,
      ),
    );
    hydrate();
    expect(
      await useTranslatorReturnStore.getState().importNotes("/returns.jsonl"),
    ).toBeNull();
    const state = useTranslatorReturnStore.getState();
    expect(state.working).toBe(false);
    expect(state.error).toMatch(/conflicts/);
  });
});

describe("translatorReturnStore decisions", () => {
  it("decides through the bound command and refreshes the list", async () => {
    const decided = series();
    const { fn, calls } = fakeInvoke((cmd) => {
      if (cmd === "decide_translator_note") return decided;
      if (cmd === "list_translator_notes")
        return [view("tn-1", "verified", "accepted")];
      return {};
    });
    setTranslatorApi(new TranslatorReturnApi(fn));
    hydrate();
    expect(
      await useTranslatorReturnStore
        .getState()
        .decide("translator_note:tn-1", "resolve"),
    ).toBe(true);
    expect(calls[0]).toEqual({
      cmd: "decide_translator_note",
      args: {
        id: "translator_note:tn-1",
        decision: "resolve",
        project_path: "/tmp/series.byron",
      },
    });
    await new Promise((done) => setTimeout(done, 0));
    const state = useTranslatorReturnStore.getState();
    expect(state.notes?.[0]?.decision).toBe("accepted");
    expect(state.working).toBe(false);
  });

  it("drops a decision response that arrives after a project switch", async () => {
    let resolveDecide!: (value: unknown) => void;
    const pending = new Promise((done) => {
      resolveDecide = done;
    });
    const { fn } = fakeInvoke((cmd) => {
      if (cmd === "decide_translator_note") return pending;
      if (cmd === "list_translator_notes") return [];
      return {};
    });
    setTranslatorApi(new TranslatorReturnApi(fn));
    hydrate("/tmp/first.byron");
    const operation = useTranslatorReturnStore
      .getState()
      .decide("translator_note:tn-1", "reject");
    hydrate("/tmp/second.byron");
    resolveDecide(series("/tmp/first.byron"));
    expect(await operation).toBe(false);
    expect(useProjectStore.getState().snapshot?.project.path).toBe(
      "/tmp/second.byron",
    );
    expect(useTranslatorReturnStore.getState().working).toBe(false);
  });

  it("surfaces a failed decision and keeps working reset", async () => {
    setTranslatorApi(
      new TranslatorReturnApi(
        fakeInvoke(() =>
          Promise.reject("translator note translator_note:tn-1 is not pending"),
        ).fn,
      ),
    );
    hydrate();
    expect(
      await useTranslatorReturnStore
        .getState()
        .decide("translator_note:tn-1", "resolve"),
    ).toBe(false);
    const state = useTranslatorReturnStore.getState();
    expect(state.working).toBe(false);
    expect(state.error).toMatch(/not pending/);
  });
});

describe("translatorReturnStore request identity", () => {
  it("keeps the latest list when refreshes resolve out of order", async () => {
    let resolveFirst!: (value: TranslatorNoteView[]) => void;
    setTranslatorApi(
      new TranslatorReturnApi(
        fakeInvoke(
          () =>
            new Promise<TranslatorNoteView[]>((done) => {
              resolveFirst = done;
            }),
        ).fn,
      ),
    );
    hydrate();
    const first = useTranslatorReturnStore.getState().refresh();
    setTranslatorApi(
      new TranslatorReturnApi(fakeInvoke(() => [view("tn-2", "edited")]).fn),
    );
    expect(await useTranslatorReturnStore.getState().refresh()).toBe(true);
    resolveFirst([view("tn-1", "verified")]);
    expect(await first).toBe(false);
    expect(useTranslatorReturnStore.getState().notes?.[0]?.record.note_id).toBe(
      "tn-2",
    );
  });

  it("clear() invalidates any in-flight request", async () => {
    let resolve!: (value: TranslatorNoteView[]) => void;
    setTranslatorApi(
      new TranslatorReturnApi(
        fakeInvoke(
          () =>
            new Promise<TranslatorNoteView[]>((done) => {
              resolve = done;
            }),
        ).fn,
      ),
    );
    hydrate();
    const operation = useTranslatorReturnStore.getState().refresh();
    useTranslatorReturnStore.getState().clear();
    resolve([view("tn-1", "verified")]);
    expect(await operation).toBe(false);
    expect(useTranslatorReturnStore.getState().notes).toBeNull();
    expect(useTranslatorReturnStore.getState().status).toBe("idle");
  });
});

describe("translatorReturnStore read/mutation ownership (corrective #98)", () => {
  it("a failed import during an initial refresh settles the list, keeps the error and a usable retry", async () => {
    hydrate();
    let resolveList!: (value: unknown) => void;
    const pending = new Promise((done) => {
      resolveList = done;
    });
    setTranslatorApi(
      new TranslatorReturnApi(
        fakeInvoke((cmd) => {
          if (cmd === "list_translator_notes") return pending;
          if (cmd === "import_translator_notes") {
            return Promise.reject(new Error("line 3 is not valid JSON"));
          }
          return {};
        }).fn,
      ),
    );
    const refresh = useTranslatorReturnStore.getState().refresh();
    expect(
      await useTranslatorReturnStore.getState().importNotes("/returns.jsonl"),
    ).toBeNull();
    // The mutation settles its own flags; the in-flight read still owns status.
    expect(useTranslatorReturnStore.getState().working).toBe(false);
    expect(useTranslatorReturnStore.getState().error).toMatch(/line 3/);
    resolveList([view("tn-1", "verified")]);
    expect(await refresh).toBe(true);
    const state = useTranslatorReturnStore.getState();
    expect(state.status).toBe("ready");
    expect(state.notes).toHaveLength(1);
    // The import failure stays visible until retried; the queue is usable.
    expect(state.error).toMatch(/line 3/);
  });

  it("a successful read after a failed mutation keeps the mutation error visible", async () => {
    setTranslatorApi(
      new TranslatorReturnApi(
        fakeInvoke((cmd) => {
          if (cmd === "list_translator_notes")
            return [view("tn-1", "verified")];
          if (cmd === "decide_translator_note")
            return Promise.reject(new Error("not pending"));
          return {};
        }).fn,
      ),
    );
    hydrate();
    expect(
      await useTranslatorReturnStore
        .getState()
        .decide("translator_note:tn-1", "resolve"),
    ).toBe(false);
    expect(await useTranslatorReturnStore.getState().refresh()).toBe(true);
    const state = useTranslatorReturnStore.getState();
    expect(state.status).toBe("ready");
    expect(state.error).toMatch(/not pending/);
  });

  it("a successful mutation clears the error (store-level M4)", async () => {
    const decided = series();
    const { fn, calls } = fakeInvoke((cmd) => {
      if (cmd === "list_translator_notes") {
        return calls.filter((c) => c.cmd === "list_translator_notes").length <=
          1
          ? Promise.reject(new Error("database is locked"))
          : [view("tn-1", "verified", "accepted")];
      }
      if (cmd === "decide_translator_note") return decided;
      return {};
    });
    setTranslatorApi(new TranslatorReturnApi(fn));
    hydrate();
    expect(await useTranslatorReturnStore.getState().refresh()).toBe(false);
    expect(useTranslatorReturnStore.getState().error).toMatch(/locked/);
    expect(
      await useTranslatorReturnStore
        .getState()
        .decide("translator_note:tn-1", "resolve"),
    ).toBe(true);
    expect(useTranslatorReturnStore.getState().error).toBeNull();
  });

  it("older cleanup never clears a newer mutation in flight", async () => {
    const resolvers: Array<(value: unknown) => void> = [];
    setTranslatorApi(
      new TranslatorReturnApi(
        fakeInvoke((cmd) => {
          if (cmd === "decide_translator_note") {
            return new Promise((done) => {
              resolvers.push(done);
            });
          }
          if (cmd === "list_translator_notes") return [];
          return {};
        }).fn,
      ),
    );
    hydrate("/tmp/first.byron");
    const older = useTranslatorReturnStore
      .getState()
      .decide("translator_note:tn-1", "resolve");
    // The author opens a different project; the older decision is dead.
    hydrate("/tmp/second.byron");
    const newer = useTranslatorReturnStore
      .getState()
      .decide("translator_note:tn-2", "resolve");
    expect(useTranslatorReturnStore.getState().working).toBe(true);
    resolvers[0]?.(series("/tmp/first.byron"));
    expect(await older).toBe(false);
    // The dropped older response must not clear the newer mutation's flags.
    expect(useTranslatorReturnStore.getState().working).toBe(true);
    resolvers[1]?.(series("/tmp/second.byron"));
    expect(await newer).toBe(true);
    expect(useTranslatorReturnStore.getState().working).toBe(false);
  });

  it("drops the old project list at the store level without React cleanup", async () => {
    setTranslatorApi(
      new TranslatorReturnApi(fakeInvoke(() => [view("tn-1", "verified")]).fn),
    );
    hydrate("/tmp/first.byron");
    expect(await useTranslatorReturnStore.getState().refresh()).toBe(true);
    expect(useTranslatorReturnStore.getState().notes).toHaveLength(1);
    // No panel is mounted: the store itself must drop the old list.
    hydrate("/tmp/second.byron");
    expect(useTranslatorReturnStore.getState().notes).toBeNull();
    expect(useTranslatorReturnStore.getState().status).toBe("idle");
  });

  it("keeps late responses from a previous visit inert after switching back", async () => {
    let gated = true;
    let resolveStale!: (value: unknown) => void;
    const staleGate = new Promise((done) => {
      resolveStale = done;
    });
    setTranslatorApi(
      new TranslatorReturnApi(
        fakeInvoke(() => (gated ? staleGate : [view("tn-2", "verified")])).fn,
      ),
    );
    hydrate("/tmp/first.byron");
    const stale = useTranslatorReturnStore.getState().refresh();
    hydrate("/tmp/second.byron");
    hydrate("/tmp/first.byron"); // switch back to the same path
    gated = false;
    expect(await useTranslatorReturnStore.getState().refresh()).toBe(true);
    resolveStale([view("tn-1", "verified")]);
    expect(await stale).toBe(false);
    expect(useTranslatorReturnStore.getState().notes?.[0]?.record.note_id).toBe(
      "tn-2",
    );
  });

  it("covers the same-path close/reopen round trip at the store level", async () => {
    setTranslatorApi(
      new TranslatorReturnApi(fakeInvoke(() => [view("tn-1", "verified")]).fn),
    );
    hydrate("/tmp/first.byron");
    expect(await useTranslatorReturnStore.getState().refresh()).toBe(true);
    // Close: the list must go with the project even at the store level.
    useProjectStore.setState({ project: null, snapshot: null });
    expect(useTranslatorReturnStore.getState().notes).toBeNull();
    // Reopen the identical path: nothing stale revives; a fresh read works.
    hydrate("/tmp/first.byron");
    expect(useTranslatorReturnStore.getState().notes).toBeNull();
    expect(await useTranslatorReturnStore.getState().refresh()).toBe(true);
    expect(useTranslatorReturnStore.getState().notes).toHaveLength(1);
  });
});

describe("coordinator overlapping translator requests", () => {
  it("settles working when refresh overtakes an in-flight decision", async () => {
    hydrate();
    let resolveDecision!: (value: unknown) => void;
    const pending = new Promise((done) => {
      resolveDecision = done;
    });
    setTranslatorApi(
      new TranslatorReturnApi(
        fakeInvoke((cmd) => {
          if (cmd === "decide_translator_note") return pending;
          if (cmd === "list_translator_notes")
            return [view("tn-1", "verified", "accepted")];
          return {};
        }).fn,
      ),
    );
    const decision = useTranslatorReturnStore
      .getState()
      .decide("translator_note:tn-1", "resolve");
    expect(useTranslatorReturnStore.getState().working).toBe(true);
    expect(await useTranslatorReturnStore.getState().refresh()).toBe(true);
    resolveDecision(series());
    await decision;
    expect(useTranslatorReturnStore.getState().working).toBe(false);
  });

  it("settles loading when a failed decision overtakes an initial refresh", async () => {
    hydrate();
    let resolveList!: (value: unknown) => void;
    const pending = new Promise((done) => {
      resolveList = done;
    });
    setTranslatorApi(
      new TranslatorReturnApi(
        fakeInvoke((cmd) => {
          if (cmd === "list_translator_notes") return pending;
          if (cmd === "decide_translator_note")
            return Promise.reject(new Error("fixture decision failed"));
          return {};
        }).fn,
      ),
    );
    const refresh = useTranslatorReturnStore.getState().refresh();
    expect(useTranslatorReturnStore.getState().status).toBe("loading");
    expect(
      await useTranslatorReturnStore
        .getState()
        .decide("translator_note:tn-1", "resolve"),
    ).toBe(false);
    resolveList([view("tn-1", "verified")]);
    await refresh;
    expect(useTranslatorReturnStore.getState().status).not.toBe("loading");
  });
});
