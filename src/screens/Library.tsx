import { useMemo, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useTranslation } from 'react-i18next';
import {
  ArrowDown,
  ArrowUp,
  Ban,
  BookOpenText,
  Circle,
  CircleCheck,
  Clock,
  Filter,
  Gamepad2,
  Grid2X2,
  Link2,
  List,
  ListFilter,
  Pencil,
  Play,
  Plus,
  Search,
  Star,
  Terminal,
  Trash2,
  type LucideIcon,
} from 'lucide-react';
import { Button } from '../components/ui/Button';
import { MultiSelectDropdown, SingleSelectDropdown } from '../components/ui/MultiSelectDropdown';
import { MEDIA_TYPE_CLASSES, MEDIA_TYPE_COLORS } from '../constants/mediaColors';
import { EmptyState, ErrorState } from '../components/ui/Empty';
import { Modal } from '../components/ui/Modal';
import { Page, SectionTitle } from '../components/ui/Page';
import { useContextMenu, type ContextMenuItem } from '../components/ContextMenu';
import { VnAppModal } from '../components/VnAppModal';
import { ipc } from '../lib/ipc';
import { formatMinutes } from '../lib/format';
import {
  cardStatus,
  filterCards,
  LIBRARY_SORTS,
  libraryCards,
  LIBRARY_TYPES,
  librarySummary,
  sortCards,
  STATUS_FILTERS,
  type CardStatus,
  type LibraryCard,
  type LibrarySort,
  type LibraryType,
  type StatusFilter,
} from '../lib/library';
import { useAppStore } from '../store/useAppStore';
import { toast } from '../store/useToastStore';
import i18n from '../i18n';
import type { VnApp } from '../lib/types';

type LibraryView = 'grid' | 'list';
interface Options {
  view: LibraryView;
  sort: LibrarySort;
  descending: boolean;
  statuses: StatusFilter[];
  types: LibraryType[];
}

const OPTIONS_KEY = 'library:options';
const LEGACY_VIEW_KEY = 'library:view';
const GRID = 'grid grid-cols-[repeat(auto-fill,minmax(9rem,1fr))] gap-x-4 gap-y-6';

// The same icons as the web immersion list.
const STATUS_ICONS: Record<StatusFilter, LucideIcon> = {
  reading: Play,
  completed: CircleCheck,
  paused: Clock,
  dropped: Ban,
  planning: Star,
  none: Circle,
};

/** The chosen values of a stored set, or `fallback`. Old options kept one value, or "all". */
function storedSet<T extends string>(list: unknown, single: unknown, allowed: readonly T[]): T[] {
  if (Array.isArray(list)) return allowed.filter((value) => list.includes(value));
  if (allowed.includes(single as T)) return [single as T];
  return [...allowed];
}

function storedOptions(): Options {
  const fallback: Options = { view: 'grid', sort: 'mostRead', descending: true, statuses: [...STATUS_FILTERS], types: [...LIBRARY_TYPES] };
  try {
    const raw = JSON.parse(localStorage.getItem(OPTIONS_KEY) ?? 'null') as (Partial<Options> & { status?: unknown; type?: unknown }) | null;
    const legacy = localStorage.getItem(LEGACY_VIEW_KEY) === 'list' ? 'list' : 'grid';
    return {
      view: raw?.view === 'list' || raw?.view === 'grid' ? raw.view : legacy,
      sort: LIBRARY_SORTS.includes(raw?.sort as LibrarySort) ? (raw!.sort as LibrarySort) : fallback.sort,
      descending: typeof raw?.descending === 'boolean' ? raw.descending : fallback.descending,
      statuses: storedSet(raw?.statuses, raw?.status, STATUS_FILTERS),
      types: storedSet(raw?.types, raw?.type, LIBRARY_TYPES),
    };
  } catch {
    return fallback;
  }
}

function rememberOptions(options: Options) {
  try {
    localStorage.setItem(OPTIONS_KEY, JSON.stringify(options));
  } catch {
    // Without storage the defaults come back next time. Nothing else depends on it.
  }
}

const BADGES: Record<Exclude<CardStatus, 'none'>, string> = {
  nowReading: 'badge badge-success badge-sm font-semibold shadow-sm',
  reading: 'badge badge-primary badge-sm font-semibold shadow-sm',
  completed: 'badge badge-sm border-0 bg-neutral/80 font-semibold text-success shadow-sm backdrop-blur-sm',
  paused: 'badge badge-warning badge-sm font-semibold shadow-sm',
  dropped: 'badge badge-sm border-0 bg-neutral/80 font-semibold text-neutral-content shadow-sm backdrop-blur-sm',
  planning: 'badge badge-sm border-0 bg-neutral/80 font-semibold text-neutral-content shadow-sm backdrop-blur-sm',
};

function StatusBadge({ status, className = '' }: { status: CardStatus; className?: string }) {
  const { t } = useTranslation('library');
  if (status === 'none') return null;
  return <span className={`${BADGES[status]} ${className}`}>{t(`status.${status}`)}</span>;
}

export default function LibraryScreen() {
  const { t } = useTranslation(['library', 'common']);
  const queryClient = useQueryClient();
  const nowExe = useAppStore((state) => state.tracker?.vn?.exe ?? null);
  const [adding, setAdding] = useState(false);
  const [editing, setEditing] = useState<VnApp | null>(null);
  const [deleting, setDeleting] = useState<VnApp | null>(null);
  const [options, setOptions] = useState<Options>(storedOptions);
  const [search, setSearch] = useState('');

  const update = (patch: Partial<Options>) => {
    setOptions((current) => {
      const next = { ...current, ...patch };
      rememberOptions(next);
      return next;
    });
  };

  const apps = useQuery({ queryKey: ['vn-apps'], queryFn: ipc.listVnApps });
  const mappings = useQuery({ queryKey: ['title-maps'], queryFn: ipc.listTitleMappings });
  // Without an account or a connection the cards still show, without figures.
  const progress = useQuery({ queryKey: ['library-progress'], queryFn: ipc.libraryProgress, retry: false, staleTime: 60_000 });

  const save = useMutation({
    mutationFn: (entry: VnApp) => ipc.upsertVnApp(entry),
    onSuccess: (data, entry) => {
      queryClient.setQueryData(['vn-apps'], data);
      setAdding(false);
      setEditing(null);
      toast.success(t('toast.saved', { title: entry.media_title }));
    },
    onError: (error) => toast.error(t('toast.saveFailed', { message: String(error) })),
  });

  const remove = useMutation({
    mutationFn: (app: VnApp) => ipc.deleteVnApp(app.exe),
    onSuccess: (data, app) => {
      queryClient.setQueryData(['vn-apps'], data);
      setDeleting(null);
      toast.success(t('toast.removed', { title: app.media_title }));
    },
    onError: (error) => toast.error(t('toast.removeFailed', { message: String(error) })),
  });

  const cards = useMemo(
    () => libraryCards(apps.data ?? [], progress.data?.works ?? [], nowExe),
    [apps.data, progress.data, nowExe],
  );
  const shown = useMemo(
    () => sortCards(filterCards(cards, { text: search, types: options.types, statuses: options.statuses }), options.sort, options.descending),
    [cards, search, options],
  );
  const summary = librarySummary(shown);
  const hasFigures = Boolean(progress.data);
  const clearFilters = () => {
    setSearch('');
    update({ types: [...LIBRARY_TYPES], statuses: [...STATUS_FILTERS] });
  };

  const typeLabel = options.types.length === 0
    ? t('filter.noTypes')
    : options.types.length === LIBRARY_TYPES.length
      ? t('filter.allTypes')
      : options.types.length === 1
        ? t(`common:logType.${options.types[0]}`)
        : t('filter.typesCount', { count: options.types.length });
  const TypeIcon = options.types.length === 1 ? Gamepad2 : Filter;
  const statusLabel = t('filter.statusLabel', {
    status: options.statuses.length === 0
      ? t('filter.noStatuses')
      : options.statuses.length === STATUS_FILTERS.length
        ? t('filter.allStatuses')
        : options.statuses.length === 1
          ? t(`filter.statuses.${options.statuses[0]}`)
          : t('filter.statusesCount', { count: options.statuses.length }),
  });
  const StatusIcon = options.statuses.length === 1 ? STATUS_ICONS[options.statuses[0]] : CircleCheck;

  return (
    <Page
      title={t('title')}
      description={t('subtitle')}
      actions={
        <Button variant="primary" size="sm" onClick={() => setAdding(true)}>
          <Plus className="w-4 h-4" />
          {t('common:add')}
        </Button>
      }
    >
      <div className="surface p-4">
        <label className="input w-full">
          <Search className="h-4 w-4 opacity-70" />
          <input
            type="search"
            className="grow"
            value={search}
            onChange={(event) => setSearch(event.target.value)}
            placeholder={t('filter.search')}
            aria-label={t('filter.search')}
          />
        </label>

        <div className="mt-3 flex flex-wrap items-center gap-2">
          <MultiSelectDropdown
            ariaLabel={t('filter.type')}
            label={<><TypeIcon className="h-4 w-4 shrink-0" />{typeLabel}</>}
            value={options.types}
            onChange={(types) => update({ types: types as LibraryType[] })}
            options={LIBRARY_TYPES.map((type) => ({
              value: type,
              checkboxColor: MEDIA_TYPE_COLORS[type],
              label: (
                <span className="flex items-center gap-3">
                  <Gamepad2 aria-hidden="true" className={`h-4 w-4 shrink-0 ${MEDIA_TYPE_CLASSES[type].color}`} />
                  {t(`common:logType.${type}`)}
                </span>
              ),
            }))}
            selectAllLabel={t('filter.selectAll')}
            selectNoneLabel={t('filter.selectNone')}
          />
          <MultiSelectDropdown
            ariaLabel={t('filter.status')}
            label={<><StatusIcon className="h-4 w-4 shrink-0" />{statusLabel}</>}
            value={options.statuses}
            onChange={(statuses) => update({ statuses: statuses as StatusFilter[] })}
            options={STATUS_FILTERS.map((status) => {
              const Icon = STATUS_ICONS[status];
              return {
                value: status,
                label: (
                  <span className="flex items-center gap-3">
                    <Icon aria-hidden="true" className="h-4 w-4 shrink-0" />
                    {t(`filter.statuses.${status}`)}
                  </span>
                ),
              };
            })}
            selectAllLabel={t('filter.selectAll')}
            selectNoneLabel={t('filter.selectNone')}
          />
          <div className="flex items-center gap-1">
            <SingleSelectDropdown
              ariaLabel={t('sort.label')}
              label={<><ListFilter className="h-4 w-4 shrink-0" />{t('sort.current', { sort: t(`sort.${options.sort}`) })}</>}
              value={options.sort}
              onChange={(sort) => update({ sort: sort as LibrarySort })}
              options={LIBRARY_SORTS.map((sort) => ({ value: sort, label: t(`sort.${sort}`) }))}
            />
            <button
              type="button"
              className="btn btn-outline btn-sm btn-square"
              aria-label={options.descending ? t('sort.descending') : t('sort.ascending')}
              title={options.descending ? t('sort.descending') : t('sort.ascending')}
              onClick={() => update({ descending: !options.descending })}
            >
              {options.descending ? <ArrowDown className="h-4 w-4" /> : <ArrowUp className="h-4 w-4" />}
            </button>
          </div>
          <div className="join ml-auto">
            <button type="button" className={options.view === 'grid' ? 'join-item btn btn-primary btn-sm' : 'join-item btn btn-outline btn-sm'} aria-label={t('view.grid')} title={t('view.grid')} aria-pressed={options.view === 'grid'} onClick={() => update({ view: 'grid' })}><Grid2X2 className="h-4 w-4" /></button>
            <button type="button" className={options.view === 'list' ? 'join-item btn btn-primary btn-sm' : 'join-item btn btn-outline btn-sm'} aria-label={t('view.list')} title={t('view.list')} aria-pressed={options.view === 'list'} onClick={() => update({ view: 'list' })}><List className="h-4 w-4" /></button>
          </div>
        </div>

        {apps.data && apps.data.length > 0 ? (
          <p className="mt-4 border-t border-base-300 pt-3 text-sm text-base-content/70">
            {t('summary.showing', { shown: summary.count, total: apps.data.length })}
            {search.trim() ? t('summary.showingFor', { query: search.trim() }) : null}
            {hasFigures ? <> · {t('summary.read', { time: formatMinutes(summary.minutes) })} · {t('summary.completed', { count: summary.completed })}</> : null}
            {progress.data?.cached ? <> · {t('summary.cached')}</> : null}
          </p>
        ) : null}
      </div>

      {apps.isPending ? (
        <ul className={GRID} aria-busy="true" aria-label={t('common:loading')}>
          {Array.from({ length: 6 }, (_, index) => (
            <li key={index}>
              <div className="skeleton aspect-[2/3] w-full rounded-box bg-base-100" />
              <div className="skeleton mt-3 h-3.5 w-4/5 bg-base-100" />
              <div className="skeleton mt-2 h-3 w-1/3 bg-base-100" />
            </li>
          ))}
        </ul>
      ) : apps.isError ? (
        <div className="surface">
          <ErrorState title={t('loadFailed')} error={apps.error} retrying={apps.isFetching} onRetry={() => void apps.refetch()} />
        </div>
      ) : shown.length === 0 && (apps.data ?? []).length > 0 ? (
        <div className="surface">
          <EmptyState
            icon={Search}
            title={t('filter.noMatches')}
            action={<Button size="sm" appearance="outline" onClick={clearFilters}>{t('filter.clear')}</Button>}
          />
        </div>
      ) : shown.length === 0 ? (
        <div className="surface">
          <EmptyState
            icon={BookOpenText}
            title={t('empty')}
            description={t('emptyBody')}
            action={
              <Button variant="primary" size="sm" onClick={() => setAdding(true)}>
                <Plus className="w-4 h-4" />
                {t('addFirst')}
              </Button>
            }
          />
        </div>
      ) : options.view === 'grid' ? (
        <ul className={GRID}>
          {shown.map((card) => <WorkCard key={card.app.exe} card={card} hasFigures={hasFigures} onEdit={setEditing} onRemove={setDeleting} />)}
        </ul>
      ) : (
        <ul className="space-y-2">
          {shown.map((card) => <WorkRow key={card.app.exe} card={card} hasFigures={hasFigures} onEdit={setEditing} onRemove={setDeleting} />)}
        </ul>
      )}

      {(mappings.data ?? []).length > 0 ? (
        <>
          <SectionTitle>{t('manualMappings')}</SectionTitle>
          <ul className="space-y-1.5">
            {(mappings.data ?? []).map(({ title, media }) => (
              <li key={title} className="flex items-center gap-3 px-3 py-2 rounded-field bg-base-100/60">
                <Link2 className="w-4 h-4 text-base-content/40 shrink-0" />
                <span className="text-sm truncate flex-1">{title}</span>
                <span className="text-xs text-base-content/60 truncate max-w-[40%]">{media?.title}</span>
                <Button size="xs" appearance="ghost" onClick={() => void ipc.deleteTitleMapping(title).then(() => mappings.refetch())}>
                  <Trash2 className="w-3 h-3" />
                </Button>
              </li>
            ))}
          </ul>
        </>
      ) : null}

      <VnAppModal
        open={adding || Boolean(editing)}
        initial={editing}
        onClose={() => {
          setAdding(false);
          setEditing(null);
        }}
        onSave={(entry) => save.mutate(entry)}
        saving={save.isPending}
      />
      <Modal
        open={Boolean(deleting)}
        onClose={() => setDeleting(null)}
        title={t('actions.confirmTitle')}
        actions={
          <>
            <Button appearance="ghost" disabled={remove.isPending} onClick={() => setDeleting(null)}>
              {t('common:cancel')}
            </Button>
            <Button
              variant="error"
              loading={remove.isPending}
              onClick={() => {
                if (deleting) remove.mutate(deleting);
              }}
            >
              <Trash2 className="h-4 w-4" />
              {t('common:delete')}
            </Button>
          </>
        }
      >
        <p>{t('actions.confirmBody', { title: deleting?.media_title ?? '' })}</p>
      </Modal>
    </Page>
  );
}

interface CardProps {
  card: LibraryCard;
  hasFigures: boolean;
  onEdit: (app: VnApp) => void;
  onRemove: (app: VnApp) => void;
}

/** The actions of a work, for its context menu. */
function useWorkMenu({ card, onEdit, onRemove }: CardProps) {
  const { t } = useTranslation(['library', 'common']);
  const { app } = card;
  return useContextMenu(t('menu', { title: app.media_title }), () => {
    const items: ContextMenuItem[] = [];
    if (app.launch_path) items.push({ id: 'play', label: t('launch.game'), icon: Play, onSelect: () => void ipc.launchWork(app.exe).catch(launchFailed) });
    if (app.hooker_path) items.push({ id: 'hooker', label: t('launch.hooker'), icon: Terminal, onSelect: () => void ipc.launchProgram(app.hooker_path!).catch(launchFailed) });
    items.push({ id: 'edit', label: t('common:edit'), icon: Pencil, onSelect: () => onEdit(app) });
    items.push({ id: 'remove', label: t('common:delete'), icon: Trash2, onSelect: () => onRemove(app) });
    return items;
  });
}

function Meta({ card, hasFigures }: { card: LibraryCard; hasFigures: boolean }) {
  const { t } = useTranslation('library');
  return (
    <p className="mt-0.5 text-xs text-base-content/70">
      {hasFigures ? (card.minutes > 0 ? t('card.read', { time: formatMinutes(card.minutes) }) : t('card.notRead')) : null}
      {!card.app.enabled ? <>{hasFigures ? ' · ' : ''}{t('disabled')}</> : null}
    </p>
  );
}

function WorkCard(props: CardProps) {
  const { t } = useTranslation('library');
  const { card, hasFigures, onEdit, onRemove } = props;
  const { app } = card;
  const status = cardStatus(card);
  const context = useWorkMenu(props);
  return (
    <li className="group/card relative" onContextMenu={context.onContextMenu}>
      {context.menu}
      <div
        className={`relative aspect-[2/3] overflow-hidden rounded-box bg-base-200 shadow-sm motion-safe:transition motion-safe:duration-200 motion-safe:ease-out group-hover/card:shadow-lg motion-safe:group-hover/card:-translate-y-1 ${
          card.nowReading ? 'ring-2 ring-success' : 'ring-1 ring-base-content/5'
        }`}
      >
        {app.image ? (
          <img src={app.image} alt="" loading="lazy" className="h-full w-full object-cover" />
        ) : (
          <div className="flex h-full w-full items-center justify-center">
            <BookOpenText className="h-8 w-8 text-base-content/40" />
          </div>
        )}
        {app.launch_path ? (
          <button
            type="button"
            className="group/play absolute inset-0 grid place-items-center bg-neutral/0 focus-visible:bg-neutral/30 focus-visible:outline-none motion-safe:transition-colors group-hover/card:bg-neutral/30"
            aria-label={t('launch.run', { title: app.media_title })}
            title={t('launch.run', { title: app.media_title })}
            onClick={() => void ipc.launchWork(app.exe).catch(launchFailed)}
          >
            <span className="grid h-12 w-12 scale-90 place-items-center rounded-full bg-base-100/90 text-base-content opacity-0 shadow-lg motion-safe:transition group-hover/card:scale-100 group-hover/card:opacity-100 group-focus-visible/play:scale-100 group-focus-visible/play:opacity-100">
              <Play className="ml-0.5 h-5 w-5" aria-hidden="true" />
            </span>
          </button>
        ) : null}
        <StatusBadge status={status} className="pointer-events-none absolute left-2 top-2" />
        <div className="absolute right-2 top-2 z-10 flex flex-col gap-1 opacity-100 motion-safe:transition-opacity sm:opacity-0 sm:group-hover/card:opacity-100 sm:group-focus-within/card:opacity-100">
          <Button size="xs" appearance="ghost" shape="square" className="bg-base-100/90 shadow-sm" aria-label={t('actions.edit', { title: app.media_title })} title={t('actions.edit', { title: app.media_title })} onClick={() => onEdit(app)}>
            <Pencil className="h-3.5 w-3.5" />
          </Button>
          <Button size="xs" variant="error" appearance="ghost" shape="square" className="bg-base-100/90 shadow-sm" aria-label={t('actions.remove', { title: app.media_title })} title={t('actions.remove', { title: app.media_title })} onClick={() => onRemove(app)}>
            <Trash2 className="h-3.5 w-3.5" />
          </Button>
        </div>
      </div>
      <h3 className="mt-2.5 line-clamp-2 text-sm font-medium leading-snug" title={app.media_title}>{app.media_title}</h3>
      <Meta card={card} hasFigures={hasFigures} />
    </li>
  );
}

function WorkRow(props: CardProps) {
  const { t } = useTranslation(['library', 'common']);
  const { card, hasFigures, onEdit, onRemove } = props;
  const { app } = card;
  const context = useWorkMenu(props);
  return (
    <li className={`surface flex items-center gap-3 p-3 ${card.nowReading ? 'ring-2 ring-success' : ''}`} onContextMenu={context.onContextMenu}>
      {context.menu}
      {app.image ? (
        <img src={app.image} alt="" loading="lazy" className="h-16 w-11 shrink-0 rounded-field object-cover" />
      ) : (
        <div className="flex h-16 w-11 shrink-0 items-center justify-center rounded-field bg-base-200">
          <BookOpenText className="h-4 w-4 text-base-content/40" />
        </div>
      )}
      <div className="min-w-0 flex-1">
        <div className="flex min-w-0 items-center gap-2">
          <h3 className="truncate font-semibold">{app.media_title}</h3>
          <StatusBadge status={cardStatus(card)} />
        </div>
        <p className="truncate font-mono text-xs text-base-content/60">{app.exe}</p>
        <Meta card={card} hasFigures={hasFigures} />
      </div>
      <div className="flex shrink-0 items-center gap-1">
        {app.launch_path ? <Button size="xs" variant="primary" onClick={() => void ipc.launchWork(app.exe).catch(launchFailed)}><Play className="h-3 w-3" />{t('launch.game')}</Button> : null}
        {app.hooker_path ? <Button size="xs" appearance="outline" onClick={() => void ipc.launchProgram(app.hooker_path!).catch(launchFailed)}>{t('launch.hooker')}</Button> : null}
        <Button size="xs" appearance="ghost" shape="square" aria-label={t('actions.edit', { title: app.media_title })} onClick={() => onEdit(app)}><Pencil className="h-3.5 w-3.5" /></Button>
        <Button size="xs" appearance="ghost" shape="square" aria-label={t('actions.remove', { title: app.media_title })} onClick={() => onRemove(app)}><Trash2 className="h-3.5 w-3.5" /></Button>
      </div>
    </li>
  );
}

function launchFailed(error: unknown) {
  // Rust returns an i18n key for the failures that it knows.
  const raw = String(error);
  const message = raw.startsWith('errors.') ? i18n.t(`library:${raw}`) : raw;
  toast.error(i18n.t('library:toast.launchFailed', { message }));
}
