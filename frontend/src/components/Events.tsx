import type { VoiceEvent } from '../api/types';
import { formatMoney, formatTime } from '../lib/format';

const LABEL: Record<string, string> = {
  booking_checked: 'Booking checked',
  check_unavailable: 'Check unavailable',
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
  if (!events || events.length === 0) return <p>No voice request yet</p>;
  return (
    <ul className="plain events">
      {events.map((e) => (
        <li key={e.id}>
          <strong>{LABEL[e.type] ?? e.type}</strong> · booking {e.booking_ref ?? 'unknown'} · {formatTime(e.at)}
          {e.type === 'test_link_created' ? <> · {formatMoney(e.amount_cents)}</> : null}
          {e.type === 'test_link_created' ? (
            linkUsable(e) ? (
              <div>Test URL (valid until {formatTime(e.valid_until)}): <a href={e.url ?? undefined}>{e.url}</a></div>
            ) : (
              <div className="muted">Link no longer valid. The URL is not shown.</div>
            )
          ) : null}
          {e.type === 'test_link_created' ? <div className="muted">No delivery or charge is implied.</div> : null}
        </li>
      ))}
    </ul>
  );
}
