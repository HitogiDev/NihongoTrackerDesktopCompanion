import { useQuery } from '@tanstack/react-query';
import { useTranslation } from 'react-i18next';
import { Button } from './ui/Button';
import { Modal } from './ui/Modal';
import { ipc } from '../lib/ipc';

/** The release notes of the version that was just installed, shown once. */
export default function WhatsNewModal() {
  const { t } = useTranslation('settings');
  const notes = useQuery({ queryKey: ['whats-new'], queryFn: ipc.whatsNew, staleTime: Infinity, retry: false });
  const close = () => {
    void ipc.dismissWhatsNew().then(() => notes.refetch());
  };
  const data = notes.data;
  return (
    <Modal
      open={Boolean(data)}
      onClose={close}
      title={data ? t('update.whatsNew', { version: data.version }) : undefined}
      actions={<Button variant="primary" onClick={close}>{t('update.gotIt')}</Button>}
    >
      <p className="selectable whitespace-pre-wrap text-sm text-base-content/75 max-h-[60vh] overflow-y-auto">{data?.notes}</p>
    </Modal>
  );
}
