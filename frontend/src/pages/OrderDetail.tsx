import { Link, useParams } from 'react-router-dom';
import { api } from '../api/client';
import { ContextBar, ErrorNote, EvidenceList, Loading, Money, Section, StatusPill } from '../components/ui';
import { useLoad, useSnapshotParam } from '../lib/hooks';
import { dueText, formatSigned, humanize, marginText } from '../lib/format';
import type { Claim } from '../api/types';

export function ClaimCard({ c }: { c: Claim }) {
  const when = [c.date, c.time, c.timezone].filter(Boolean).join(' ');
  return (
    <li className="claim">
      <h3>{c.source_label}</h3>
      <p className="claim-value">{when || c.value || 'Unknown'}</p>
      <StatusPill text={humanize(c.state)} tone={c.state === 'approved' ? 'ok' : 'pending'} />
      <p className="muted small">Reference {c.evidence_ids.join(', ') || 'none'}</p>
    </li>
  );
}

export function OrderDetailPage() {
  const { id = '' } = useParams();
  const { snapshot, withSnapshot } = useSnapshotParam();
  const { data, error, loading, reload } = useLoad(() => api.order(id, snapshot), [id, snapshot]);
  const o = data?.order ?? null;
  return (
    <>
      <p><Link to={withSnapshot('/orders')}>← Orders</Link></p>
      <h1>{o ? `Booking ${o.booking_ref}` : 'Order'}</h1>
      <ContextBar env={data} />
      <ErrorNote error={error} onRetry={reload} />
      {loading && !data ? <Loading what="order" /> : null}
      {o ? (
        <>
          <p>
            <StatusPill text={humanize(o.booking_status)} tone="neutral" />{' '}
            <StatusPill text={o.pickup.state === 'verified' ? 'Pickup verified' : 'Pickup unconfirmed'} tone={o.pickup.state === 'verified' ? 'ok' : 'pending'} />{' '}
            <Link to={`/compare?order=${encodeURIComponent(o.id)}&b=${encodeURIComponent(data?.snapshot ?? '')}`}>Compare with another snapshot</Link>
          </p>
          <div className="two-col">
            <Section title="Customer balance">
              <dl className="amounts">
                <dt>Total</dt><dd><Money cents={o.total_cents} /></dd>
                <dt>Received</dt><dd><Money cents={o.received_cents} /></dd>
                <dt>Balance due</dt><dd><Money cents={o.balance_cents} /></dd>
              </dl>
              <p>{dueText(o.settlement_due_state)}. Actual settlement <Money cents={o.net_settlement_cents} />.</p>
            </Section>
            <Section title="Projected margin before commission">
              <dl className="amounts">
                <dt>Order total</dt><dd><Money cents={o.total_cents} /></dd>
                <dt>Expected platform fee</dt><dd><Money cents={o.expected_fee_cents} /></dd>
                <dt>Agreed supplier cost</dt><dd><Money cents={o.agreed_cents} /></dd>
                <dt>Invoice</dt><dd><Money cents={o.invoice_cents} /></dd>
                <dt>Invoice difference</dt><dd>{o.discrepancy_cents === null ? 'None recorded' : formatSigned(o.discrepancy_cents)}</dd>
                <dt>Projected margin</dt><dd>{marginText(o.margin_kind, o.margin_cents)}</dd>
              </dl>
            </Section>
          </div>

          <Section title="Commission allocation">
            {o.commission ? (
              <>
                <p>
                  Pool <Money cents={o.commission.pool_cents} /> on basis <Money cents={o.commission.basis_cents} /> ·{' '}
                  <StatusPill text={o.commission.state} tone={o.commission.state === 'HELD' ? 'pending' : 'neutral'} />
                  {o.commission.state === 'HELD' ? ' Held while the invoice difference is open.' : ''}
                </p>
                {o.commission.allocations.length === 0 ? <p>{o.commission.reason ?? 'Review required. No allocation shown.'}</p> : (
                  <table>
                    <caption className="visually-hidden">Commission allocation, policy {o.commission.policy}</caption>
                    <thead><tr><th scope="col">Agent</th><th scope="col" className="num">Share</th><th scope="col" className="num">Amount</th><th scope="col">Messages</th></tr></thead>
                    <tbody>
                      {o.commission.allocations.map((a) => (
                        <tr key={a.agent}>
                          <th scope="row">{a.agent}</th>
                          <td className="num">{(a.weight_bps / 100).toFixed(0)}%</td>
                          <td className="num"><Money cents={a.amount_cents} /></td>
                          <td>{a.message_ids.join(', ') || 'None'}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                )}
                <p className="muted">{o.attribution_note ?? 'Illustrative attribution, not an actual staff model.'}</p>
              </>
            ) : <p>Outside demo. No commission is shown.</p>}
          </Section>

          {o.line_allocations && o.line_allocations.length ? (
            <Section title="Invoice allocations">
              <ul className="plain">
                {o.line_allocations.map((a) => (
                  <li key={a.allocation_id}>{a.allocation_id} · <Money cents={a.amount_cents} /> · {humanize(a.state)}</li>
                ))}
              </ul>
            </Section>
          ) : null}

          <Section title="Pickup claims">
            {o.pickup.state === 'verified' && o.pickup.approved_value ? (
              <p><StatusPill text="Verified" tone="ok" /> {[o.pickup.approved_value.date, o.pickup.approved_value.time, o.pickup.approved_value.timezone].join(' ')}. Both original claims remain below.</p>
            ) : <p><StatusPill text="Unconfirmed" tone="pending" /> Neither claim is a fact until an operator decides.</p>}
            {(data?.order?.claims ?? []).length ? (
              <ul className="claims">{(o.claims ?? []).filter((c) => c.field === 'pickup').map((c) => <ClaimCard key={c.claim_id} c={c} />)}</ul>
            ) : <p className="muted">Claims: {o.pickup.claims.join(', ') || 'none'}</p>}
            {o.review_cases.map((c) => (
              <p key={c}><Link to={withSnapshot(`/reviews/${c}`)}>Open case {c}</Link></p>
            ))}
          </Section>

          <Section title="Evidence">
            <EvidenceList items={o.evidence ?? []} />
          </Section>
        </>
      ) : null}
    </>
  );
}
