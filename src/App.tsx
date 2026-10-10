/**
 * App: launcher when no project is open, jethaForge WorkspaceShell with the
 * seven stable panels once one is. The launcher is deliberately the first
 * screen: create or open, then work.
 */
import { useEffect, useMemo, useState } from 'react';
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
import { useEditorStore } from './stores/editorStore';
import { isTauriAvailable } from './lib/ipc';
import { getApi } from './stores/apiHolder';
import { byronPanels, defaultDockLayout } from './panels/registry';
import type { ProjectSnapshot } from '@contract/snapshot';

const KIND_OPTIONS = [
  { value: 'source', label: 'Source series' },
  { value: 'fix_it', label: 'Fix-it fork' },
];

function Launcher() {
  const createSeries = useProjectStore((s) => s.createSeries);
  const openSeries = useProjectStore((s) => s.openSeries);
  const status = useProjectStore((s) => s.status);
  const error = useProjectStore((s) => s.error);
  const mutating = useProjectStore((s) => s.mutating);

  const [path, setPath] = useState('');
  const [title, setTitle] = useState('');
  const [kind, setKind] = useState('source');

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
        <Input
          label="Series path"
          value={path}
          onChange={(e) => setPath(e.target.value)}
          placeholder="/home/writer/series.byron"
        />
        <Input label="Series title" value={title} onChange={(e) => setTitle(e.target.value)} />
        <Select
          label="Series kind"
          options={KIND_OPTIONS}
          value={kind}
          onChange={(value) => setKind(String(value))}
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

function ForkDialog({ open, onClose }: { open: boolean; onClose: () => void }) {
  const forkSeries = useProjectStore((s) => s.forkSeries);
  const project = useProjectStore((s) => s.project);
  const [path, setPath] = useState('');
  const [title, setTitle] = useState('');

  const fork = async () => {
    const ok = await forkSeries(path.trim(), title.trim());
    if (ok) onClose();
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
        <Input label="Fork path" value={path} onChange={(e) => setPath(e.target.value)} />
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
  const checkSeries = useProjectStore((s) => s.checkSeries);
  const save = useEditorStore((s) => s.save);
  const saveState = useEditorStore((s) => s.saveState);
  const [forkOpen, setForkOpen] = useState(false);
  const [closeOpen, setCloseOpen] = useState(false);

  const preferenceAdapter = useMemo(() => createBrowserPreferenceAdapter(), []);
  const panels = useMemo(() => byronPanels(), []);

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
      withProject('Fork to fix_it…', () => setForkOpen(true), 'Project'),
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
            <Button type="button" variant="ghost" size="sm" onClick={() => setForkOpen(true)}>
              Fork to fix_it
            </Button>
            <Button type="button" variant="ghost" size="sm" onClick={() => setCloseOpen(true)} disabled={mutating}>
              Close project
            </Button>
          </>
        }
        status={status}
      />
      <ForkDialog open={forkOpen} onClose={() => setForkOpen(false)} />
      <ConfirmModal
        isOpen={closeOpen}
        onClose={() => setCloseOpen(false)}
        onConfirm={() => {
          useEditorStore.getState().reset();
          close();
          setCloseOpen(false);
        }}
        title="Close project"
        message="Close this project and return to the launcher? Unsaved scene text will be kept only in this window until you save."
        confirmText="Close project"
        cancelText="Keep working"
      />
    </div>
  );
}

export function App() {
  const project = useProjectStore((s) => s.project);
  const status = useProjectStore((s) => s.status);
  const hydrate = useProjectStore((s) => s.hydrate);

  // Restore the last-open project on boot. Failure simply means the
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
