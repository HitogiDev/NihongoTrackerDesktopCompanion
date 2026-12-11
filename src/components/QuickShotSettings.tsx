import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Field } from './ui/Field';
import { SectionTitle } from './ui/Page';
import { useAppStore } from '../store/useAppStore';
import { toast } from '../store/useToastStore';
import type { Settings } from '../lib/types';

/** Settings → Novels: the global shortcut that opens Quick Shot. */
export function QuickShotSettings({ settings }: { settings: Settings }) {
  const { t } = useTranslation(['quickShot', 'screenshots']);
  const updateSettings = useAppStore((s) => s.updateSettings);
  const [shortcut, setShortcut] = useState(settings.quick_shot_shortcut);
  useEffect(() => setShortcut(settings.quick_shot_shortcut), [settings.quick_shot_shortcut]);

  const save = async () => {
    const value = shortcut.trim();
    if (value === settings.quick_shot_shortcut) return;
    try {
      await updateSettings({ quick_shot_shortcut: value });
    } catch {
      toast.error(t('screenshots:errors.shortcut', { shortcut: value }));
    }
  };

  return (
    <>
      <SectionTitle>{t('title')}</SectionTitle>
      <div className="surface p-5">
        <Field label={t('shortcut')} hint={t('shortcutHint')}>
          {(id) => (
            <input
              id={id}
              className="input w-full max-w-xs font-mono focus:input-primary"
              placeholder="Ctrl+Shift+Q"
              value={shortcut}
              onChange={(e) => setShortcut(e.target.value)}
              onBlur={() => void save()}
            />
          )}
        </Field>
      </div>
    </>
  );
}
