/**
 * App: launcher when no project is open, jethaForge WorkspaceShell with the
 * seven stable panels once one is. The launcher is deliberately the first
 * screen: create or open, then work. Unsaved prose is protected on fork,
 * project close, and window close — nothing discards a draft silently.
 */
import { useEffect, useMemo, useRef, useState } from 'react';
import {
  Button,
  ConfirmModal,
  Input,
  Modal,
  Select,
  WorkspaceShell,
  createBrowserPreferenceAdapter,
  type ActionPresentation,
  type MenuDefinition,
  type ThemeName,
} from '@jethac/tools-frontend-stack/ui';
import { useProjectStore } from './stores/projectStore';
import { useEditorStore, editorIsDirty } from './stores/editorStore';
import { isTauriAvailable } from './lib/ipc';
import { getApi } from './stores/apiHolder';
import { tauriFolderPicker, type FolderPicker } from './lib/dialogs';
import { tauriCloseGuard } from './lib/closeGuard';
import { byronPanels, defaultDockLayout } from './panels/registry';
import type { ProjectKind, ProjectSnapshot } from '@contract/snapshot';

const KIND_OPTIONS: { value: ProjectKind; label: string }[] = [
  { value: 'original', label: 'Original series' },
  { value: 'reference', label: 'Reference canon' },
  { value: 'fix_it', label: 'Fix-it fork' },
];

function PathInput({
  label,
  value,
  onChange,
  placeholder,
  picker,
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
  placeholder?: string;
  picker: FolderPicker | null;
}) {
  return (
    <div className="stack">
      <Input label={label} value={value} onChange={(e) => onChange(e.target.value)} placeholder={placeholder} />
      {picker && (
        <Button
          type="button"
          variant="ghost"
          onClick={() => {
            void picker().then((folder) => {
              if (folder) onChange(folder);
            });
          }}
        >
          Browse…
        </Button>
      )}
    </div>
  );
}

function Launcher() {
  const createSeries = useProjectStore((s) => s.createSeries);
  const openSeries = useProjectStore((s) => s.openSeries);
  const status = useProjectStore((s) => s.status);
  const error = useProjectStore((s) => s.error);
  const mutating = useProjectStore((s) => s.mutating);

  const [path, setPath] = useState('');
  const [title, setTitle] = useState('');
  const [kind, setKind] = useState<ProjectKind>('original');
  const picker = useMemo(() => tauriFolderPicker(), []);

  return (
    <div className="launcher">
      <h1>Byron</h1>
      <p>No project open. Create a new series or open an existing one.</p>
      {error && (
        <p role="alert" className="error-line">
          {error}
        </p>
      )}
      <div className="stack launcher-form">
        <PathInput
          label="Series path"
          value={path}
          onChange={setPath}
          placeholder="/home/writer/series.byron"
          picker={picker}
        />
        <Input label="Series title" value={title} onChange={(e) => setTitle(e.target.value)} />
        <Select
          label="Series kind"
          options={KIND_OPTIONS}
          value={kind}
          onChange={(value) => setKind(value as ProjectKind)}
        />
        <div className="row">
          <Button
            type="button"
            variant="primary"
            disabled={mutating || status === 'loading'}
            onClick={() => void createSeries({ path: path.trim(), title: title.trim(), kind })}
          >
            Create
          </Button>
          <Button
            type="button"
            disabled={mutating || status === 'loading' || !path.trim()}
            onClick={() => void openSeries(path.trim())}
          >
            Open
          </Button>
        </div>
      </div>
    </div>
  );
}

function ForkDialog({
  open,
  onClose,
  picker,
}: {
  open: boolean;
  onClose: () => void;
  picker: FolderPicker | null;
}) {
  const forkSeries = useProjectStore((s) => s.forkSeries);
  const project = useProjectStore((s) => s.project);
  const [path, setPath] = useState('');
  const [title, setTitle] = useState('');

  const fork = async () => {
    const ok = await forkSeries(path.trim(), title.trim());
    if (ok) {
      // The fork opens a different project; the old draft has no home there.
      useEditorStore.getState().reset();
      onClose();
    }
  };

  return (
    <Modal
      isOpen={open}
      onClose={onClose}
      title="Fork to fix_it"
      closeOnEscape
      showCloseButton
    >
      <p className="muted">
        Creates a fix_it fork of {project?.title ?? 'this project'} retaining stable canon IDs and
        source provenance.
      </p>
      <div className="stack">
        <PathInput label="Fork path" value={path} onChange={setPath} picker={picker} />
        <Input label="Fork title" value={title} onChange={(e) => setTitle(e.target.value)} />
        <Button type="button" variant="primary" onClick={() => void fork()}>
          Fork
        </Button>
      </div>
    </Modal>
  );
}

function ByronWorkspace({ theme }: { theme: ThemeName }) {
  const project = useProjectStore((s) => s.project);
  const snapshot = useProjectStore((s) => s.snapshot);
  const mutating = useProjectStore((s) => s.mutating);
  const close = useProjectStore((s) => s.close);
  const storeError = useProjectStore((s) => s.error);
  const checkSeries = useProjectStore((s) => s.checkSeries);
  const save = useEditorStore((s) => s.save);
  const saveState = useEditorStore((s) => s.saveState);
  const [forkOpen, setForkOpen] = useState(false);
  /** Set when a fork was requested while the editor holds unsaved prose. */
  const [forkConfirmOpen, setForkConfirmOpen] = useState(false);
  const [closeOpen, setCloseOpen] = useState(false);
  /** Set when the OS close was blocked because the editor is dirty. */
  const [windowCloseBlocked, setWindowCloseBlocked] = useState(false);
  const forceCloseRef = useRef<(() => void) | null>(null);
  const picker = useMemo(() => tauriFolderPicker(), []);

  const preferenceAdapter = useMemo(() => createBrowserPreferenceAdapter(), []);
  const panels = useMemo(() => byronPanels(), []);

  /**
   * Awaited close: the editor is only reset once the backend confirmed the
   * close. A failed close keeps the project, the draft and its guards, and
   * surfaces the error instead of dropping anything.
   */
  const closeProject = async () => {
    const ok = await close();
    if (ok) useEditorStore.getState().reset();
  };

  // Block OS window closes while unsaved prose exists; the author decides.
  useEffect(() => {
    if (!project) return;
    const guard = tauriCloseGuard();
    if (!guard) return;
    forceCloseRef.current = () => guard.forceClose();
    guard.install(
      () => editorIsDirty(useEditorStore.getState()),
      () => setWindowCloseBlocked(true),
    );
  }, [project]);

  const requestFork = () => {
    if (editorIsDirty(useEditorStore.getState())) {
      setForkConfirmOpen(true);
      return;
    }
    setForkOpen(true);
  };

  const actions = useMemo<ActionPresentation[]>(() => {
    const withProject = (label: string, run: () => void | Promise<void>, group: string, shortcut?: string) => ({
      id: label.toLowerCase().replace(/[^a-z]+/g, '_'),
      label,
      group,
      ...(shortcut ? { shortcut } : {}),
      onInvoke: run,
    });
    return [
      withProject('Save scene', () => void save(), 'Desk', 'Ctrl+S'),
      withProject('Run continuity check', () => void checkSeries(), 'Check'),
      withProject('Fork to fix_it…', () => requestFork(), 'Project'),
      withProject('Close project', () => setCloseOpen(true), 'Project'),
    ];
  }, [save, checkSeries]);

  const menus = useMemo<MenuDefinition[]>(
    () => [
      {
        id: 'byron.project',
        label: 'Project',
        items: [
          { id: 'menu-fork', kind: 'action', actionId: 'fork_to_fix_it' },
          { id: 'menu-close', kind: 'action', actionId: 'close_project' },
        ],
      },
      {
        id: 'byron.check',
        label: 'Check',
        items: [{ id: 'menu-check', kind: 'action', actionId: 'run_continuity_check' }],
      },
    ],
    [],
  );

  const saveStateLabel =
    saveState === 'clean'
      ? 'Saved'
      : saveState === 'dirty'
        ? 'Unsaved changes'
        : saveState === 'saving'
          ? 'Saving…'
          : 'Save failed';

  const status = [
    project ? `${project.title} · ${project.kind}` : 'No project open',
    saveStateLabel,
    snapshot ? `${snapshot.scenes.length} scenes · ${snapshot.findings.length} findings` : null,
    isTauriAvailable() ? null : 'Tauri backend unavailable — reads will fail',
  ]
    .filter(Boolean)
    .join(' · ');

  return (
    <div className="workspace-root">
      {storeError && (
        <p role="alert" className="error-line">
          {storeError}
        </p>
      )}
      <WorkspaceShell
        title={`Byron · ${project?.title ?? 'Byron'}`}
        theme={theme}
        panels={panels}
        docking={{
          appId: 'byron',
          workspaceId: project?.path ?? 'byron',
          windowId: 'main',
          version: 1,
          defaultLayout: defaultDockLayout,
          preferenceAdapter,
        }}
        actions={actions}
        menus={menus}
        headerTools={
          <>
            <Button type="button" variant="ghost" size="sm" onClick={requestFork}>
              Fork to fix_it
            </Button>
            <Button type="button" variant="ghost" size="sm" onClick={() => setCloseOpen(true)} disabled={mutating}>
              Close project
            </Button>
          </>
        }
        status={status}
      />
      <ForkDialog open={forkOpen} onClose={() => setForkOpen(false)} picker={picker} />
      <ConfirmModal
        isOpen={forkConfirmOpen}
        onClose={() => setForkConfirmOpen(false)}
        onConfirm={() => {
          setForkConfirmOpen(false);
          // Abandon the draft deliberately; the author confirmed.
          const { savedText } = useEditorStore.getState();
          useEditorStore.getState().markSaved(savedText);
          setForkOpen(true);
        }}
        title="Unsaved changes"
        message="This scene has unsaved changes or a save in flight. Discard them and continue to the fork, or keep editing and save first?"
        confirmText="Discard and continue"
        cancelText="Keep editing"
        variant="danger"
      />
      <ConfirmModal
        isOpen={closeOpen}
        onClose={() => setCloseOpen(false)}
        onConfirm={() => {
          setCloseOpen(false);
          void closeProject();
        }}
        title="Close project"
        message={
          editorIsDirty(useEditorStore.getState())
            ? 'This scene has unsaved changes or a save in flight. Discard them and close the project, or keep editing and save first?'
            : 'Close this project and return to the launcher?'
        }
        confirmText={editorIsDirty(useEditorStore.getState()) ? 'Discard and close' : 'Close project'}
        cancelText="Keep working"
        variant={editorIsDirty(useEditorStore.getState()) ? 'danger' : 'default'}
      />
      <ConfirmModal
        isOpen={windowCloseBlocked}
        onClose={() => setWindowCloseBlocked(false)}
        onConfirm={() => {
          setWindowCloseBlocked(false);
          forceCloseRef.current?.();
        }}
        title="Unsaved changes"
        message="This scene has unsaved changes or a save in flight. Closing the window now discards them. Save first, or discard and close?"
        confirmText="Discard and close window"
        cancelText="Keep editing"
        variant="danger"
      />
    </div>
  );
}

export function App() {
  const project = useProjectStore((s) => s.project);
  const status = useProjectStore((s) => s.status);
  const hydrate = useProjectStore((s) => s.hydrate);

  // Rehydrate an already-open backend project during this session. Failure simply means the
  // launcher stays up; no state is invented.
  useEffect(() => {
    if (project || status !== 'idle') return;
    void getApi()
      .getSnapshot()
      .then((snapshot: ProjectSnapshot) => hydrate(snapshot))
      .catch(() => {});
  }, [project, status, hydrate]);

  if (!project) return <Launcher />;
  return <ByronWorkspace theme="dark" />;
}
