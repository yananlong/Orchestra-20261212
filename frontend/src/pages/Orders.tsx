import { useState } from 'react';
import { Link } from 'react-router-dom';
import { api } from '../api/client';
import { ContextBar, ErrorNote, Loading, Money, StatusPill } from '../components/ui';
import { useLoad, useSnapshotParam } from '../lib/hooks';
import { dueText, humanize } from '../lib/format';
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
  return (
    <>
      <h1>Orders</h1>
      <ContextBar env={data} />
      <ErrorNote error={error} onRetry={reload} />
      {loading && !data ? <Loading what="orders" /> : null}
      {data && data.orders.length === 0 ? (
        <div className="card">
          <p>No capture has been published yet.</p>
          <Link to="/ingest">Capture merchant pages</Link>
        </div>
      ) : null}
      {data && data.orders.length > 0 ? (
        <>
          <div className="field inline">
            <label htmlFor="find">Find by order or booking</label>
            <input id="find" value={q} onChange={(e) => setQ(e.target.value)} />
            {q ? <button type="button" onClick={() => setQ('')}>Clear filter</button> : null}
          </div>
          {rows.length === 0 ? <p role="status">No order matches “{q}”.</p> : null}
          <table className="stack">
            <caption className="visually-hidden">Orders at snapshot {data.snapshot}</caption>
            <thead>
              <tr>
                <th scope="col">Booking</th>
                <th scope="col" className="num">Balance due</th>
                <th scope="col">Settlement</th>
                <th scope="col">Margin</th>
                <th scope="col">Review cases</th>
              </tr>
            </thead>
            <tbody>
              {rows.map((o) => (
                <tr key={o.id}>
                  <th scope="row" data-label="Booking">
                    <Link to={withSnapshot(`/orders/${o.id}`)}>Order {o.booking_ref}</Link>
                    <div className="muted">{humanize(o.booking_status)}</div>
                  </th>
                  <td data-label="Balance due" className="num"><Money cents={o.balance_cents} /></td>
                  <td data-label="Settlement">
                    <StatusPill text={dueText(o.settlement_due_state)} tone={toneForDue(o.settlement_due_state)} />
                    <div className="muted">Source status {humanize(o.settlement_status)}</div>
                  </td>
                  <td data-label="Margin">
                    <div className="muted">{humanize(o.margin_kind)} margin</div>
                    <Money cents={o.margin_cents} />
                  </td>
                  <td data-label="Review cases">
                    {o.review_cases.length === 0 ? <span className="muted">None</span> : (
                      <ul className="plain">
                        {o.review_cases.map((c) => (
                          <li key={c}><Link to={withSnapshot(`/reviews/${c}`)}>{c}</Link></li>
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
