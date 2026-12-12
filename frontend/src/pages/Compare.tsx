import { useEffect, useState, type FormEvent } from 'react';
import { useSearchParams } from 'react-router-dom';
import { api } from '../api/client';
import type { OrderDetail } from '../api/types';
import { ErrorNote, Field, FreshnessBadge, Loading, Money, Section } from '../components/ui';
import { useLoad } from '../lib/hooks';
import { formatMoney, formatSigned, friendlyTime, signedDelta } from '../lib/format';
import { changeSummary, knownVersions, versionLabel } from '../lib/plain';

interface Row { measure: string; a: string; b: string; change: string; }

const costBasis = (o: OrderDetail) => (o.invoice_cents ?? o.agreed_cents);
const costLabel = (o: OrderDetail) =>
  o.invoice_cents !== null ? `${formatMoney(o.invoice_cents)} invoice` : o.agreed_cents !== null ? `${formatMoney(o.agreed_cents)} agreed` : 'Unknown';

export function compareRows(a: OrderDetail, b: OrderDetail): Row[] {
  const unknownChange = (x: number | null, y: number | null) => (signedDelta(x, y) === null ? 'Unknown' : formatSigned(signedDelta(x, y)));
  const comm = (o: OrderDetail) =>
    o.commission && o.commission.pool_cents !== null ? `${formatMoney(o.commission.pool_cents)}${o.commission.state === 'HELD' ? ' held' : ' estimated'}` : 'Unknown';
  return [
    { measure: 'Supplier cost', a: costLabel(a), b: costLabel(b), change: unknownChange(costBasis(a), costBasis(b)) },
    { measure: 'Margin', a: formatMoney(a.margin_cents), b: formatMoney(b.margin_cents), change: unknownChange(a.margin_cents, b.margin_cents) },
    { measure: 'Commission estimate', a: comm(a), b: comm(b), change: unknownChange(a.commission?.pool_cents ?? null, b.commission?.pool_cents ?? null) },
    { measure: 'Balance due', a: formatMoney(a.balance_cents), b: formatMoney(b.balance_cents), change: unknownChange(a.balance_cents, b.balance_cents) },
    { measure: 'Actual settlement', a: formatMoney(a.net_settlement_cents), b: formatMoney(b.net_settlement_cents), change: unknownChange(a.net_settlement_cents, b.net_settlement_cents) },
  ];
}

const MEASURES: [string, string][] = [
  ['Supplier cost', 'What we expect to pay the supplier: the invoice amount once there is one, otherwise the agreed amount.'],
  ['Margin', 'What we keep on this booking: the order total less the platform fee and the supplier cost.'],
  ['Commission estimate', 'The commission we expect to earn. “Held” means it is on hold until an open question is settled.'],
  ['Balance due', 'What the customer still owes on this booking.'],
  ['Actual settlement', 'What the platform actually paid out. “Unknown” means no payout has been recorded yet.'],
];

function VersionLine({ name, r }: { name: string; r: { snapshot: string | null; submitted_at: string | null; captured_at: string | null; freshness: Parameters<typeof FreshnessBadge>[0]['value'] } }) {
  return (
    <li>
      <strong>{name}:</strong> updated {friendlyTime(r.submitted_at)}; {r.captured_at ? `portal read ${friendlyTime(r.captured_at)}` : 'portal not read in this version'} <FreshnessBadge value={r.freshness} />
      <details className="tech">
        <summary>Technical details</summary>
        <div className="tech-body"><span>Snapshot <code title={r.snapshot ?? undefined}>{r.snapshot ?? 'none'}</code></span></div>
      </details>
    </li>
  );
}

export function ComparePage() {
  const [params, setParams] = useSearchParams();
  const a = params.get('a') ?? '';
  const b = params.get('b') ?? '';
  const orderId = params.get('order') ?? 'harbor-4471';
  const [fa, setFa] = useState(a);
  const [fb, setFb] = useState(b);
  const [latestId, setLatestId] = useState('');
  const [known] = useState(knownVersions);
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
    if (!fa || !fb) return;
    setParams({ a: fa.trim(), b: fb.trim(), order: orderId });
  }
  async function useLatest() {
    try {
      const l = await api.orders();
      if (l.snapshot) { setFb(l.snapshot); setLatestId(l.snapshot); }
    } catch { /* surfaced on next load */ }
  }
  // Versions are remembered per browser and there is no server list, so start from what we do know:
  // the current data is the later version, and the last version this browser made before it is the earlier one.
  useEffect(() => {
    if (a || b) return;
    let live = true;
    api.orders().then((l) => {
      if (!live || !l.snapshot) return;
      const newest = l.snapshot;
      setLatestId(newest);
      setFb((cur) => cur || newest);
      const before = known.filter((v) => v.id !== newest);
      if (before.length) setFa((cur) => cur || before[before.length - 1].id);
    }, () => { /* the dropdowns still work without a default */ });
    return () => { live = false; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  function lastTwo() {
    if (known.length >= 2) { setFa(known[known.length - 2].id); setFb(known[known.length - 1].id); }
  }
  const optionFor = (id: string) => {
    const k = known.find((v) => v.id === id);
    if (k) return id === latestId ? `${versionLabel(k)} (newest)` : versionLabel(k);
    return id === latestId ? 'The newest version (current data)' : 'A version from the link you opened';
  };
  const options = (current: string) => {
    const ids = known.map((v) => v.id);
    const extra = [current, a, b, latestId].filter((x, i, arr) => x && !ids.includes(x) && arr.indexOf(x) === i);
    return [...ids, ...extra];
  };
  const missing = [!fa && 'choose the earlier version', !fb && 'choose the later version'].filter(Boolean);
  const rows = data && data.oa.order && data.ob.order ? compareRows(data.oa.order, data.ob.order) : null;
  return (
    <>
      <h1>Compare two versions</h1>
      <p>Use this page to see how one order’s money figures changed between two saved versions of the data, for example before and after a supplier invoice arrived.</p>
      <p className="note note-pending" role="status">You can only look here. Nothing on this page changes any data.</p>
      <form onSubmit={submit} className="card form-row compare-form">
        <Field label="Earlier version">{(id) => (
          <select id={id} value={fa} onChange={(e) => setFa(e.target.value)}>
            <option value="">Choose a version</option>
            {options(fa).map((v) => <option key={v} value={v}>{optionFor(v)}</option>)}
          </select>
        )}</Field>
        <Field label="Later version">{(id) => (
          <select id={id} value={fb} onChange={(e) => setFb(e.target.value)}>
            <option value="">Choose a version</option>
            {options(fb).map((v) => <option key={v} value={v}>{optionFor(v)}</option>)}
          </select>
        )}</Field>
        <div>
          <button type="submit" className="primary" disabled={missing.length > 0}>Show the changes</button>
          {missing.length ? <p className="muted">To continue: {missing.join(', ')}.</p> : null}
        </div>
        <div className="compare-shortcuts">
          {!latestId ? <button type="button" onClick={useLatest}>Use the newest version as the later one</button> : null}
          {known.length >= 2 ? <button type="button" onClick={lastTwo}>Pick the last two updates I made</button> : null}
        </div>
        {latestId && fb === latestId ? <p className="muted">The later version is set to the newest data.{fa ? '' : ' Choose an earlier version to compare it with.'}</p> : null}
        <details className="tech">
          <summary>Technical details</summary>
          <div className="tech-body">
            <Field label="Earlier version ID" hint="Paste a full version ID if it is not in the list.">{(id) => <input id={id} value={fa} onChange={(e) => setFa(e.target.value)} />}</Field>
            <Field label="Later version ID">{(id) => <input id={id} value={fb} onChange={(e) => setFb(e.target.value)} />}</Field>
          </div>
        </details>
      </form>
      <ErrorNote error={error} onRetry={reload} />
      {!ready ? (
        <p className="muted">
          Nothing here yet — choose an earlier and a later version above, then press “Show the changes”.
          {known.length === 0 ? ' Earlier versions appear in the list when you add data with “Update data” in this browser.' : ''}
        </p>
      ) : null}
      {loading && ready && !data ? <Loading what="the two versions" /> : null}
      {data && data.oa.order && data.ob.order && rows ? (
        <>
          <Section title={`Order ${data.oa.order.booking_ref}: what changed`}>
            <p>{changeSummary(rows)}</p>
            <ul className="plain">
              <VersionLine name="Earlier version" r={data.oa} />
              <VersionLine name="Later version" r={data.ob} />
            </ul>
            <table className="stack">
              <caption className="visually-hidden">Order figures in the earlier and later versions</caption>
              <thead><tr><th scope="col">Measure</th><th scope="col" className="num">Earlier version</th><th scope="col" className="num">Later version</th><th scope="col" className="num">Change</th></tr></thead>
              <tbody>
                {rows.map((r) => (
                  <tr key={r.measure}>
                    <th scope="row" data-label="Measure">{r.measure}</th>
                    <td data-label="Earlier version" className="num">{r.a}</td>
                    <td data-label="Later version" className="num">{r.b}</td>
                    <td data-label="Change" className="num">{r.change}</td>
                  </tr>
                ))}
              </tbody>
            </table>
            <details className="tech">
              <summary>What do these measures mean?</summary>
              <dl className="measure-help">
                {MEASURES.map(([m, d]) => <div key={m}><dt>{m}</dt><dd>{d}</dd></div>)}
              </dl>
            </details>
          </Section>
          <Section title="All orders">
            <table className="stack">
              <caption className="visually-hidden">Balance due and margin for every order, earlier and later</caption>
              <thead><tr><th scope="col">Order</th><th scope="col" className="num">Balance due, earlier</th><th scope="col" className="num">Balance due, later</th><th scope="col" className="num">Margin, earlier</th><th scope="col" className="num">Margin, later</th><th scope="col" className="num">Margin change</th></tr></thead>
              <tbody>
                {data.lb.orders.map((ob) => {
                  const oa = data.la.orders.find((x) => x.id === ob.id);
                  const d = signedDelta(oa?.margin_cents ?? null, ob.margin_cents);
                  const earlier = (cents: number | null | undefined) => (oa ? <Money cents={cents} /> : 'Not in this version');
                  return (
                    <tr key={ob.id}>
                      <th scope="row" data-label="Order">{ob.booking_ref}</th>
                      <td data-label="Balance due, earlier" className="num">{earlier(oa?.balance_cents)}</td>
                      <td data-label="Balance due, later" className="num"><Money cents={ob.balance_cents} /></td>
                      <td data-label="Margin, earlier" className="num">{earlier(oa?.margin_cents)}</td>
                      <td data-label="Margin, later" className="num"><Money cents={ob.margin_cents} /></td>
                      <td data-label="Margin change" className="num">{d === null ? 'Unknown' : formatSigned(d)}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </Section>
        </>
      ) : null}
      {data && (!data.oa.order || !data.ob.order) ? <p>Nothing to compare — this order did not exist yet in one of the two versions. Try a later version.</p> : null}
    </>
  );
}
