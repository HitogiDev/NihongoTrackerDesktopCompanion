import { useEffect } from 'react';
import { useQuery } from '@tanstack/react-query';
import { useTranslation } from 'react-i18next';
import { Field } from './ui/Field';
import DropdownSelect from './ui/DropdownSelect';
import { ipc } from '../lib/ipc';
import type { LogPayload, RouteView } from '../lib/types';

/** The server name of an unnamed common route (`VN_COMMON_ROUTE_NAME`). */
const COMMON_ROUTE_NAME = 'Common route';

/**
 * The route of a VN log. Empty keeps the route read from the window title,
 * which `sync::deliver` resolves or creates when the log is sent.
 */
export function VnRouteField({
  mediaId,
  hint,
  value,
  active,
  onChange,
}: {
  mediaId: string;
  hint: LogPayload['_route'] | null;
  value: string;
  active: boolean;
  onChange: (route: string) => void;
}) {
  const { t } = useTranslation('log');
  const { data } = useQuery({
    queryKey: ['vn-route-choices', mediaId, hint],
    queryFn: () => ipc.vnRouteChoices(mediaId, hint),
    enabled: active,
    retry: false,
    staleTime: 60_000,
  });

  // Without a title hint, start on the route of the last log, like the web form.
  // onChange is left out of the dependencies: the parent builds it again on each render.
  const lastRoute = !hint && value === '' ? data?.suggestedRouteId : null;
  useEffect(() => {
    if (lastRoute) onChange(lastRoute);
  }, [lastRoute]);

  // Offline or a VN without routes: the hint still travels with the log.
  if (!data || (data.routes.length === 0 && !data.suggestedNew)) return null;

  const routeName = (route: RouteView) =>
    route.type === 'common' && route.name === COMMON_ROUTE_NAME ? t('route.common') : route.name;
  const suggested = data.routes.find((route) => route._id === data.suggestedRouteId);
  const automatic = suggested
    ? routeName(suggested)
    : data.suggestedNew
      ? t('route.create', {
          name: data.suggestedNew === COMMON_ROUTE_NAME ? t('route.common') : data.suggestedNew,
        })
      : null;

  return (
    <Field label={t('route.label')}>
      {(id) => (
        <DropdownSelect id={id} className="select w-full" value={value} onChange={(e) => onChange(e.target.value)}>
          {hint && automatic ? <option value="">{t('route.detected', { route: automatic })}</option> : null}
          <option value={hint && automatic ? 'none' : ''}>{t('route.none')}</option>
          {data.routes.map((route) => (
            <option key={route._id} value={route._id}>
              {route.score > 0 ? routeName(route) : t('route.disputed', { route: routeName(route) })}
            </option>
          ))}
        </DropdownSelect>
      )}
    </Field>
  );
}
