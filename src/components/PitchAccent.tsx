import type { DictionaryPitch } from '../lib/bindings/DictionaryPitch';
import { pitchShape } from '../lib/pitch';

/** The reading with a line over its high morae and a hook where the pitch falls. */
export function PitchAccent({ reading, pitch }: { reading: string; pitch: DictionaryPitch }) {
  const shape = pitchShape(reading, pitch.position, pitch.pattern);
  return (
    <span className="inline-flex items-baseline gap-1.5" title={pitch.dictionary}>
      <span className="inline-flex text-base leading-6" lang="ja">
        {shape.morae.map((mora, index) => (
          <span
            key={index}
            className={[
              'border-primary px-px',
              shape.high[index] ? 'border-t-2' : 'border-t-2 border-t-transparent',
              shape.dropAfter === index ? 'border-r-2' : '',
            ].join(' ')}
          >
            {mora}
          </span>
        ))}
      </span>
      <span className="rounded-full bg-base-content/10 px-1.5 text-xs font-semibold tabular-nums text-primary">{pitch.position}</span>
    </span>
  );
}
