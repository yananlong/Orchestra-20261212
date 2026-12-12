import { useState } from 'react';
import { Link } from 'react-router-dom';
import { api } from '../api/client';
import { ContextBar, ErrorNote, Loading, Money, StatusPill } from '../components/ui';
import { useLoad, useSnapshotParam } from '../lib/hooks';
import { bookingStatusText, caseLabel, dueText, marginStateText, settlementPlain, staleAsOfText } from '../lib/format';
import type { OrderSummary } from '../api/types';

export function toneForDue(d: string | null): 'ok' | 'pending' | 'error' | 'neutral' {
  if (d === 'settled') return 'ok';
  if (d === 'pending_overdue') return 'error';
  if (d?.startsWith('pending')) return 'pending';
  return 'neutral';
}

export function OrdersPage() {
  const { snapshot, withSnapshot } = useSnapshotParam();
  const { data, error, loading, reload } = useLoad(() => api.orders(snapshot), [snapshot]);
  const [q, setQ] = useState('');
  const rows: OrderSummary[] = (data?.orders ?? []).filter(
    (o) => !q || o.booking_ref.includes(q.trim()) || o.id.includes(q.trim()),
  );
  // While the source is stale, balances and states below are the last known, not confirmed current.
  const stale = data?.freshness === 'stale';
  return (
    <>
      <h1>Orders</h1>
      <p className="intro">Every booking we have captured, with what the customer still owes and what we expect to keep. Open a booking to see the evidence behind its figures.</p>
      <ContextBar env={data} />
      <ErrorNote error={error} onRetry={reload} />
      {loading && !data ? <Loading what="orders" /> : null}
      {data && data.orders.length === 0 ? (
        <div className="card">
          <p>No orders have been captured yet. Once the merchant pages are captured, the bookings appear here.</p>
          <Link to="/ingest">Capture merchant pages</Link>
        </div>
      ) : null}
      {data && data.orders.length > 0 ? (
        <>
          <div className="field inline">
            <label htmlFor="find">Find an order by its number</label>
            <input id="find" value={q} onChange={(e) => setQ(e.target.value)} />
            {q ? <button type="button" onClick={() => setQ('')}>Clear filter</button> : null}
          </div>
          {rows.length === 0 ? <p role="status">No order matches “{q}”. Try just the number, such as 4471.</p> : null}
          <table className="stack">
            <caption className="visually-hidden">Orders: balance due, settlement, margin and cases to decide</caption>
            <thead>
              <tr>
                <th scope="col">Booking</th>
                <th scope="col" className="num">Balance due</th>
                <th scope="col">Settlement</th>
                <th scope="col">Margin</th>
                <th scope="col">Needs a decision</th>
              </tr>
            </thead>
            <tbody>
              {rows.map((o) => (
                <tr key={o.id}>
                  <th scope="row" data-label="Booking">
                    <Link to={withSnapshot(`/orders/${o.id}`)}>Order {o.booking_ref}</Link>
                    <div className="muted">{bookingStatusText(o.booking_status)}</div>
                    {stale ? <div className="muted stale-line"><span aria-hidden="true">⚠</span> {staleAsOfText(data?.captured_at ?? data?.submitted_at)}</div> : null}
                  </th>
                  <td data-label="Balance due" className="num">
                    <Money cents={o.balance_cents} />
                    <div className="muted">
                      {o.balance_cents === null ? 'Not enough information yet' : o.balance_cents === 0 ? 'Paid in full' : 'Still owed by the customer'}
                    </div>
                  </td>
                  <td data-label="Settlement">
                    <StatusPill text={dueText(o.settlement_due_state)} tone={toneForDue(o.settlement_due_state)} />
                    <div className="muted">{settlementPlain(o.settlement_due_state, o.expected_date)}</div>
                  </td>
                  <td data-label="Margin">
                    <div className="muted">{o.margin_kind === 'realized' ? 'Settled margin' : 'Margin'}</div>
                    <Money cents={o.margin_cents} />
                    <div className="muted">{marginStateText(o.margin_kind, o.margin_cents)}</div>
                  </td>
                  <td data-label="Review cases">
                    {o.review_cases.length === 0 ? <span className="muted">Nothing to decide</span> : (
                      <ul className="plain">
                        {o.review_cases.map((c) => (
                          <li key={c}><Link to={withSnapshot(`/reviews/${c}`)} title={c}>{caseLabel(c)}</Link></li>
                        ))}
                      </ul>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </>
      ) : null}
    </>
  );
}
