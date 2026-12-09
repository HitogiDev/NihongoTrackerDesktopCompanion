// Adapted from NihongoTracker/Frontend/src/components/ui/MultiSelectDropdown.tsx
// so the library filters look like the web immersion list. The menu goes in a
// portal: a parent with overflow would clip it otherwise.
import {
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type ReactNode,
} from 'react';
import { createPortal } from 'react-dom';
import { Check, ChevronDown } from 'lucide-react';
import { Button } from './Button';

/** Open state, closing on outside clicks and Esc, and a fixed position under the trigger. */
function usePopover(contentKey: unknown) {
  const [open, setOpen] = useState(false);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const [position, setPosition] = useState({ top: 0, left: 0, width: 224, maxHeight: 320 });

  useEffect(() => {
    if (!open) return;
    const closeOutside = (event: Event) => {
      const target = event.target as Node;
      if (!triggerRef.current?.contains(target) && !menuRef.current?.contains(target)) setOpen(false);
    };
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        setOpen(false);
        triggerRef.current?.focus();
      }
    };
    document.addEventListener('pointerdown', closeOutside);
    document.addEventListener('focusin', closeOutside);
    document.addEventListener('keydown', closeOnEscape);
    return () => {
      document.removeEventListener('pointerdown', closeOutside);
      document.removeEventListener('focusin', closeOutside);
      document.removeEventListener('keydown', closeOnEscape);
    };
  }, [open]);

  useLayoutEffect(() => {
    if (!open) return;
    const update = () => {
      const rect = triggerRef.current?.getBoundingClientRect();
      if (!rect) return;
      const width = Math.min(Math.max(rect.width, 224), window.innerWidth - 16);
      const below = window.innerHeight - rect.bottom - 12;
      const above = rect.top - 12;
      const desiredHeight = Math.min(menuRef.current?.scrollHeight ?? 360, 560);
      const openAbove = below < desiredHeight && above > below;
      const maxHeight = Math.max(0, Math.min(desiredHeight, openAbove ? above : below));
      setPosition({
        width,
        maxHeight,
        left: Math.max(8, Math.min(rect.left, window.innerWidth - width - 8)),
        top: openAbove ? rect.top - maxHeight - 4 : rect.bottom + 4,
      });
    };
    update();
    window.addEventListener('resize', update);
    window.addEventListener('scroll', update, true);
    return () => {
      window.removeEventListener('resize', update);
      window.removeEventListener('scroll', update, true);
    };
  }, [open, contentKey]);

  return { open, setOpen, triggerRef, menuRef, position };
}

interface TriggerProps {
  id: string;
  open: boolean;
  label: ReactNode;
  ariaLabel?: string;
  triggerRef: React.RefObject<HTMLButtonElement | null>;
  onToggle: () => void;
}

function Trigger({ id, open, label, ariaLabel, triggerRef, onToggle }: TriggerProps) {
  return (
    <button
      ref={triggerRef}
      type="button"
      className="btn btn-outline btn-sm w-full justify-between gap-2 font-normal"
      aria-label={ariaLabel}
      aria-haspopup="true"
      aria-expanded={open}
      aria-controls={open ? id : undefined}
      onClick={onToggle}
    >
      <span className="flex min-w-0 items-center gap-2 truncate">{label}</span>
      <ChevronDown className="h-4 w-4 shrink-0 opacity-70" />
    </button>
  );
}

export interface DropdownOption {
  value: string;
  label: ReactNode;
  /** The colour of the checkbox, for media types. */
  checkboxColor?: string;
}

interface MultiSelectDropdownProps {
  label: ReactNode;
  ariaLabel?: string;
  options: DropdownOption[];
  value: readonly string[];
  onChange: (value: string[]) => void;
  selectAllLabel: string;
  selectNoneLabel: string;
}

export function MultiSelectDropdown({ label, ariaLabel, options, value, onChange, selectAllLabel, selectNoneLabel }: MultiSelectDropdownProps) {
  const id = useId();
  const { open, setOpen, triggerRef, menuRef, position } = usePopover(options.length);
  return (
    <div className="flex-1 sm:flex-none">
      <Trigger id={id} open={open} label={label} ariaLabel={ariaLabel} triggerRef={triggerRef} onToggle={() => setOpen((previous) => !previous)} />
      {open
        ? createPortal(
          <div id={id} ref={menuRef} className="surface-raised z-[1000] overflow-y-auto p-3" style={{ position: 'fixed', ...position }}>
            <div className="mb-3 flex gap-2 border-b border-base-300 pb-3">
              <Button appearance="outline" size="xs" className="flex-1" onClick={() => onChange(options.map((option) => option.value))}>
                {selectAllLabel}
              </Button>
              <Button appearance="outline" size="xs" className="flex-1" onClick={() => onChange([])}>
                {selectNoneLabel}
              </Button>
            </div>
            <div className="flex flex-col gap-1">
              {options.map((option) => {
                const checked = value.includes(option.value);
                return (
                  <label
                    key={option.value}
                    className={`flex min-h-10 cursor-pointer items-center justify-between gap-3 rounded-box px-3 py-1.5 hover:bg-base-200 ${checked ? 'bg-base-200' : ''}`}
                  >
                    <span className="min-w-0 flex-1 text-sm">{option.label}</span>
                    <input
                      type="checkbox"
                      className="checkbox checkbox-primary checkbox-sm shrink-0 rounded-full"
                      style={option.checkboxColor ? ({ '--input-color': option.checkboxColor, color: 'var(--color-neutral-content)' } as CSSProperties) : undefined}
                      checked={checked}
                      onChange={(event) => onChange(event.target.checked ? [...value, option.value] : value.filter((item) => item !== option.value))}
                    />
                  </label>
                );
              })}
            </div>
          </div>,
          document.body,
        )
        : null}
    </div>
  );
}

interface SingleSelectDropdownProps {
  label: ReactNode;
  ariaLabel?: string;
  options: DropdownOption[];
  value: string;
  onChange: (value: string) => void;
}

/** A menu that picks one option and closes, like the web list's sort menu. */
export function SingleSelectDropdown({ label, ariaLabel, options, value, onChange }: SingleSelectDropdownProps) {
  const id = useId();
  const { open, setOpen, triggerRef, menuRef, position } = usePopover(options.length);
  return (
    <div className="flex-1 sm:flex-none">
      <Trigger id={id} open={open} label={label} ariaLabel={ariaLabel} triggerRef={triggerRef} onToggle={() => setOpen((previous) => !previous)} />
      {open
        ? createPortal(
          <div id={id} ref={menuRef} className="surface-raised z-[1000] overflow-y-auto" style={{ position: 'fixed', ...position }}>
          <ul role="menu" className="menu w-full p-2">
            {options.map((option) => (
              <li key={option.value}>
                <button
                  type="button"
                  role="menuitemradio"
                  aria-checked={option.value === value}
                  className={option.value === value ? 'menu-active justify-between' : 'justify-between'}
                  onClick={() => {
                    onChange(option.value);
                    setOpen(false);
                    triggerRef.current?.focus();
                  }}
                >
                  {option.label}
                  {option.value === value ? <Check className="h-4 w-4" /> : null}
                </button>
              </li>
            ))}
          </ul>
          </div>,
          document.body,
        )
        : null}
    </div>
  );
}
