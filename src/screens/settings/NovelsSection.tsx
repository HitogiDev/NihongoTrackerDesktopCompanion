import { useEffect, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { open as openFile } from '@tauri-apps/plugin-dialog';
import { openUrl } from '@tauri-apps/plugin-opener';
import { Download, ExternalLink, FolderOpen, Search, X } from 'lucide-react';
import { MouseBindingsSettings } from '../../components/MouseBindingsSettings';
import { NativeHookTextFilters } from '../../components/NativeHookTextFilters';
import { QuickShotSettings } from '../../components/QuickShotSettings';
import { Button } from '../../components/ui/Button';
import { Field, Toggle } from '../../components/ui/Field';
import { SectionTitle } from '../../components/ui/Page';
import { ipc } from '../../lib/ipc';
import { useAppStore } from '../../store/useAppStore';
import { toast } from '../../store/useToastStore';
import type { Settings } from '../../lib/types';

type ToolKey = 'locale_emulator_path' | 'ntlea_path';

/** A path to a locale tool, typed or picked. Empty clears it. */
function ToolPath({ settings, setting, label }: { settings: Settings; setting: ToolKey; label: string }) {
  const { t } = useTranslation('settings');
  const updateSettings = useAppStore((s) => s.updateSettings);
  const value = settings[setting] ?? '';
  return (
    <div className="p-3">
      <Field label={label}>
        {(id) => (
          <div className="flex gap-2">
            <input
              id={id}
              className="input min-w-0 flex-1 font-mono text-sm"
              value={value}
              onChange={(e) => void updateSettings({ [setting]: e.target.value || null })}
              placeholder={'C:\\Tools\\tool.exe'}
            />
            <Button
              type="button"
              appearance="outline"
              aria-label={t('vn.browse')}
              onClick={async () => {
                const path = await openFile({ multiple: false, directory: false, filters: [{ name: 'exe', extensions: ['exe'] }] });
                if (typeof path === 'string') void updateSettings({ [setting]: path });
              }}
            >
              <FolderOpen className="h-4 w-4" />
            </Button>
            {value ? (
              <Button type="button" appearance="ghost" aria-label={t('vn.clear')} onClick={() => void updateSettings({ [setting]: null })}>
                <X className="h-4 w-4" />
              </Button>
            ) : null}
          </div>
        )}
      </Field>
    </div>
  );
}

const NTLEA_RELEASES = 'https://github.com/zxyacb/ntlea/releases';

/**
 * The paths of Locale Emulator and NTLEA. Empty paths are filled from the
 * usual folders when the section opens. Locale Emulator can be downloaded
 * from its official release (pinned by hash in `locale_tools.rs`).
 */
function LocaleTools({ settings }: { settings: Settings }) {
  const { t } = useTranslation('settings');
  const updateSettings = useAppStore((s) => s.updateSettings);
  const [searching, setSearching] = useState(false);
  const [installing, setInstalling] = useState(false);
  const searched = useRef(false);

  const search = async (manual: boolean) => {
    setSearching(true);
    try {
      const found = await ipc.detectLocaleTools();
      const patch: Partial<Settings> = {};
      if (found.localeEmulator && (manual || !settings.locale_emulator_path)) patch.locale_emulator_path = found.localeEmulator;
      if (found.ntlea && (manual || !settings.ntlea_path)) patch.ntlea_path = found.ntlea;
      const count = Object.keys(patch).length;
      if (count > 0) {
        await updateSettings(patch);
        toast.success(t('vn.tools.found', { count }));
      } else if (manual) {
        toast.info(t('vn.tools.notFound'));
      }
    } catch {
      if (manual) toast.error(t('vn.tools.notFound'));
    } finally {
      setSearching(false);
    }
  };

  useEffect(() => {
    if (searched.current || (settings.locale_emulator_path && settings.ntlea_path)) return;
    searched.current = true;
    void search(false);
    // Only once when the section opens. Later searches come from the button.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const install = async () => {
    setInstalling(true);
    try {
      await ipc.installLocaleEmulator();
      toast.success(t('vn.tools.installed'));
    } catch (error) {
      const key = String(error).replace(/^settings:/, '');
      toast.error(t(key as 'vn.tools.errors.offline', { defaultValue: String(error) }));
    } finally {
      setInstalling(false);
    }
  };

  return (
    <>
      <ToolPath settings={settings} setting="locale_emulator_path" label={t('vn.localeEmulator')} />
      {!settings.locale_emulator_path && (
        <div className="space-y-2 p-3">
          <Button type="button" size="sm" loading={installing} onClick={() => void install()}>
            {!installing && <Download className="h-4 w-4" />}
            {t('vn.tools.download')}
          </Button>
          <p className="text-xs text-base-content/70">{t('vn.tools.downloadHint')}</p>
        </div>
      )}
      <ToolPath settings={settings} setting="ntlea_path" label={t('vn.ntlea')} />
      {!settings.ntlea_path && (
        <div className="p-3">
          <Button type="button" size="sm" appearance="ghost" onClick={() => void openUrl(NTLEA_RELEASES).catch(() => undefined)}>
            <ExternalLink className="h-4 w-4" />
            {t('vn.tools.getNtlea')}
          </Button>
        </div>
      )}
      <div className="p-3">
        <Button type="button" size="sm" appearance="outline" loading={searching} onClick={() => void search(true)}>
          {!searching && <Search className="h-4 w-4" />}
          {t('vn.tools.search')}
        </Button>
      </div>
    </>
  );
}

/** Visual novels, games and the text that comes out of them. */
export function NovelsSection({ settings }: { settings: Settings }) {
  const { t } = useTranslation(['settings', 'common']);
  const updateSettings = useAppStore((s) => s.updateSettings);

  return (
    <>
      <SectionTitle>{t('vn.title')}</SectionTitle>
      <div className="surface p-2 divide-y divide-base-300/50">
        <Toggle
          label={t('vn.detect')}
          checked={settings.detect_visual_novels}
          onChange={(v) => void updateSettings({ detect_visual_novels: v })}
        />
        <Toggle
          label={t('vn.autoDetect')}
          description={t('vn.autoDetectHint')}
          checked={settings.vn_auto_detect}
          onChange={(v) => void updateSettings({ vn_auto_detect: v })}
        />
        {settings.vn_auto_detect ? (
          <Toggle
            label={t('vn.autoDetectSteam')}
            checked={settings.auto_detect_steam_games}
            onChange={(v) => void updateSettings({ auto_detect_steam_games: v })}
          />
        ) : null}
        {settings.vn_auto_detect ? (
          <div className="p-3">
            <Button
              size="sm"
              appearance="outline"
              onClick={async () => {
                const count = await ipc.clearIgnoredDetectedWorks();
                toast.success(t('vn.clearedIgnored', { count }));
              }}
            >
              {t('vn.clearIgnored')}
            </Button>
          </div>
        ) : null}
        <Toggle
          label={t('vn.requireFocus')}
          checked={settings.vn_require_focus}
          onChange={(v) => void updateSettings({ vn_require_focus: v })}
        />
        <Toggle
          label={t('vn.openTexthooker')}
          checked={settings.vn_open_texthooker}
          onChange={(v) => void updateSettings({ vn_open_texthooker: v })}
        />
        <Toggle
          label={t('vn.confirm')}
          checked={settings.vn_confirm_before_log}
          onChange={(v) => void updateSettings({ vn_confirm_before_log: v })}
        />
        <div className="p-3">
          <Field
            label={t('vn.afk')}
            hint={t('vn.afkHint')}
          >
            {(id) => (
              <input
                id={id}
                type="number"
                min={0}
                max={600}
                step={1}
                className="input w-32"
                value={settings.afk_timeout_secs}
                onChange={(e) => void updateSettings({ afk_timeout_secs: Number(e.target.value) })}
              />
            )}
          </Field>
        </div>
      </div>

      <SectionTitle>{t('game.title')}</SectionTitle>
      <div className="surface p-2 divide-y divide-base-300/50">
        <Toggle
          label={t('game.detect')}
          checked={settings.detect_games}
          onChange={(v) => void updateSettings({ detect_games: v })}
        />
        <p className="p-3 text-sm text-base-content/60">{t('game.rules')}</p>
      </div>

      <SectionTitle>{t('vn.launchers')}</SectionTitle>
      <div className="surface p-2 divide-y divide-base-300/50">
        <LocaleTools settings={settings} />
      </div>

      <QuickShotSettings settings={settings} />
      <MouseBindingsSettings settings={settings} />
      <NativeHookTextFilters />
    </>
  );
}
