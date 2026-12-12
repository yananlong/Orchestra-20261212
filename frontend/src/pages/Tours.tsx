import { Link } from 'react-router-dom';
import { api } from '../api/client';
import { LoadProblem, TraceList } from '../components/Provenance';
import { ContextBar, Loading, Section, StatusPill } from '../components/ui';
import { useLoad, useSnapshotParam } from '../lib/hooks';
import { fieldStateText, fieldStateTone, traceFromTourField, valueText } from '../lib/provenance';
import type { TourBooking, TourField } from '../api/types';

const COLUMNS: [string, string][] = [['product', 'Tour'], ['party_size', 'Party size'], ['pickup_location', 'Pickup place'], ['pickup', 'Pickup time']];

const bookingStatusPlain = (s: string): string =>
  s === 'confirmed' ? 'All confirmed' : s === 'needs_review' ? 'Needs a decision' : s === 'awaiting_confirmation' ? 'Waiting for the customer' : s;

function FieldCell({ f, b }: { f: TourField | undefined; b: TourBooking }) {
  if (!f) return <td><span className="muted">Not captured</span></td>;
  const shown = f.field === 'product' ? (b.product?.title ?? valueText(f.value)) : valueText(f.confirmed_value ?? f.value);
  return (
    <td data-label={COLUMNS.find((c) => c[0] === f.field)?.[1]}>
      <StatusPill text={fieldStateText(f.state)} tone={fieldStateTone(f.state)} />
      <div>
        {f.state === 'conflicted' ? <>Reseller page says {valueText(f.portal_value ?? f.value)}</> : shown}
        {f.state === 'confirmed' && f.confirmed_by === 'operator' ? <span className="muted small"> Confirmed by your decision.</span> : null}
      </div>
    </td>
  );
}

export function ToursPage() {
  const { snapshot, withSnapshot } = useSnapshotParam();
  const { data, error, loading, reload } = useLoad(() => api.tourBookings(snapshot), [snapshot]);
  const bookings = data?.bookings ?? [];
  const conflicts = bookings.reduce((n, b) => n + b.fields.filter((f) => f.state === 'conflicted').length, 0);
  return (
    <>
      <h1>Tour bookings</h1>
      <p className="intro">
        The reseller's booking page lists each tour. Customers then confirm details in WhatsApp or on a call. A detail only counts as
        confirmed when the customer and the reseller agree. When they do not, it is marked conflicted and a person decides.{' '}
        <Link to="/sources">See how the data came together</Link>.
      </p>
      <ContextBar env={data} />
      <LoadProblem error={error} onRetry={reload} what="The tour bookings view" />
      {loading && !data ? <Loading what="tour bookings" /> : null}
      {data ? (
        <Section title="All tour bookings">
          {bookings.length === 0 ? (
            <p>No tour bookings have been read yet. They appear after the reseller page has been pulled.</p>
          ) : (
            <>
              <p>
                {bookings.length} bookings.{' '}
                {conflicts ? <><strong>{conflicts} {conflicts === 1 ? 'detail is' : 'details are'} in conflict</strong>, shown in red below.</> : 'No details are in conflict.'}
              </p>
              <div className="scroll" role="region" aria-label="Tour bookings" tabIndex={0}>
                <table className="tours">
                  <caption className="visually-hidden">Tour bookings with the state of each detail</caption>
                  <thead>
                    <tr>
                      <th scope="col">Booking</th>
                      {COLUMNS.map(([, label]) => <th key={label} scope="col">{label}</th>)}
                      <th scope="col">Overall</th>
                    </tr>
                  </thead>
                  {bookings.map((b) => {
                    const by = new Map(b.fields.map((f) => [f.field, f]));
                    const hasConflict = b.fields.some((f) => f.state === 'conflicted');
                    return (
                      <tbody key={b.booking_key} id={`booking-${b.booking_ref}`}>
                        <tr>
                          <th scope="row">{b.booking_ref}</th>
                          {COLUMNS.map(([field]) => <FieldCell key={field} f={by.get(field)} b={b} />)}
                          <td>
                            <StatusPill text={bookingStatusPlain(b.status)} tone={b.status === 'confirmed' ? 'ok' : b.status === 'needs_review' ? 'error' : 'pending'} />
                            {b.review_case_ids.map((c) => (
                              <div key={c}><Link to={withSnapshot(`/reviews/${c}`)}>Open the case</Link></div>
                            ))}
                          </td>
                        </tr>
                        <tr>
                          <td colSpan={COLUMNS.length + 2}>
                            <details className="tech" open={hasConflict}>
                              <summary>Where this came from, {b.booking_ref}</summary>
                              <TraceList fields={b.fields.map(traceFromTourField)} />
                            </details>
                          </td>
                        </tr>
                      </tbody>
                    );
                  })}
                </table>
              </div>
            </>
          )}
        </Section>
      ) : null}
    </>
  );
}
