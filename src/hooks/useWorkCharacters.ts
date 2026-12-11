import { useEffect, useMemo, useState } from 'react';
import { ipc } from '../lib/ipc';
import { namePatterns } from '../lib/nameMatch';
import type { NotebookEntry, WorkCharacters } from '../lib/types';

/** VNDB's characters and the user's notes for a work, and the names to look for. */
export function useWorkCharacters(contentId: string | null | undefined) {
  const [work, setWork] = useState<WorkCharacters | null>(null);
  useEffect(() => {
    setWork(null);
    if (!contentId) return;
    let alive = true;
    ipc.workCharacters(contentId).then((found) => alive && setWork(found)).catch(() => alive && setWork(null));
    return () => { alive = false; };
  }, [contentId]);
  const patterns = useMemo(() => namePatterns(work), [work]);
  const setNotes = (notes: NotebookEntry[]) => setWork((current) => ({ characters: current?.characters ?? [], notes }));
  return { work, patterns, setNotes };
}
