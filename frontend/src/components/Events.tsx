import type { VoiceEvent } from '../api/types';
import { friendlyTime, humanize } from '../lib/format';
import { Money } from './ui';

const LABEL: Record<string, string> = {
  booking_checked: 'Booking checked',
  check_unavailable: 'Booking check could not be done',
  test_link_created: 'Test link created',
};

/** URL is shown only while the link is valid; never for expired or invalidated links. */
export function linkUsable(e: VoiceEvent, now = Date.now()): boolean {
  if (e.type !== 'test_link_created' || !e.url) return false;
  if (e.state && e.state !== 'valid') return false;
  if (e.valid_until && Date.parse(e.valid_until) <= now) return false;
  return true;
}

export function VoiceEvents({ events }: { events: VoiceEvent[] | undefined }) {
  if (!events || events.length === 0) {
    return <p>No caller has asked about a booking yet. When one does, it appears here, including any test link that is created.</p>;
  }
  return (
    <ul className="plain events">
      {events.map((e) => (
        <li key={e.id}>
          <strong>{LABEL[e.type] ?? humanize(e.type)}</strong> · {e.booking_ref ? `booking ${e.booking_ref}` : 'booking not identified'} ·{' '}
          <time dateTime={e.at} title={e.at}>{friendlyTime(e.at)}</time>
          {e.type === 'test_link_created' ? <> · Amount on the link <Money cents={e.amount_cents} /></> : null}
          {e.type === 'test_link_created' ? (
            linkUsable(e) ? (
              <div>
                Test link, works until <time dateTime={e.valid_until ?? undefined} title={e.valid_until ?? undefined}>{friendlyTime(e.valid_until)}</time>:{' '}
                <a href={e.url ?? undefined}>{e.url}</a>
              </div>
            ) : (
              <div className="muted">
                {e.state === 'invalidated'
                  ? 'This link was cancelled, so its address is hidden. A new request is needed to get a new link.'
                  : 'This link has expired, so its address is hidden.'}
              </div>
            )
          ) : null}
          {e.type === 'test_link_created' ? <div className="muted">No delivery or charge is implied.</div> : null}
        </li>
      ))}
    </ul>
  );
}
