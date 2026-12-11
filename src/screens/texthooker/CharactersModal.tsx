import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Pencil, Trash2 } from 'lucide-react';
import { Modal } from '../../components/ui/Modal';
import { Button } from '../../components/ui/Button';
import { Field } from '../../components/ui/Field';
import { ipc } from '../../lib/ipc';
import type { NotebookEntry, NotebookKind, WorkCharacters } from '../../lib/types';

const KINDS: NotebookKind[] = ['person', 'place', 'thing'];

/** The work's characters from VNDB and the user's own notes, which they edit here. */
export function CharactersModal({ open, onClose, contentId, work, onNotes }: {
  open: boolean;
  onClose: () => void;
  contentId: string;
  work: WorkCharacters | null;
  onNotes: (notes: NotebookEntry[]) => void;
}) {
  const { t } = useTranslation('texthooker');
  const empty: NotebookEntry = { id: 0, content_id: contentId, kind: 'person', name: '', reading: '', note: '' };
  const [draft, setDraft] = useState<NotebookEntry>(empty);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const set = (patch: Partial<NotebookEntry>) => setDraft((current) => ({ ...current, ...patch }));
  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      onNotes(await ipc.saveNotebookEntry({ ...draft, content_id: contentId }));
      setDraft(empty);
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  };
  const remove = async (entry: NotebookEntry) => {
    onNotes(await ipc.deleteNotebookEntry(entry.id, contentId));
    if (draft.id === entry.id) setDraft(empty);
  };
  const notes = work?.notes ?? [];
  const characters = work?.characters ?? [];
  return (
    <Modal open={open} onClose={onClose} title={t('characters.title')} size="lg">
      <div className="space-y-5">
        <section className="space-y-3">
          <h3 className="text-sm font-semibold">{t('characters.notes')}</h3>
          {notes.length > 0 && <ul className="space-y-1">
            {notes.map((entry) => (
              <li key={entry.id} className="surface-muted flex items-start gap-2 px-3 py-2 text-sm">
                <div className="min-w-0 flex-1">
                  <p><span lang="ja" className="font-medium">{entry.name}</span>
                    {entry.reading && <span lang="ja" className="ml-2 text-base-content/60">{entry.reading}</span>}
                    <span className="ml-2 text-xs text-base-content/50">{t(`characters.kinds.${entry.kind}`)}</span></p>
                  {entry.note && <p className="whitespace-pre-wrap break-words text-base-content/70">{entry.note}</p>}
                </div>
                <button type="button" className="btn btn-ghost btn-xs btn-square" aria-label={t('characters.edit')} title={t('characters.edit')} onClick={() => setDraft(entry)}>
                  <Pencil className="h-3.5 w-3.5" />
                </button>
                <button type="button" className="btn btn-ghost btn-xs btn-square text-error" aria-label={t('characters.delete')} title={t('characters.delete')} onClick={() => void remove(entry)}>
                  <Trash2 className="h-3.5 w-3.5" />
                </button>
              </li>
            ))}
          </ul>}
          <div className="surface-muted space-y-3 p-3">
            <div className="grid gap-3 sm:grid-cols-3">
              <Field label={t('characters.kind')}>{(id) => <select id={id} className="select w-full" value={draft.kind} onChange={(event) => set({ kind: event.currentTarget.value as NotebookKind })}>
                {KINDS.map((kind) => <option key={kind} value={kind}>{t(`characters.kinds.${kind}`)}</option>)}
              </select>}</Field>
              <Field label={t('characters.name')}>{(id) => <input id={id} lang="ja" className="input w-full" value={draft.name} onChange={(event) => set({ name: event.currentTarget.value })} />}</Field>
              <Field label={t('characters.reading')}>{(id) => <input id={id} lang="ja" className="input w-full" value={draft.reading} onChange={(event) => set({ reading: event.currentTarget.value })} />}</Field>
            </div>
            <Field label={t('characters.note')}>{(id) => <textarea id={id} className="textarea w-full" rows={2} value={draft.note} onChange={(event) => set({ note: event.currentTarget.value })} />}</Field>
            {error && <p className="text-sm text-error">{t(error, { defaultValue: error })}</p>}
            <div className="flex justify-end gap-2">
              {draft.id !== 0 && <Button appearance="ghost" size="sm" onClick={() => setDraft(empty)}>{t('common:cancel')}</Button>}
              <Button size="sm" loading={busy} disabled={!draft.name.trim()} onClick={() => void save()}>
                {draft.id === 0 ? t('characters.add') : t('characters.save')}
              </Button>
            </div>
          </div>
        </section>
        {characters.length > 0 && <section className="space-y-3">
          <h3 className="text-sm font-semibold">{t('characters.vndb')}</h3>
          <ul className="grid grid-cols-2 gap-2 sm:grid-cols-3">
            {characters.map((character) => (
              <li key={character.id} className="surface-muted flex items-center gap-2 p-2 text-sm">
                {character.image_url
                  ? <img src={character.image_url} alt="" referrerPolicy="no-referrer" loading="lazy"
                      className={`h-14 w-10 shrink-0 rounded object-cover ${character.adult_image ? 'blur-md' : ''}`} />
                  : <div className="h-14 w-10 shrink-0 rounded bg-base-300" />}
                <div className="min-w-0">
                  {character.original && <p lang="ja" className="truncate font-medium">{character.original}</p>}
                  <p className="truncate text-base-content/60">{character.name}</p>
                </div>
              </li>
            ))}
          </ul>
        </section>}
      </div>
    </Modal>
  );
}
