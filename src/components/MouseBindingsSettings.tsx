import { useTranslation } from 'react-i18next';
import { Field } from './ui/Field';
import { SectionTitle } from './ui/Page';
import { useAppStore } from '../store/useAppStore';
import type { MouseAction, MouseBindings, Settings } from '../lib/types';

const BUTTONS = ['middle', 'back', 'forward'] as const satisfies ReadonlyArray<keyof MouseBindings>;
const ACTIONS = [
  'none',
  'screenshot',
  'quick_shot',
  'mine_latest',
  'toggle_overlay',
  'overlay_interaction',
] as const satisfies ReadonlyArray<MouseAction>;

/** Settings → Novels: what each extra mouse button does while the game is in front. */
export function MouseBindingsSettings({ settings }: { settings: Settings }) {
  const { t } = useTranslation('settings');
  const updateSettings = useAppStore((s) => s.updateSettings);
  const supported = useAppStore((s) => s.tracker?.capabilities.mouse_buttons ?? false);
  if (!supported) return null;

  return (
    <>
      <SectionTitle>{t('mouse.title')}</SectionTitle>
      <div className="surface grid gap-3 p-5 sm:grid-cols-3">
        {BUTTONS.map((button) => (
          <Field key={button} label={t(`mouse.buttons.${button}`)}>
            {(id) => (
              <select
                id={id}
                className="select select-sm w-full"
                value={settings.mouse_bindings[button]}
                onChange={(e) => void updateSettings({
                  mouse_bindings: { ...settings.mouse_bindings, [button]: e.target.value as MouseAction },
                })}
              >
                {ACTIONS.map((action) => (
                  <option key={action} value={action}>{t(`mouse.actions.${action}`)}</option>
                ))}
              </select>
            )}
          </Field>
        ))}
      </div>
    </>
  );
}
