import { useEffect, useMemo, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { useTranslation } from 'react-i18next';
import { AppWindow, FileSearch, FolderOpen, Search, TriangleAlert } from 'lucide-react';
import { open as openFile } from '@tauri-apps/plugin-dialog';
import { Button } from './ui/Button';
import { Field, Toggle } from './ui/Field';
import { Modal } from './ui/Modal';
import { Spinner } from './ui/Spinner';
import { MediaSearchModal } from './MediaSearchModal';
import { ipc } from '../lib/ipc';
import { useAppStore } from '../store/useAppStore';
import { toast } from '../store/useToastStore';
import i18n from '../i18n';
import type { MediaHit, ProcessEntry, ProgramGuess, VnApp } from '../lib/types';

const EMPTY: VnApp = {
  exe: '',
  media_id: '',
  media_type: 'vn',
  media_title: '',
  image: null,
  launch_path: null,
  hooker_path: null,
  native_hook_enabled: false,
  native_hook_code: null,
  reader_mode: 'integrated',
  enabled: true,
  is_adult: false,
  is_adult_image: null,
  filter_chinese: null,
  launcher: null,
};

const LAUNCHERS = [null, 'le', 'ntlea'] as const;
/** The most search results offered next to the chosen work. */
const OTHER_MATCHES = 4;

function hitTitle(hit: MediaHit) {
  return hit.title.contentTitleRomaji || hit.title.contentTitleNative || hit.title.contentTitleEnglish || hit.contentId;
}

/**
 * Add or edit a library work. Shared by the Library and the onboarding.
 * Choosing a program reads it like the automatic detection does (engine,
 * Steam name, window title) and searches NihongoTracker for the work.
 */
export function VnAppModal({
  open,
  initial,
  onClose,
  onSave,
  saving,
}: {
  open: boolean;
  initial: VnApp | null;
  onClose: () => void;
  onSave: (entry: VnApp) => void;
  saving: boolean;
}) {
  const { t } = useTranslation(['library', 'common']);
  // Windows programs are .exe files; elsewhere any file (or a macOS .app) runs.
  const os = useAppStore((s) => s.tracker?.capabilities.os);
  const nativeHookAvailable = useAppStore((s) => s.tracker?.capabilities.native_hook ?? false);
  const globalChineseFilter = useAppStore((s) => s.settings?.texthooker_filter_chinese ?? false);
  const programFilters = os === 'windows' ? [{ name: t('modal.programFilter'), extensions: ['exe'] }] : undefined;
  const [draft, setDraft] = useState<VnApp>(EMPTY);
  const [picking, setPicking] = useState(false);
  const [searching, setSearching] = useState(false);
  const [guess, setGuess] = useState<ProgramGuess | null>(null);
  const [matches, setMatches] = useState<MediaHit[]>([]);
  const [inspecting, setInspecting] = useState(false);

  useEffect(() => {
    if (!open) return;
    setDraft(initial ?? EMPTY);
    setGuess(null);
    setMatches([]);
  }, [open, initial]);

  function applyMedia(hit: MediaHit, type: string) {
    setDraft((d) => ({
      ...d,
      media_id: hit.contentId,
      media_type: hit.type ?? type,
      media_title: hitTitle(hit),
      image: hit.contentImage ?? hit.coverImage,
      // Carried along so Discord Rich Presence can strip the title later.
      is_adult: hit.isAdult,
      is_adult_image: hit.isAdultImage ?? null,
    }));
    setSearching(false);
  }

  /**
   * Reads a program and fills the form. A new work also gets the best search
   * result. An edited work keeps its chosen work.
   */
  async function inspect(target: { path?: string; pid?: number }) {
    setInspecting(true);
    try {
      const found = await ipc.inspectProgram(target);
      setGuess(found);
      setDraft((d) => ({
        ...d,
        // A launcher starts the game but is not the process to track.
        exe: found.helper && d.exe ? d.exe : found.exe,
        launch_path: found.launchPath ?? d.launch_path,
        ...(initial ? {} : { media_type: found.mediaType, media_id: '', media_title: '', image: null }),
      }));
      if (initial || !found.query) return;
      const hits = await ipc.searchMedia(found.query, found.mediaType).catch(() => [] as MediaHit[]);
      setMatches(hits.slice(0, OTHER_MATCHES + 1));
      if (hits[0]) applyMedia(hits[0], found.mediaType);
      else setSearching(true);
    } catch (error) {
      const raw = String(error);
      toast.error(raw.startsWith('errors.') ? i18n.t(`library:${raw}`) : raw);
    } finally {
      setInspecting(false);
    }
  }

  async function chooseFile() {
    const path = await openFile({ multiple: false, directory: false, filters: programFilters });
    if (typeof path === 'string') await inspect({ path });
  }

  const executableName = draft.exe.trim() || getExecutableName(draft.launch_path);
  const valid = executableName && draft.media_id.trim() && draft.media_title.trim();
  const signals = guess ? [guess.engine, guess.steam ? `Steam: ${guess.steam}` : null, guess.emulator].filter(Boolean) : [];
  const others = matches.filter((hit) => hit.contentId !== draft.media_id).slice(0, OTHER_MATCHES);

  return (
    <>
      <Modal
        open={open}
        onClose={onClose}
        title={initial ? t('modal.editTitle') : t('modal.addTitle')}
        size="lg"
        actions={
          <>
            <Button appearance="ghost" onClick={onClose}>
              {t('common:cancel')}
            </Button>
            <Button
              variant="primary"
              loading={saving}
              disabled={!valid || inspecting}
              onClick={() => onSave({ ...draft, exe: executableName.toLowerCase() })}
            >
              {t('common:save')}
            </Button>
          </>
        }
      >
        <div className="space-y-3">
          {!initial ? (
            <div className="grid gap-2 sm:grid-cols-2">
              <button type="button" className="surface-muted flex items-center gap-3 p-3 text-left transition-colors hover:bg-base-200 disabled:opacity-60" disabled={inspecting} onClick={() => void chooseFile()}>
                <FileSearch className="h-6 w-6 shrink-0 text-primary" aria-hidden="true" />
                <span className="font-medium">{t('modal.quick.file')}</span>
              </button>
              <button type="button" className="surface-muted flex items-center gap-3 p-3 text-left transition-colors hover:bg-base-200 disabled:opacity-60" disabled={inspecting} onClick={() => setPicking(true)}>
                <AppWindow className="h-6 w-6 shrink-0 text-primary" aria-hidden="true" />
                <span className="font-medium">{t('modal.quick.running')}</span>
              </button>
            </div>
          ) : null}

          {inspecting ? (
            <p className="flex items-center gap-2 text-sm text-base-content/70"><Spinner size="sm" />{t('modal.quick.reading')}</p>
          ) : guess ? (
            <div className="space-y-1 text-sm">
              <p className="flex flex-wrap items-center gap-1.5 text-base-content/70">
                <span className="font-mono">{guess.exe}</span>
                {signals.map((signal) => <span key={signal} className="badge badge-sm badge-success badge-soft">{signal}</span>)}
                {!signals.length ? <span>{t('modal.quick.noSignals')}</span> : null}
              </p>
              {guess.helper ? (
                <p className="flex items-center gap-1.5 text-warning"><TriangleAlert className="h-4 w-4 shrink-0" aria-hidden="true" />{t('modal.quick.helper')}</p>
              ) : null}
            </div>
          ) : null}

          <Field label={t('modal.work')}>
            {() => (
              <div className="space-y-2">
                <div className="flex items-center gap-3 rounded-field bg-base-200/60 p-3">
                  {draft.image ? (
                    <img src={draft.image} alt="" className="h-14 w-10 rounded object-cover" />
                  ) : (
                    <div className="h-14 w-10 rounded bg-base-300" />
                  )}
                  <div className="min-w-0 flex-1">
                    <p className="truncate font-medium">{draft.media_title || t('modal.notSelected')}</p>
                    <p className="font-mono text-xs text-base-content/60">{draft.media_id || '-'}</p>
                  </div>
                  <Button appearance="outline" size="sm" onClick={() => setSearching(true)}>
                    <Search className="h-4 w-4" />
                    {t('common:search')}
                  </Button>
                </div>
                {others.length ? (
                  <div>
                    <p className="mb-1 text-xs text-base-content/70">{t('modal.quick.others')}</p>
                    <ul className="flex flex-wrap gap-2">
                      {others.map((hit) => (
                        <li key={hit.contentId}>
                          <button
                            type="button"
                            className="flex max-w-56 items-center gap-2 rounded-field border border-base-content/10 p-1.5 pr-3 text-left text-xs transition-colors hover:bg-base-200"
                            onClick={() => applyMedia(hit, draft.media_type)}
                          >
                            {hit.contentImage ?? hit.coverImage ? (
                              <img src={hit.contentImage ?? hit.coverImage ?? ''} alt="" className="h-9 w-6 shrink-0 rounded object-cover" />
                            ) : <span className="h-9 w-6 shrink-0 rounded bg-base-300" />}
                            <span className="line-clamp-2">{hitTitle(hit)}</span>
                          </button>
                        </li>
                      ))}
                    </ul>
                  </div>
                ) : null}
              </div>
            )}
          </Field>

          <div className="grid gap-3 sm:grid-cols-[10rem_1fr]">
            <Field label={t('modal.kind')}>
              {(id) => (
                <select
                  id={id}
                  className="select w-full"
                  value={draft.media_type === 'game' ? 'game' : 'vn'}
                  onChange={(e) => setDraft({ ...draft, media_type: e.target.value, media_id: '', media_title: '', image: null })}
                >
                  <option value="vn">{t('common:logType.vn')}</option>
                  <option value="game">{t('common:logType.game')}</option>
                </select>
              )}
            </Field>
            <Field label={t('modal.executable')} hint={t('modal.executableHint')}>
              {(id) => (
                <div className="flex gap-2">
                  <input
                    id={id}
                    className="input min-w-0 flex-1 font-mono text-sm"
                    value={draft.exe}
                    onChange={(e) => setDraft({ ...draft, exe: e.target.value })}
                    placeholder={draft.launch_path ? getExecutableName(draft.launch_path) || t('modal.executablePlaceholder') : t('modal.executablePlaceholder')}
                  />
                  <Button appearance="outline" onClick={() => setPicking(true)}>
                    <AppWindow className="h-4 w-4" />
                    {t('modal.choose')}
                  </Button>
                </div>
              )}
            </Field>
          </div>

          <Field label={t('modal.launchPath')} hint={t('modal.launchPathHint')}>
            {(id) => (
              <div className="flex gap-2">
                <input id={id} className="input min-w-0 flex-1 font-mono text-sm" value={draft.launch_path ?? ''} onChange={(e) => setDraft({ ...draft, launch_path: e.target.value || null })} placeholder="C:\\Games\\game.exe" />
                <Button type="button" appearance="outline" aria-label={t('modal.choose')} onClick={() => void chooseFile()}><FolderOpen className="h-4 w-4" /></Button>
              </div>
            )}
          </Field>

          <details className="collapse collapse-arrow surface-muted" open={Boolean(initial)}>
            <summary className="collapse-title min-h-0 py-3 text-sm font-medium">{t('modal.more')}</summary>
            <div className="collapse-content space-y-3">
              {os === 'windows' && draft.launch_path ? (
                <Field label={t('modal.launcher')} hint={draft.launcher ? t('modal.launcherHint') : undefined}>
                  <div className="join flex flex-wrap" role="group" aria-label={t('modal.launcher')}>
                    {LAUNCHERS.map((value) => (
                      <button key={String(value)} type="button" aria-pressed={(draft.launcher ?? null) === value}
                        className={(draft.launcher ?? null) === value ? 'join-item btn btn-primary btn-sm' : 'join-item btn btn-outline btn-sm'}
                        onClick={() => setDraft({ ...draft, launcher: value })}>
                        {t(`modal.launchers.${value ?? 'normal'}`)}
                      </button>
                    ))}
                  </div>
                </Field>
              ) : null}
              <Field label={t('modal.hookerPath')} hint={t('modal.hookerPathHint')}>
                {(id) => <div className="flex gap-2"><input id={id} className="input min-w-0 flex-1 font-mono text-sm" value={draft.hooker_path ?? ''} onChange={(e) => setDraft({ ...draft, hooker_path: e.target.value || null })} placeholder="C:\\Tools\\Textractor.exe" /><Button type="button" appearance="outline" aria-label={t('modal.choose')} onClick={async () => { const path = await openFile({ multiple: false, directory: false, filters: [{ name: t('modal.hookerFilter'), extensions: ['exe', 'bat', 'cmd'] }] }); if (typeof path === 'string') setDraft({ ...draft, hooker_path: path }); }}><FolderOpen className="h-4 w-4" /></Button></div>}
              </Field>

              {nativeHookAvailable && (draft.media_type === 'game' || draft.media_type === 'vn') ? (
                <Toggle
                  label={t('modal.nativeHook')}
                  description={t('modal.nativeHookHint')}
                  checked={draft.native_hook_enabled}
                  disabled={draft.reader_mode === 'overlay'}
                  onChange={(native_hook_enabled) => setDraft({ ...draft, native_hook_enabled })}
                />
              ) : null}

              <Field label={t('modal.readerMode')} hint={draft.reader_mode === 'overlay' ? t('modal.overlayHint') : undefined}>
                <div className="join flex flex-wrap" role="group" aria-label={t('modal.readerMode')}>
                  {(['integrated', 'browser', 'overlay'] as const).filter((mode) => mode !== 'overlay' || draft.media_type === 'vn').map((mode) => (
                    <button key={mode} type="button" aria-pressed={draft.reader_mode === mode}
                      className={draft.reader_mode === mode ? 'join-item btn btn-primary btn-sm' : 'join-item btn btn-outline btn-sm'}
                      onClick={() => setDraft({ ...draft, reader_mode: mode, native_hook_enabled: mode === 'overlay' || draft.native_hook_enabled })}>
                      {t(`modal.readerModes.${mode}`)}
                    </button>
                  ))}
                </div>
              </Field>

              <Field label={t('modal.filterChinese')} hint={t('modal.filterChineseHint')}>
                <div className="join flex flex-wrap" role="group" aria-label={t('modal.filterChinese')}>
                  {([null, true, false] as const).map((value) => (
                    <button key={String(value)} type="button" aria-pressed={draft.filter_chinese === value}
                      className={draft.filter_chinese === value ? 'join-item btn btn-primary btn-sm' : 'join-item btn btn-outline btn-sm'}
                      onClick={() => setDraft({ ...draft, filter_chinese: value })}>
                      {value === null
                        ? t('modal.filterChineseModes.global', { state: t(globalChineseFilter ? 'modal.filterChineseModes.on' : 'modal.filterChineseModes.off') })
                        : t(value ? 'modal.filterChineseModes.on' : 'modal.filterChineseModes.off')}
                    </button>
                  ))}
                </div>
              </Field>

              <Toggle
                label={t('modal.enabled')}
                checked={draft.enabled}
                onChange={(enabled) => setDraft({ ...draft, enabled })}
              />
            </div>
          </details>
        </div>
      </Modal>

      <ProcessPickerModal
        open={picking}
        onClose={() => setPicking(false)}
        onPick={(entry) => {
          setPicking(false);
          void inspect({ pid: entry.pid });
        }}
      />

      <MediaSearchModal
        open={searching}
        onClose={() => setSearching(false)}
        mediaType={draft.media_type || 'vn'}
        allowTypeChange={false}
        initialQuery={draft.media_title || guess?.query || ''}
        onPick={applyMedia}
      />
    </>
  );
}

function getExecutableName(path: string | null) {
  const parts = path?.trim().split(/[\\/]/).filter(Boolean) ?? [];
  // A macOS bundle `Novel.app` runs as the process `Novel`.
  return (parts[parts.length - 1] ?? '').replace(/\.app$/i, '');
}

function ProcessPickerModal({
  open,
  onClose,
  onPick,
}: {
  open: boolean;
  onClose: () => void;
  onPick: (entry: ProcessEntry) => void;
}) {
  const { t } = useTranslation(['library', 'common']);
  const [filter, setFilter] = useState('');
  const { data, isFetching, refetch } = useQuery({
    queryKey: ['processes'],
    queryFn: ipc.listProcesses,
    enabled: open,
  });

  const filtered = useMemo(() => {
    const q = filter.trim().toLowerCase();
    const list = data ?? [];
    if (!q) return list;
    return list.filter(
      (p) => p.name.includes(q) || (p.title ?? '').toLowerCase().includes(q)
    );
  }, [data, filter]);

  return (
    <Modal open={open} onClose={onClose} title={t('processes.title')} size="lg">
      <div className="space-y-3">
        <div className="flex gap-2">
          <label className="input input-sm flex-1 flex items-center gap-2">
            <Search className="w-4 h-4 opacity-60" />
            <input
              className="grow"
              value={filter}
              onChange={(e) => setFilter(e.target.value)}
              placeholder={t('processes.filter')}
            />
          </label>
          <Button size="sm" appearance="outline" loading={isFetching} onClick={() => void refetch()}>
            {t('common:refresh')}
          </Button>
        </div>
        <ul className="max-h-96 overflow-y-auto space-y-1">
          {filtered.map((entry) => (
            <li key={`${entry.name}-${entry.pid}`}>
              <button
                type="button"
                className="flex w-full items-center gap-3 rounded-field px-3 py-2 text-left transition-colors hover:bg-base-200 cursor-pointer"
                onClick={() => onPick(entry)}
              >
                <span className="min-w-0 flex-1">
                  <span className="block font-mono text-sm truncate">{entry.name}</span>
                  {entry.title ? (
                    <span className="block text-xs text-base-content/60 truncate">
                      {entry.title}
                    </span>
                  ) : null}
                </span>
                {entry.engine ? (
                  <span className="badge badge-xs badge-success">{entry.engine}</span>
                ) : entry.title ? (
                  <span className="badge badge-xs badge-primary">{t('processes.window')}</span>
                ) : null}
              </button>
            </li>
          ))}
        </ul>
      </div>
    </Modal>
  );
}
