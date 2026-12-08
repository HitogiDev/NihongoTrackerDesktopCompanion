import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { CheckCircle2, ExternalLink, RefreshCw, Trash2, XCircle } from 'lucide-react';
import { openUrl } from '@tauri-apps/plugin-opener';
import { Button } from '../../components/ui/Button';
import { Field, Toggle } from '../../components/ui/Field';
import { ipc } from '../../lib/ipc';
import { useAppStore } from '../../store/useAppStore';
import { useJitenStore } from '../../store/useJitenStore';
import { JitenWordStyleEditor } from './JitenWordStyleEditor';
import type { JitenStudyDeck, Settings } from '../../lib/types';

const JITEN_SETTINGS_URL = 'https://jiten.moe/settings';

/** Off, only the switch: nothing else of Jiten shows anywhere. */
export function JitenSection({ settings }: { settings: Settings }) {
  const { t } = useTranslation('jiten');
  const updateSettings = useAppStore((s) => s.updateSettings);
  return (
    <div className="surface p-4 space-y-3">
      <Toggle
        label={t('settings.enable')}
        checked={settings.jiten_enabled}
        onChange={(value) => void updateSettings({ jiten_enabled: value })}
      />
      {settings.jiten_enabled ? <JitenOptions settings={settings} /> : null}
    </div>
  );
}

function JitenOptions({ settings }: { settings: Settings }) {
  const { t } = useTranslation(['jiten', 'common']);
  const updateSettings = useAppStore((s) => s.updateSettings);
  const status = useJitenStore((s) => s.status);
  const [key, setKey] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [decks, setDecks] = useState<JitenStudyDeck[] | null>(null);

  useEffect(() => {
    void useJitenStore.getState().load();
  }, []);

  useEffect(() => {
    if (!status?.active) return;
    let live = true;
    ipc.jitenStudyDecks().then((list) => live && setDecks(list)).catch(() => live && setDecks([]));
    return () => {
      live = false;
    };
  }, [status?.active]);

  async function saveKey() {
    setBusy(true);
    setError(null);
    try {
      useJitenStore.setState({ status: await ipc.jitenSetKey(key.trim()) });
      setKey('');
    } catch (e) {
      setError(String(e) === 'jiten-key-rejected' ? t('settings.rejected') : String(e));
    } finally {
      setBusy(false);
    }
  }

  async function removeKey() {
    useJitenStore.setState({ status: await ipc.jitenClearKey() });
  }

  const connected = Boolean(status?.has_key && !status.auth_failed);

  return (
    <>
      {connected ? (
        <div className="flex items-center gap-3 px-3">
          <CheckCircle2 className="h-5 w-5 text-success" />
          <p className="flex-1 text-sm font-medium">{t('settings.connected')}</p>
          <Button appearance="ghost" size="sm" onClick={() => void removeKey()}>
            <Trash2 className="h-4 w-4" />
            {t('settings.removeKey')}
          </Button>
        </div>
      ) : (
        <>
          {status?.auth_failed ? (
            <div className="flex items-center gap-2 px-3 text-sm text-error">
              <XCircle className="h-4 w-4" />
              {t('settings.refused')}
            </div>
          ) : null}
          <Field
            label={t('settings.key')}
            hint={t('settings.keyHint')}
            error={error}
            aside={(
              <Button appearance="link" size="xs" onClick={() => void openUrl(JITEN_SETTINGS_URL)}>
                <ExternalLink className="h-3.5 w-3.5" />
                jiten.moe
              </Button>
            )}
          >
            {(id) => (
              <div className="flex gap-2">
                <input
                  id={id}
                  type="password"
                  className="input flex-1"
                  value={key}
                  onChange={(e) => setKey(e.target.value)}
                  placeholder="ak_…"
                  autoComplete="off"
                />
                <Button variant="primary" loading={busy} disabled={!key.trim()} onClick={() => void saveKey()}>
                  {t('settings.saveKey')}
                </Button>
              </div>
            )}
          </Field>
        </>
      )}

      <Toggle
        label={t('settings.mirror')}
        description={t('settings.mirrorHint')}
        checked={settings.jiten_mirror_logs}
        onChange={(value) => void updateSettings({ jiten_mirror_logs: value })}
      />
      {status && (status.mirror_queued > 0 || status.mirror_failed > 0) ? (
        <div className="flex flex-wrap items-center gap-3 px-3 text-xs text-base-content/70">
          <span>{t('settings.queue', { queued: status.mirror_queued, failed: status.mirror_failed })}</span>
          {status.mirror_failed > 0 ? (
            <Button appearance="outline" size="xs" onClick={() => void ipc.jitenRetryMirror()}>
              <RefreshCw className="h-3.5 w-3.5" />
              {t('common:retry')}
            </Button>
          ) : null}
        </div>
      ) : null}

      <Toggle
        label={t('settings.reader')}
        checked={settings.jiten_reader}
        onChange={(value) => void updateSettings({ jiten_reader: value })}
      />
      <Toggle
        label={t('settings.color')}
        checked={settings.jiten_color_words}
        disabled={!settings.jiten_reader}
        onChange={(value) => void updateSettings({ jiten_color_words: value })}
      />
      {settings.jiten_reader && settings.jiten_color_words ? <JitenWordStyleEditor /> : null}

      {connected ? (
        <Field label={t('settings.deck')} hint={decks?.length === 0 ? t('settings.noDecks') : undefined}>
          {(id) => (
            <select
              id={id}
              className="select w-full"
              value={settings.jiten_study_deck_id ?? ''}
              disabled={!decks || decks.length === 0}
              onChange={(e) => void updateSettings({ jiten_study_deck_id: e.target.value ? Number(e.target.value) : null })}
            >
              <option value="">{t('settings.deckNone')}</option>
              {(decks ?? []).map((deck) => (
                <option key={deck.id} value={deck.id}>{deck.name}</option>
              ))}
            </select>
          )}
        </Field>
      ) : null}
    </>
  );
}
