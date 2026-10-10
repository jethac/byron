/**
 * Native folder selection via tauri-plugin-dialog. Outside a Tauri window
 * there is no picker: the launcher falls back to typed paths, and nothing
 * here fabricates a filesystem.
 */
import { open } from '@tauri-apps/plugin-dialog';
import { isTauriAvailable } from './ipc';

export type FolderPicker = () => Promise<string | null>;

export function tauriFolderPicker(): FolderPicker | null {
  if (!isTauriAvailable()) return null;
  return async () => {
    const selection = await open({
      directory: true,
      multiple: false,
      title: 'Choose a Byron project folder',
    });
    return typeof selection === 'string' ? selection : null;
  };
}
