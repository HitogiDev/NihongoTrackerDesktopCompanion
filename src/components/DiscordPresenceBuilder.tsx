import { useEffect, useRef, useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { useTranslation } from 'react-i18next';
import { RotateCcw } from 'lucide-react';
import { Button } from './ui/Button';
import { Field, Toggle } from './ui/Field';
import { ipc } from '../lib/ipc';
import type { PresenceTemplate } from '../lib/types';

/** Mirrors `presence_template::VARIABLES`. */
const VARIABLES = ['activity', 'title', 'section', 'progress', 'chars', 'lines', 'episode', 'pages'] as const;

const DEFAULTS: PresenceTemplate = {
  enabled: true,
  details: '{activity}',
  state: '{progress}',
  large_text: '{title}',
};

type Line = 'details' | 'state' | 'large_text';
const LINES: Line[] = ['details', 'state', 'large_text'];

/**
 * Line templates for the Discord presence. The draft is saved when a field
 * loses the focus, so typing does not write the settings on each key.
 */
export function DiscordPresenceBuilder({
  template,
  onChange,
}: {
  template: PresenceTemplate;
  onChange: (template: PresenceTemplate) => void;
}) {
  const { t } = useTranslation('discord');
  const [draft, setDraft] = useState(template);
  const [focused, setFocused] = useState<Line>('details');
  const inputs = useRef<Partial<Record<Line, HTMLInputElement | null>>>({});

  useEffect(() => setDraft(template), [template]);

  const preview = useQuery({
    queryKey: ['discord-template-preview', draft],
    queryFn: () => ipc.discordTemplatePreview(draft),
    enabled: draft.enabled,
    refetchInterval: 2000,
  });

  const commit = (next: PresenceTemplate) => {
    setDraft(next);
    onChange(next);
  };

  const insert = (name: string) => {
    const input = inputs.current[focused];
    const value = draft[focused];
    const start = input?.selectionStart ?? value.length;
    const end = input?.selectionEnd ?? value.length;
    const token = `{${name}}`;
    commit({ ...draft, [focused]: value.slice(0, start) + token + value.slice(end) });
    requestAnimationFrame(() => {
      input?.focus();
      input?.setSelectionRange(start + token.length, start + token.length);
    });
  };

  return (
    <>
      <Toggle
        label={t('builder.enable')}
        description={t('builder.enableHint')}
        checked={draft.enabled}
        onChange={(enabled) => commit({ ...draft, enabled })}
      />
      {draft.enabled ? (
        <div className="p-3 space-y-3">
          {LINES.map((line) => (
            <Field key={line} label={t(`builder.line.${line}`)}>
              {(id) => (
                <input
                  id={id}
                  ref={(node) => {
                    inputs.current[line] = node;
                  }}
                  className="input input-sm w-full font-mono focus:input-primary"
                  value={draft[line]}
                  maxLength={256}
                  onFocus={() => setFocused(line)}
                  onChange={(e) => setDraft({ ...draft, [line]: e.target.value })}
                  onBlur={() => onChange(draft)}
                />
              )}
            </Field>
          ))}

          <div className="space-y-1.5">
            <p className="text-xs text-base-content/70">{t('builder.variables')}</p>
            <div className="flex flex-wrap gap-1.5">
              {VARIABLES.map((name) => (
                <button
                  key={name}
                  type="button"
                  className="btn btn-xs btn-outline font-mono"
                  title={t(`builder.var.${name}`)}
                  // Keeps the focus and the caret in the line being edited.
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={() => insert(name)}
                >
                  {`{${name}}`}
                </button>
              ))}
            </div>
          </div>

          <div className="rounded-box border border-base-300 bg-base-300/40 p-3 leading-tight space-y-0.5">
            <p className="text-sm font-bold truncate">{preview.data?.details ?? ''}</p>
            <p className="text-sm truncate">{preview.data?.state ?? ''}</p>
            <p className="text-xs text-base-content/70 truncate">{preview.data?.largeText ?? ''}</p>
          </div>

          <Button size="sm" appearance="ghost" onClick={() => commit(DEFAULTS)}>
            <RotateCcw className="w-4 h-4" />
            {t('builder.reset')}
          </Button>
        </div>
      ) : null}
    </>
  );
}
