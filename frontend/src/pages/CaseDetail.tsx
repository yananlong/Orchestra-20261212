import { useEffect, useRef, useState } from 'react';
import { Link, useParams } from 'react-router-dom';
import { api } from '../api/client';
import type { ReviewDetail } from '../api/types';
import {
  AllocationForm, ClassifyForm, CitedDecision, DraftEditor, Excerpts, PickupForm, TourConfirmationForm,
} from '../components/forms';
import { ContextBar, ErrorNote, EvidenceList, Loading, Section, StatusPill } from '../components/ui';
import { useLoad, useSnapshotParam } from '../lib/hooks';
import { billSummary, decisionSummary, invoiceDifference } from '../lib/decisions';
import { caseStateText, formatMoney, friendlyTime, humanize, isReadOnly } from '../lib/format';
import { ClaimCard } from './OrderDetail';
import { ClientCallPanel } from '../components/ClientCall';
import { Provenance } from '../components/Provenance';
import { traceFieldsFromClaims } from '../lib/provenance';

/**
 * The decision part of a case. A decided case shows what was decided in words, with the form kept
 * behind "Change this decision". Once a save has happened in this visit the forms stay put, because
 * they are showing their own confirmation.
 */
function DecisionArea({ data, readOnly, reload }: { data: ReviewDetail; readOnly: boolean; reload: () => void }) {
  const c = data.case;
  const [saved, setSaved] = useState(false);
  const [changing, setChanging] = useState(false);
  const formsRef = useRef<HTMLDivElement>(null);
  useEffect(() => { if (changing) formsRef.current?.focus(); }, [changing]);
  const d = data.decision;
  const decided = !!d && c.state === 'resolved' && c.kind !== 'invoice_mismatch';
  const showForms = !decided || changing || saved;
  const replaces = decided && changing ? d : null;
  const onDone = () => { setSaved(true); reload(); };
  const common = { dependencyRevision: c.dependency_revision, readOnly, onDone, onReload: reload, replaces } as const;
  const evOptions = data.evidence.map((e) => ({ id: e.evidence_id, label: `${e.evidence_id} · ${e.locator}` }));
  return (
    <>
      {d && !saved ? (
        <div className="decided">
          <p className="note note-ok">
            <strong>{decided ? 'Decided on' : 'Last step recorded on'} {friendlyTime(d.decided_at)}:</strong> {decisionSummary(d, data.classification_items)}
            {d.stale ? ' The evidence changed after this decision, so review it again.' : ''}
          </p>
          <details className="tech">
            <summary>Technical record</summary>
            <p className="small">Decision recorded: {humanize(d.kind)} · version {d.version} · reviewer {d.reviewer}. ID {d.decision_id}.</p>
          </details>
          {decided && !changing && !readOnly ? <button type="button" onClick={() => setChanging(true)}>Change this decision</button> : null}
        </div>
      ) : null}
      {showForms ? (
        <div ref={formsRef} tabIndex={-1} className="decision-forms">
          {changing && !saved ? (
            <p>
              <button type="button" className="link-button" onClick={() => setChanging(false)}>Keep the earlier decision</button>
            </p>
          ) : null}
          {c.kind === 'pickup' ? (
            <PickupForm caseId={c.id} claims={data.claims} {...common} />
          ) : null}
          {c.kind === 'tour_confirmation' ? (
            <TourConfirmationForm caseId={c.id} fields={data.conflicted_fields ?? [...new Set(data.claims.map((cl) => cl.field))]} claims={data.claims} {...common} />
          ) : null}
          {c.kind === 'unit_meaning' ? (
            <CitedDecision caseId={c.id} kind="unit_meaning_case" evidenceOptions={evOptions} evidence={data.evidence} {...common} submitLabel="Resolve this case" intro="This corrects the case only. A reusable rule is proposed separately under Company memory." />
          ) : null}
          {c.kind === 'grouped_bill' && data.grouped_bill ? (
            <>
              <CitedDecision caseId={c.id} kind="identity_mapping" evidenceOptions={evOptions} {...common}
                lines={data.grouped_bill.lines.filter((l) => l.candidates.length > 1)} submitLabel="Resolve identity" intro="Review the candidates and the supplier response before choosing. No candidate is attached automatically." />
              <AllocationForm key={data.grouped_bill.lines.map((l) => l.candidates.map((x) => x.id).join('+')).join('|')} caseId={c.id} bill={data.grouped_bill} evidenceIds={data.evidence.map((e) => e.evidence_id)} {...common} />
            </>
          ) : null}
          {c.kind === 'duplicate_bundle' && data.classification_items ? (
            <ClassifyForm caseId={c.id} items={data.classification_items} evidenceIds={data.evidence.map((e) => e.evidence_id)} {...common} />
          ) : null}
        </div>
      ) : null}
    </>
  );
}

export function CaseDetail() {
  const { id = '' } = useParams();
  const { snapshot, withSnapshot } = useSnapshotParam();
  const { data, error, loading, reload } = useLoad(() => api.review(id, snapshot), [id, snapshot]);
  const readOnly = isReadOnly(data?.freshness);
  const c = data?.case;
  const isUnit = c?.kind === 'unit_meaning';
  const hasAmount = c?.amount_cents !== null && c?.amount_cents !== undefined;
  const difference = c?.kind === 'invoice_mismatch' ? invoiceDifference(c.amount_cents, data?.claims ?? []) : null;
  const longForm = !!data && (c?.kind === 'duplicate_bundle' || c?.kind === 'grouped_bill' || data.evidence.length > 3);
  return (
    <>
      <p><Link to={withSnapshot('/')}>← Review queue</Link></p>
      <h1>{c?.title ?? 'Case'}</h1>
      <ContextBar env={data} />
      <ErrorNote error={error} onRetry={reload} />
      {loading && !data ? <Loading what="case" /> : null}
      {data && c ? (
        <>
          <p>
            <StatusPill text={caseStateText(c.state)} tone={c.state === 'resolved' ? 'ok' : 'pending'} />{' '}
            {c.kind === 'invoice_mismatch' ? (difference ? <>{difference} · </> : null) : hasAmount ? <>{c.kind === 'grouped_bill' ? 'Invoice total' : 'Amount involved'} {formatMoney(c.amount_cents)} · </> : null}
            {c.order_id ? <Link to={withSnapshot(`/orders/${c.order_id}`)}>Booking {c.booking_ref}</Link> : null}
          </p>
          <div className={longForm ? 'two-col one-col' : 'two-col'}>
            <div>
              {isUnit ? (
                <Section title="What the supplier's documents say">
                  <Excerpts items={data.evidence} />
                </Section>
              ) : data.claims.length ? (
                <Section title="Claims">
                  <ul className="claims">{data.claims.map((cl) => <ClaimCard key={cl.claim_id} c={cl} />)}</ul>
                </Section>
              ) : null}
              {isUnit ? null : <Provenance fields={traceFieldsFromClaims(data.claims, data.evidence)} />}
              {data.grouped_bill ? (
                <Section title={`Grouped bill ${data.grouped_bill.invoice_id}`}>
                  <p>{billSummary(data.grouped_bill)}</p>
                  <div className="scroll" role="region" aria-label="Grouped bill lines" tabIndex={0}>
                  <table>
                    <thead><tr><th scope="col">Line</th><th scope="col" className="num">Qty × price</th><th scope="col" className="num">Total</th><th scope="col">Candidates</th><th scope="col">Unit meaning</th></tr></thead>
                    <tbody>
                      {data.grouped_bill.lines.map((l) => (
                        <tr key={l.line_id}>
                          <th scope="row">{l.line_id} {l.label}</th>
                          <td className="num">{l.quantity} × {formatMoney(l.unit_price_cents)}</td>
                          <td className="num">{formatMoney(l.total_cents)}</td>
                          <td>{l.candidates.map((x) => x.label).join(' or ') || 'None'}{l.candidates.length > 1 ? ' (unresolved)' : ''}</td>
                          <td>{l.unit_normalization?.status === 'applied' ? (l.unit_normalization.summary ?? 'Rule applied') : 'Not normalised, in review'}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                  </div>
                </Section>
              ) : null}
              {data.classification_items ? (
                <details className="tech">
                  <summary>Technical details: source rows</summary>
                  <div className="scroll" role="region" aria-label="Classification rows" tabIndex={0}>
                  <table>
                    <thead><tr><th scope="col">Row</th><th scope="col">Service</th><th scope="col">Order</th><th scope="col">Source</th><th scope="col">Lineage</th></tr></thead>
                    <tbody>
                      {data.classification_items.map((i) => (
                        <tr key={i.id}><th scope="row">{i.id}</th><td>{i.service_label}</td><td>{i.order_ref ?? 'Unknown'}</td><td>{i.source_id}</td><td>{i.lineage ?? 'Unknown'}</td></tr>
                      ))}
                    </tbody>
                  </table>
                  </div>
                </details>
              ) : null}
              {data.applied_rule ? (
                <Section title="Applied rule version">
                  <p>{data.applied_rule.rule_id} v{data.applied_rule.version}: unit means vehicle. Evidence {data.applied_rule.evidence_ids.join(', ')}.</p>
                </Section>
              ) : null}
              {isUnit ? null : (
                <Section title="Evidence">
                  {longForm ? (
                    <details className="tech">
                      <summary>Show the source evidence ({data.evidence.length} {data.evidence.length === 1 ? 'item' : 'items'})</summary>
                      <EvidenceList items={data.evidence} />
                    </details>
                  ) : <EvidenceList items={data.evidence} />}
                </Section>
              )}
            </div>
            <div>
              <Section title="Review and decide">
                {c.kind === 'pickup' && c.state === 'open' && c.booking_ref && !readOnly ? (
                  <ClientCallPanel bookingRef={c.booking_ref} onImported={reload} />
                ) : null}
                {data.draft ? (
                  <DraftEditor key={`${data.draft.version}-${data.draft.status}`} caseId={c.id} draft={data.draft} readOnly={readOnly} dependencyRevision={c.dependency_revision} onReload={reload} />
                ) : null}
                <DecisionArea key={c.id} data={data} readOnly={readOnly} reload={reload} />
              </Section>
            </div>
          </div>
        </>
      ) : null}
    </>
  );
}
