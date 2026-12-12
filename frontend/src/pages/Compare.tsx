import { useState, type FormEvent } from 'react';
import { useSearchParams } from 'react-router-dom';
import { api } from '../api/client';
import type { OrderDetail } from '../api/types';
import { ErrorNote, Field, FreshnessBadge, Loading, Money, Section } from '../components/ui';
import { useLoad } from '../lib/hooks';
import { formatMoney, formatSigned, formatTime, signedDelta, shortHash } from '../lib/format';

interface Row { measure: string; a: string; b: string; change: string; }

const costBasis = (o: OrderDetail) => (o.invoice_cents ?? o.agreed_cents);
const costLabel = (o: OrderDetail) =>
  o.invoice_cents !== null ? `${formatMoney(o.invoice_cents)} invoice` : o.agreed_cents !== null ? `${formatMoney(o.agreed_cents)} agreed` : 'Unknown';

export function compareRows(a: OrderDetail, b: OrderDetail): Row[] {
  const unknownChange = (x: number | null, y: number | null) => (signedDelta(x, y) === null ? 'Unknown' : formatSigned(signedDelta(x, y)));
  const comm = (o: OrderDetail) =>
    o.commission && o.commission.pool_cents !== null ? `${formatMoney(o.commission.pool_cents)}${o.commission.state === 'HELD' ? ' held' : ' estimated'}` : 'Unknown';
  return [
    { measure: 'Cost basis', a: costLabel(a), b: costLabel(b), change: unknownChange(costBasis(a), costBasis(b)) },
    { measure: 'Projected margin', a: formatMoney(a.margin_cents), b: formatMoney(b.margin_cents), change: unknownChange(a.margin_cents, b.margin_cents) },
    { measure: 'Commission estimate', a: comm(a), b: comm(b), change: unknownChange(a.commission?.pool_cents ?? null, b.commission?.pool_cents ?? null) },
    { measure: 'Balance due', a: formatMoney(a.balance_cents), b: formatMoney(b.balance_cents), change: unknownChange(a.balance_cents, b.balance_cents) },
    { measure: 'Actual settlement', a: formatMoney(a.net_settlement_cents), b: formatMoney(b.net_settlement_cents), change: unknownChange(a.net_settlement_cents, b.net_settlement_cents) },
  ];
}

export function ComparePage() {
  const [params, setParams] = useSearchParams();
  const a = params.get('a') ?? '';
  const b = params.get('b') ?? '';
  const orderId = params.get('order') ?? 'harbor-4471';
  const [fa, setFa] = useState(a);
  const [fb, setFb] = useState(b);
  const ready = !!a && !!b;
  const { data, error, loading, reload } = useLoad(
    async () => {
      if (!ready) return null;
      const [oa, ob, la, lb] = await Promise.all([api.order(orderId, a), api.order(orderId, b), api.orders(a), api.orders(b)]);
      return { oa, ob, la, lb };
    },
    [a, b, orderId],
  );
  function submit(e: FormEvent) {
    e.preventDefault();
    setParams({ a: fa.trim(), b: fb.trim(), order: orderId });
  }
  async function useLatest() {
    try {
      const l = await api.orders();
      if (l.snapshot) setFb(l.snapshot);
    } catch { /* surfaced on next load */ }
  }
  return (
    <>
      <h1>Compare snapshots</h1>
      <p className="note note-pending" role="status">Comparison is read-only. Both views are historical or pinned.</p>
      <form onSubmit={submit} className="card form-row">
        <Field label="Earlier snapshot (A) full hash">{(id) => <input id={id} value={fa} onChange={(e) => setFa(e.target.value)} required />}</Field>
        <Field label="Later snapshot (B) full hash">{(id) => <input id={id} value={fb} onChange={(e) => setFb(e.target.value)} required />}</Field>
        <button type="button" onClick={useLatest}>Use latest as B</button>
        <button type="submit" className="primary">Compare</button>
      </form>
      <ErrorNote error={error} onRetry={reload} />
      {loading && ready && !data ? <Loading what="snapshots" /> : null}
      {data && data.oa.order && data.ob.order ? (
        <>
          <Section title={`Order ${data.oa.order.booking_ref}`}>
            <p>
              A <code title={data.oa.snapshot ?? undefined}>{shortHash(data.oa.snapshot)}</code> submitted {formatTime(data.oa.submitted_at)}, captured {formatTime(data.oa.captured_at)} <FreshnessBadge value={data.oa.freshness} />
              {' · '}
              B <code title={data.ob.snapshot ?? undefined}>{shortHash(data.ob.snapshot)}</code> submitted {formatTime(data.ob.submitted_at)}, captured {formatTime(data.ob.captured_at)} <FreshnessBadge value={data.ob.freshness} />
            </p>
            <table className="stack">
              <caption className="visually-hidden">Order figures at A and B</caption>
              <thead><tr><th scope="col">Measure</th><th scope="col" className="num">Earlier A</th><th scope="col" className="num">Later B</th><th scope="col" className="num">Change</th></tr></thead>
              <tbody>
                {compareRows(data.oa.order, data.ob.order).map((r) => (
                  <tr key={r.measure}>
                    <th scope="row" data-label="Measure">{r.measure}</th>
                    <td data-label="Earlier A" className="num">{r.a}</td>
                    <td data-label="Later B" className="num">{r.b}</td>
                    <td data-label="Change" className="num">{r.change}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </Section>
          <Section title="All orders">
            <table className="stack">
              <caption className="visually-hidden">All orders at A and B</caption>
              <thead><tr><th scope="col">Order</th><th scope="col" className="num">Balance A</th><th scope="col" className="num">Balance B</th><th scope="col" className="num">Margin A</th><th scope="col" className="num">Margin B</th><th scope="col" className="num">Margin change</th></tr></thead>
              <tbody>
                {data.lb.orders.map((ob) => {
                  const oa = data.la.orders.find((x) => x.id === ob.id);
                  const d = signedDelta(oa?.margin_cents ?? null, ob.margin_cents);
                  return (
                    <tr key={ob.id}>
                      <th scope="row" data-label="Order">{ob.booking_ref}</th>
                      <td data-label="Balance A" className="num"><Money cents={oa?.balance_cents} /></td>
                      <td data-label="Balance B" className="num"><Money cents={ob.balance_cents} /></td>
                      <td data-label="Margin A" className="num"><Money cents={oa?.margin_cents} /></td>
                      <td data-label="Margin B" className="num"><Money cents={ob.margin_cents} /></td>
                      <td data-label="Margin change" className="num">{d === null ? 'Unknown' : formatSigned(d)}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </Section>
        </>
      ) : null}
      {data && (!data.oa.order || !data.ob.order) ? <p>That order does not exist at one of the snapshots.</p> : null}
    </>
  );
}
