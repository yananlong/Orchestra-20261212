import { Link, useParams } from 'react-router-dom';
import { api } from '../api/client';
import { ContextBar, ErrorNote, EvidenceList, Loading, Money, Section, StatusPill } from '../components/ui';
import { useLoad, useSnapshotParam } from '../lib/hooks';
import {
  allocationStateText, bookingStatusText, caseLabel, claimStateText, claimWhen, friendlyTime, commissionStateText, dueText, formatMoney, formatSigned,
  marginStateText, settlementPlain, staleAsOfText,
} from '../lib/format';
import type { Claim } from '../api/types';
import { Provenance } from '../components/Provenance';
import { traceFieldsFromClaims } from '../lib/provenance';

/** What a claim says, in words: the pickup time and date it states, or its value. */
export function claimText(c: Claim): string {
  if (c.field !== 'pickup') return c.value ?? 'Unknown';
  if (c.time && !c.date) return `${c.time}${c.timezone ? ` (${c.timezone})` : ''}`;
  return claimWhen(c);
}

/** When on the call the value was said. */
export function saidOnCall(statedAt: string | null | undefined): string | null {
  return statedAt ? `Said on the call at ${friendlyTime(statedAt)}` : null;
}

/** The agreement of a client call claim with another source's claim. */
export function agreementText(c: Claim): string | null {
  const others = (c.agrees_with ?? []).filter((l) => l !== c.source_label);
  if (!others.length) return null;
  return `${c.source_label} agrees with ${others.join(' and ')}`;
}

export function ClaimCard({ c }: { c: Claim }) {
  const raw = [c.date, c.time, c.timezone].filter(Boolean).join(' ');
  const call = saidOnCall(c.stated_at);
  const agreement = agreementText(c);
  return (
    <li className="claim" data-field={c.field}>
      <h3>{c.source_label}</h3>
      <p className="claim-value" title={raw || undefined}>{claimText(c)}</p>
      {call ? <p className="muted small">{call}</p> : null}
      {c.note ? <p className="muted small">{c.note}</p> : null}
      {agreement ? <p className="note">{agreement}</p> : null}
      <StatusPill text={claimStateText(c.state)} tone={c.state === 'approved' ? 'ok' : 'pending'} />
      <details className="tech">
        <summary>Where this comes from</summary>
        <p className="muted small">Evidence reference: {c.evidence_ids.join(', ') || 'none'}</p>
      </details>
    </li>
  );
}

export function OrderDetailPage() {
  const { id = '' } = useParams();
  const { snapshot, withSnapshot } = useSnapshotParam();
  const { data, error, loading, reload } = useLoad(() => api.order(id, snapshot), [id, snapshot]);
  const o = data?.order ?? null;
  const shares = o?.commission?.allocations.filter((a) => a.weight_bps !== 0) ?? [];
  return (
    <>
      <p><Link to={withSnapshot('/orders')}>← Orders</Link></p>
      <h1>{o ? `Booking ${o.booking_ref}${o.product?.title ? `: ${o.product.title}` : ''}` : 'Order'}</h1>
      <p className="intro">What the customer owes, what we expect to keep, and what the sources say about the pickup time, with the evidence behind each.</p>
      <ContextBar env={data} />
      <ErrorNote error={error} onRetry={reload} />
      {loading && !data ? <Loading what="order" /> : null}
      {o ? (
        <>
          <p>
            <StatusPill text={bookingStatusText(o.booking_status)} tone="neutral" />{' '}
            <StatusPill text={o.pickup.state === 'verified' ? 'Pickup verified' : 'Pickup unconfirmed'} tone={o.pickup.state === 'verified' ? 'ok' : 'pending'} />{' '}
            <Link to={`/compare?order=${encodeURIComponent(o.id)}&b=${encodeURIComponent(data?.snapshot ?? '')}`}>Compare with an earlier version</Link>
          </p>
          {data?.freshness === 'stale' ? (
            <p className="muted stale-line"><span aria-hidden="true">⚠</span> {staleAsOfText(data.captured_at ?? data.submitted_at)}</p>
          ) : null}
          <div className="two-col">
            <Section title="Customer balance">
              <p className="muted">What the customer has paid so far and what they still owe for this booking.</p>
              <dl className="amounts">
                <dt>Total</dt><dd><Money cents={o.total_cents} /></dd>
                <dt>Received</dt><dd><Money cents={o.received_cents} /></dd>
                <dt>Balance due</dt><dd><Money cents={o.balance_cents} /></dd>
              </dl>
              <p>
                Payout from the platform: {dueText(o.settlement_due_state)}. {settlementPlain(o.settlement_due_state, o.expected_date)}
              </p>
              <p>
                Actual settlement received <Money cents={o.net_settlement_cents} />
                {o.net_settlement_cents === null ? <span className="muted"> (not reported yet)</span> : null}
              </p>
            </Section>
            <Section title="Margin before commission">
              <p className="muted">Fixed from agreed figures: the order total, less the platform fee, less the agreed supplier cost. Commission is paid out of this afterwards.</p>
              <dl className="amounts">
                <dt>Order total</dt><dd><Money cents={o.total_cents} /></dd>
                <dt>Platform fee</dt><dd><Money cents={o.expected_fee_cents} /></dd>
                <dt>Agreed supplier cost</dt><dd><Money cents={o.agreed_cents} /></dd>
                <dt>Invoice</dt><dd><Money cents={o.invoice_cents} /></dd>
                <dt>Invoice difference</dt><dd>{o.discrepancy_cents === null ? 'None recorded' : formatSigned(o.discrepancy_cents)}</dd>
                <dt>{o.margin_kind === 'realized' ? 'Settled margin' : 'Margin'}</dt>
                <dd><Money cents={o.margin_cents} /></dd>
              </dl>
              {o.discrepancy_cents ? (
                <p className="muted">
                  The supplier invoice is {formatMoney(Math.abs(o.discrepancy_cents))} {o.discrepancy_cents > 0 ? 'higher' : 'lower'} than the agreed cost.
                </p>
              ) : null}
              {o.invoice_cents === null ? <p className="muted">No supplier invoice is on record yet.</p> : null}
              <p className="muted">{marginStateText(o.margin_kind, o.margin_cents)}</p>
            </Section>
          </div>

          <Section title="Commission allocation">
            {o.commission ? (
              <>
                <p>
                  Commission pool <Money cents={o.commission.pool_cents} /> (worked out on <Money cents={o.commission.basis_cents} />) ·{' '}
                  <StatusPill text={commissionStateText(o.commission.state)} tone={o.commission.state === 'HELD' ? 'pending' : 'neutral'} />
                </p>
                {o.commission.state === 'HELD' ? <p className="muted">On hold while the invoice difference is open. Nothing is paid out yet.</p> : null}
                {o.commission.state === 'ESTIMATED' ? <p className="muted">An estimate, not a final amount.</p> : null}
                {o.commission.allocations.length === 0 ? <p>{o.commission.reason ?? 'A review is needed before commission can be split. Nothing is shown yet.'}</p> : (
                  <table>
                    <caption className="visually-hidden">Commission split between agents</caption>
                    <thead><tr><th scope="col">Agent</th><th scope="col" className="num">Share of the pool</th><th scope="col" className="num">Commission amount</th><th scope="col">Messages counted</th></tr></thead>
                    <tbody>
                      {shares.map((a) => (
                        <tr key={a.agent}>
                          <th scope="row">{a.agent}</th>
                          <td className="num">{(a.weight_bps / 100).toFixed(0)}%</td>
                          <td className="num"><Money cents={a.amount_cents} /></td>
                          <td title={a.message_ids.join(', ') || undefined}>
                            {a.message_ids.length === 0 ? 'None' : `${a.message_ids.length} ${a.message_ids.length === 1 ? 'message' : 'messages'}`}
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                )}
                {o.commission.allocations.length > shares.length ? <p className="muted small">Agents with a 0% share are not listed.</p> : null}
                <p className="muted">{o.attribution_note ?? 'Illustrative attribution, not an actual staff model.'}</p>
              </>
            ) : <p>No commission is shown for this booking.</p>}
          </Section>

          {o.line_allocations && o.line_allocations.length ? (
            <Section title="Supplier invoice split across bookings">
              <p className="muted">Part of a shared supplier bill that was assigned to this booking.</p>
              <ul className="plain">
                {o.line_allocations.map((a) => (
                  <li key={a.allocation_id}>Share of invoice {a.invoice_id}, line {a.line_id}: <Money cents={a.amount_cents} label="Allocated cost" /> · {allocationStateText(a.state)}{' '}
                    <span className="muted small">Reference {a.allocation_id}</span>
                  </li>
                ))}
              </ul>
            </Section>
          ) : null}

          <Section title="Pickup claims">
            {o.pickup.state === 'verified' && o.pickup.approved_value ? (
              <p>
                <StatusPill text="Confirmed" tone="ok" />{' '}
                <span title={[o.pickup.approved_value.date, o.pickup.approved_value.time, o.pickup.approved_value.timezone].filter(Boolean).join(' ')}>
                  {claimWhen(o.pickup.approved_value)}
                </span>
                . Both original claims remain below.
              </p>
            ) : <p><StatusPill text="Not confirmed" tone="pending" /> The sources disagree, so neither time counts as fact until someone on your team decides.</p>}
            {(data?.order?.claims ?? []).length ? (
              <ul className="claims">{(o.claims ?? []).filter((c) => c.field === 'pickup').map((c) => <ClaimCard key={c.claim_id} c={c} />)}</ul>
            ) : <p className="muted">{o.pickup.claims.length ? `${o.pickup.claims.length} pickup ${o.pickup.claims.length === 1 ? 'claim is' : 'claims are'} on record, but the details are not available here.` : 'No pickup claims have been captured yet.'}</p>}
            {(o.claims ?? []).some((c) => c.field !== 'pickup') ? (
              <>
                <h3>Tour, party size and pickup place</h3>
                <ul className="claims">{(o.claims ?? []).filter((c) => c.field !== 'pickup').map((c) => <ClaimCard key={c.claim_id} c={c} />)}</ul>
              </>
            ) : null}
            {o.review_cases.map((c) => (
              <p key={c}><Link to={withSnapshot(`/reviews/${c}`)} title={c}>Open the case: {caseLabel(c)}</Link></p>
            ))}
          </Section>

          <Provenance fields={traceFieldsFromClaims(o.claims ?? [], o.evidence)} />

          <Section title="Evidence">
            <p className="muted">The documents and messages behind the figures above.</p>
            <EvidenceList items={o.evidence ?? []} />
          </Section>
        </>
      ) : null}
    </>
  );
}
