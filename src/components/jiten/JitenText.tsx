import { useJitenStore, useWordStyle } from '../../store/useJitenStore';
import { kanaReading, segments, wordKey } from '../../lib/jitenTokens';
import { iPlusOneKey, isUnknown, wordClasses } from '../../lib/wordStyle';
import type { JitenToken } from '../../lib/types';

/**
 * A line of text cut into Jiten's words, each a span with one `jw-<state>`
 * class per thing it is (states, frequent, i+1, accent); the rules come from
 * the word style (`JitenWordStyle`). Only text nodes inside, so
 * `textHitAtPoint` still measures offsets in the whole line and the hover
 * lookups work as on plain text. With no tokens it is the plain text.
 *
 * `tokens` given: those (a manga line, already cut per line). Otherwise the
 * tokens Jiten returned for `text`.
 */
export function JitenText({ text, tokens, color }: { text: string; tokens?: JitenToken[]; color: boolean }) {
  // Re-renders when a parse lands or a word changes state.
  useJitenStore((s) => s.version);
  const style = useWordStyle();
  const store = useJitenStore.getState();
  const own = tokens ?? store.tokens(text);
  if (!own || own.length === 0) return <>{text}</>;
  const parts = segments(text, own);
  const wordOf = (token: JitenToken) => store.word(token.word_id, token.reading_index);
  const words = parts.flatMap((part) => (part.token ? [part.token] : []));
  const iPlusOne = color
    ? iPlusOneKey(
        words,
        (token) => isUnknown(wordOf(token)?.known_state ?? []),
        (token) => wordKey(token.word_id, token.reading_index),
      )
    : null;
  return (
    <>
      {parts.map((part, index) => {
        if (!part.token) return part.text;
        const word = color ? wordOf(part.token) : undefined;
        const className = word
          ? wordClasses(
              {
                knownState: word.known_state,
                frequencyRank: word.frequency_rank ?? null,
                kana: kanaReading(word.reading || word.spelling),
                pitch: word.pitch_accents[0],
              },
              style.frequentRank,
              iPlusOne === wordKey(part.token.word_id, part.token.reading_index),
            )
          : 'jiten-word';
        return (
          <span key={index} className={className}>
            {part.text}
          </span>
        );
      })}
    </>
  );
}
