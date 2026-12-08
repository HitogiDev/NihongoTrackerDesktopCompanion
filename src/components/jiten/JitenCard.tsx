import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { Ban, ListPlus, Plus, ShieldCheck } from 'lucide-react';
import { Button } from '../ui/Button';
import { PitchAccent } from '../PitchAccent';
import { ipc } from '../../lib/ipc';
import { miningError as formatMiningError } from '../../lib/mining';
import { furiganaParts, kanaReading, primaryState, type KnownStateName } from '../../lib/jitenTokens';
import { useAppStore } from '../../store/useAppStore';
import { useJitenStore } from '../../store/useJitenStore';
import type { JitenAction, JitenToken, JitenWord } from '../../lib/types';

const STATE_BADGE: Record<KnownStateName, string> = {
  new: 'badge-info',
  young: 'badge-warning',
  due: 'badge-warning',
  mature: 'badge-success',
  mastered: 'badge-success',
  blacklisted: 'badge-neutral',
  redundant: 'badge-ghost',
  suspended: 'badge-ghost',
};

const RATINGS = [
  { rating: 1, key: 'again', variant: 'error' },
  { rating: 2, key: 'hard', variant: 'warning' },
  { rating: 3, key: 'good', variant: 'success' },
  { rating: 4, key: 'easy', variant: 'primary' },
] as const;

/**
 * Jiten's card for the word under the pointer, above the local dictionaries:
 * reading, meanings, frequency, accent and the user's state, with the actions
 * JitenReader offers (grade, never forget, blacklist, add to a study deck) and
 * the usual Anki "+".
 */
export function JitenCard({
  word,
  token,
  sentence,
  miningContext,
}: {
  word: JitenWord;
  token: JitenToken;
  sentence: string;
  miningContext?: { lineId: string; contentId: string };
}) {
  const { t } = useTranslation(['jiten', 'dictionary']);
  const studyDeck = useAppStore((s) => s.settings?.jiten_study_deck_id ?? null);
  // A grade from another window recolours this card too.
  useJitenStore((s) => s.version);
  const current = useJitenStore.getState().word(word.word_id, word.reading_index) ?? word;
  const [busy, setBusy] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const state = primaryState(current.known_state);
  const parts = furiganaParts(current.reading || current.spelling);
  const bracketed = parts.some((part) => part.ruby);
  const kana = kanaReading(current.reading || current.spelling);
  const showReading = !bracketed && kana !== current.spelling;
  // Mastered is what never forget sets; both buttons undo their own state.
  const neverForgotten = current.known_state.includes(5);
  const blacklisted = current.known_state.includes(3);

  function act(id: string, action: JitenAction, done: string) {
    setBusy(id);
    setMessage(null);
    ipc
      .jitenWordAction(word.word_id, word.reading_index, action, sentence, miningContext?.contentId)
      .then((changed) => {
        useJitenStore.getState().applyState(changed);
        setMessage(done);
      })
      .catch((error) => setMessage(String(error) === 'jiten-no-deck' ? t('noDeck') : t('failed')))
      .finally(() => setBusy(null));
  }

  function mine() {
    setBusy('anki');
    setMessage(null);
    const meaning = current.meanings.map((m) => m.glosses.join(', ')).join('; ');
    void ipc
      .mineDictionaryEntry(current.spelling, kana, meaning, sentence, miningContext)
      .then(() => setMessage(t('dictionary:mined')))
      .catch((error) => setMessage(formatMiningError(error)))
      .finally(() => setBusy(null));
  }

  return (
    <article className="border-l-2 border-primary/60 pl-3" aria-label={t('card')}>
      <div className="flex items-start gap-2">
        <span className="min-w-0 flex-1 break-words text-3xl font-bold leading-tight text-primary" lang="ja">
          {bracketed ? (
            parts.map((part, index) =>
              part.ruby ? (
                <ruby key={index}>
                  {part.text}
                  <rt className="text-xs font-normal text-base-content/60">{part.ruby}</rt>
                </ruby>
              ) : (
                <span key={index}>{part.text}</span>
              ),
            )
          ) : (
            <ruby>
              {current.spelling}
              {showReading ? <rt className="text-xs font-normal text-base-content/60">{kana}</rt> : null}
            </ruby>
          )}
        </span>
        <Button
          appearance="ghost"
          size="sm"
          shape="circle"
          className="flex-none text-base-content"
          aria-label={t('dictionary:mineToAnki')}
          disabled={busy !== null}
          onClick={mine}
        >
          <Plus className="h-4 w-4" />
        </Button>
      </div>

      <div className="mt-2 flex flex-wrap items-center gap-1.5 text-xs">
        <span className="font-semibold text-base-content/55">Jiten</span>
        <span className={`badge badge-sm ${STATE_BADGE[state]}`}>{t(`state.${state}`)}</span>
        {current.is_leech ? <span className="badge badge-sm badge-error badge-outline">{t('leech')}</span> : null}
        {current.frequency_rank ? (
          <span className="rounded border border-base-content/20 px-1.5 tabular-nums leading-5">
            {t('rank', { rank: current.frequency_rank })}
          </span>
        ) : null}
      </div>

      {current.pitch_accents.length > 0 ? (
        <div className="mt-2 flex flex-wrap gap-x-4 gap-y-1">
          {current.pitch_accents.map((position, index) => (
            <PitchAccent
              key={`${position}-${index}`}
              reading={kana}
              pitch={{ dictionary: 'Jiten', position, pattern: '' }}
            />
          ))}
        </div>
      ) : null}

      {token.conjugations.length > 0 ? (
        <p className="mt-1.5 text-xs text-base-content/60">
          {t('dictionary:process')}: {token.conjugations.join(' → ')}
        </p>
      ) : null}

      <ol className="mt-3 list-decimal space-y-1 pl-5 text-sm leading-6 selectable">
        {current.meanings.map((meaning, index) => (
          <li key={index}>
            {meaning.parts_of_speech.length > 0 ? (
              <span className="mr-1.5 text-xs text-base-content/55">{meaning.parts_of_speech.join(', ')}</span>
            ) : null}
            {meaning.glosses.join('; ')}
          </li>
        ))}
      </ol>

      <div className="mt-3 flex flex-wrap items-center gap-1">
        {RATINGS.map(({ rating, key, variant }) => (
          <Button
            key={key}
            size="xs"
            appearance="soft"
            variant={variant}
            loading={busy === key}
            disabled={busy !== null}
            onClick={() => act(key, { kind: 'review', rating }, t('graded'))}
          >
            {t(`rating.${key}`)}
          </Button>
        ))}
        <span className="mx-1 h-4 w-px bg-base-content/15" aria-hidden />
        <Button
          size="xs"
          appearance="ghost"
          loading={busy === 'neverForget'}
          disabled={busy !== null}
          onClick={() =>
            act(
              'neverForget',
              { kind: 'never_forget', remove: neverForgotten },
              t(neverForgotten ? 'neverForgetRemoved' : 'neverForgotten'),
            )
          }
        >
          <ShieldCheck className="h-3.5 w-3.5" />
          {t(neverForgotten ? 'removeNeverForget' : 'neverForget')}
        </Button>
        <Button
          size="xs"
          appearance="ghost"
          loading={busy === 'blacklist'}
          disabled={busy !== null}
          onClick={() =>
            act('blacklist', { kind: 'blacklist', remove: blacklisted }, t(blacklisted ? 'unblacklisted' : 'blacklisted'))
          }
        >
          <Ban className="h-3.5 w-3.5" />
          {t(blacklisted ? 'removeBlacklist' : 'blacklist')}
        </Button>
        {studyDeck !== null ? (
          <Button
            size="xs"
            appearance="ghost"
            loading={busy === 'deck'}
            disabled={busy !== null}
            onClick={() => act('deck', { kind: 'add_to_deck' }, t('addedToDeck'))}
          >
            <ListPlus className="h-3.5 w-3.5" />
            {t('addToDeck')}
          </Button>
        ) : null}
      </div>
      {message ? <p role="status" className="mt-2 text-xs text-info">{message}</p> : null}
    </article>
  );
}
