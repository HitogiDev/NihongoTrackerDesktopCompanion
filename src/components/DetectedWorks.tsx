import { useEffect, useState } from 'react';
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query';
import { useTranslation } from 'react-i18next';
import { listen } from '@tauri-apps/api/event';
import { Ban, Link2, Search } from 'lucide-react';
import { Button } from './ui/Button';
import { SectionTitle } from './ui/Page';
import { Spinner } from './ui/Spinner';
import { MediaSearchModal } from './MediaSearchModal';
import { getMediaTypeClasses } from '../constants/mediaColors';
import { logTypeLabel } from '../lib/format';
import { events, ipc } from '../lib/ipc';
import { toast } from '../store/useToastStore';
import type { DetectedWork, LinkMedia, MediaHit } from '../lib/types';

/** The stored search hit of a candidate, when there is one. */
function storedMatch(work: DetectedWork): LinkMedia | null {
  if (!work.mediaId) return null;
  return {
    contentId: work.mediaId,
    title: work.mediaTitle ?? work.query,
    mediaType: work.mediaType,
    image: work.image,
    isAdult: work.isAdult,
    isAdultImage: work.isAdultImage,
  };
}

function fromHit(hit: MediaHit, type: string): LinkMedia {
  return {
    contentId: hit.contentId,
    title: hit.title.contentTitleNative || hit.title.contentTitleRomaji || hit.title.contentTitleEnglish || hit.contentId,
    mediaType: type === 'game' ? 'game' : 'vn',
    image: hit.contentImage ?? hit.coverImage,
    isAdult: hit.isAdult,
    isAdultImage: hit.isAdultImage ?? null,
  };
}

/** Programs that look like a novel or a game but have no library entry. */
export function DetectedWorks() {
  const { t } = useTranslation(['queue', 'common']);
  const queryClient = useQueryClient();
  const [searching, setSearching] = useState<DetectedWork | null>(null);
  const works = useQuery({ queryKey: ['detected-works'], queryFn: ipc.listDetectedWorks });

  useEffect(() => {
    const off = listen(events.pending, () => {
      void queryClient.invalidateQueries({ queryKey: ['detected-works'] });
    });
    return () => void off.then((fn) => fn());
  }, [queryClient]);

  const refresh = () => {
    void queryClient.invalidateQueries({ queryKey: ['detected-works'] });
    void queryClient.invalidateQueries({ queryKey: ['pending'] });
    void queryClient.invalidateQueries({ queryKey: ['vn-apps'] });
  };

  const link = useMutation({
    mutationFn: ({ work, media }: { work: DetectedWork; media: LinkMedia }) =>
      ipc.linkDetectedWork(work.key, media, true),
    onSuccess: (_apps, { media }) => {
      toast.success(t('detected.linked', { title: media.title }));
      setSearching(null);
      refresh();
    },
    onError: (error) => toast.error(t('detected.failed', { message: String(error) })),
  });

  const ignore = useMutation({
    mutationFn: (work: DetectedWork) => ipc.ignoreDetectedWork(work.key),
    onSuccess: (_void, work) => {
      toast.success(t('detected.ignored', { name: work.key.split('#')[0] }));
      refresh();
    },
    onError: (error) => toast.error(t('detected.failed', { message: String(error) })),
  });

  const items = works.data ?? [];
  if (items.length === 0) return null;
  const busy = link.isPending || ignore.isPending;

  return (
    <>
      <SectionTitle aside={<span className="text-xs text-base-content/70">{items.length}</span>}>
        {t('detected.title')}
      </SectionTitle>
      <ul className="space-y-3">
        {items.map((work) => {
          const match = storedMatch(work);
          const type = getMediaTypeClasses(work.mediaType);
          const minutes = Math.floor(work.seconds / 60);
          return (
            <li key={work.key} className={`surface overflow-hidden border ${type.borderColor}`}>
              <div className={`h-1 w-full ${type.accentColor}`} />
              <div className="p-4 flex items-start gap-3">
                {match?.image ? (
                  <img src={match.image} alt="" className="w-12 h-16 object-cover rounded-field" />
                ) : null}
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap gap-1.5">
                    <span className={`badge badge-outline badge-sm ${type.color}`}>{logTypeLabel(work.mediaType)}</span>
                    <span className="badge badge-soft badge-sm">{work.source}</span>
                    {minutes > 0 ? (
                      <span className="badge badge-soft badge-sm">{t('detected.counted', { count: minutes })}</span>
                    ) : null}
                  </div>
                  <h3 className="font-bold mt-1.5 truncate">{match?.title ?? work.query}</h3>
                  <p className="text-xs text-base-content/70 mt-1 truncate" title={work.windowTitle}>
                    {work.key.split('#')[0]} · {work.windowTitle}
                  </p>
                  {!match ? (
                    <p className="text-xs mt-1 flex items-center gap-1.5 text-base-content/70">
                      {work.searched ? (
                        <span className="badge badge-warning badge-sm">{t('detected.noMatch')}</span>
                      ) : (
                        <>
                          <Spinner size="xs" />
                          {t('detected.searching')}
                        </>
                      )}
                    </p>
                  ) : null}
                </div>
                <div className="flex flex-col gap-1.5 shrink-0">
                  {match ? (
                    <Button
                      variant="primary"
                      size="sm"
                      disabled={busy}
                      title={t('detected.linkHint')}
                      onClick={() => link.mutate({ work, media: match })}
                    >
                      <Link2 className="w-4 h-4" />
                      {t('detected.link')}
                    </Button>
                  ) : null}
                  <Button size="sm" appearance="outline" disabled={busy} onClick={() => setSearching(work)}>
                    <Search className="w-4 h-4" />
                    {t('detected.search')}
                  </Button>
                  <Button size="sm" appearance="ghost" disabled={busy} onClick={() => ignore.mutate(work)}>
                    <Ban className="w-4 h-4" />
                    {t('detected.ignore')}
                  </Button>
                </div>
              </div>
            </li>
          );
        })}
      </ul>

      <MediaSearchModal
        open={searching !== null}
        onClose={() => setSearching(null)}
        mediaType={searching?.mediaType ?? 'vn'}
        initialQuery={searching?.query ?? ''}
        onPick={(hit, type) => {
          if (searching) link.mutate({ work: searching, media: fromHit(hit, type) });
        }}
      />
    </>
  );
}
