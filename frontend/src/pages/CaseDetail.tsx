import { Link, useParams } from 'react-router-dom';
import { api } from '../api/client';
import {
  AllocationForm, ClassifyForm, CitedDecision, DraftEditor, Excerpts, PickupForm, ReadOnlyNote,
} from '../components/forms';
import { ContextBar, ErrorNote, EvidenceList, Loading, Money, Section, StatusPill } from '../components/ui';
import { useLoad, useSnapshotParam } from '../lib/hooks';
import { caseStateText, formatMoney, formatTime, isReadOnly } from '../lib/format';
import { ClaimCard } from './OrderDetail';

export function CaseDetail() {
  const { id = '' } = useParams();
  const { snapshot, withSnapshot } = useSnapshotParam();
  const { data, error, loading, reload } = useLoad(() => api.review(id, snapshot), [id, snapshot]);
  const readOnly = isReadOnly(data?.freshness);
  const c = data?.case;
  const isUnit = c?.kind === 'unit_meaning';
  const evOptions = (data?.evidence ?? []).map((e) => ({ id: e.evidence_id, label: `${e.evidence_id} · ${e.locator}` }));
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
            {c.amount_cents !== null && c.amount_cents !== undefined ? <>Difference <Money cents={c.amount_cents} /> · </> : null}
            {c.order_id ? <Link to={withSnapshot(`/orders/${c.order_id}`)}>Booking {c.booking_ref}</Link> : null}
          </p>
          <div className="two-col">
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
              {data.grouped_bill ? (
                <Section title={`Grouped bill ${data.grouped_bill.invoice_id}`}>
                  <p>
                    Document total {formatMoney(data.grouped_bill.document_total_cents)} · linked {formatMoney(data.grouped_bill.linked_cents)} · unlinked {formatMoney(data.grouped_bill.unlinked_cents)} · pending {formatMoney(data.grouped_bill.pending_cents)}
                  </p>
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
                  <EvidenceList items={data.evidence} />
                </Section>
              )}
            </div>
            <div>
              <Section title="Review and decide">
                {readOnly ? <ReadOnlyNote /> : null}
                {data.decision ? (
                  <p className="note note-ok">
                    Decision {data.decision.decision_id}: version {data.decision.version} by {data.decision.reviewer} at {formatTime(data.decision.decided_at)}.
                    {data.decision.stale ? ' Stale: relevant evidence changed, review again.' : ''}
                  </p>
                ) : null}
                {data.draft ? (
                  <DraftEditor key={`${data.draft.version}-${data.draft.status}`} caseId={c.id} draft={data.draft} readOnly={readOnly} dependencyRevision={c.dependency_revision} onReload={reload} />
                ) : null}
                {c.kind === 'pickup' ? (
                  <PickupForm caseId={c.id} claims={data.claims} dependencyRevision={c.dependency_revision} readOnly={readOnly} onDone={reload} onReload={reload} />
                ) : null}
                {c.kind === 'unit_meaning' ? (
                  <CitedDecision caseId={c.id} kind="unit_meaning_case" evidenceOptions={evOptions} evidence={data.evidence} dependencyRevision={c.dependency_revision} readOnly={readOnly} onDone={reload} onReload={reload} submitLabel="Resolve this case" intro="This corrects the case only. A reusable rule is proposed separately under Company memory." />
                ) : null}
                {c.kind === 'grouped_bill' && data.grouped_bill ? (
                  <>
                    <CitedDecision caseId={c.id} kind="identity_mapping" evidenceOptions={evOptions} dependencyRevision={c.dependency_revision} readOnly={readOnly} onDone={reload} onReload={reload}
                      lines={data.grouped_bill.lines.filter((l) => l.candidates.length > 1)} submitLabel="Resolve identity" intro="Review the candidates and the supplier response before choosing. No candidate is attached automatically." />
                    <AllocationForm key={data.grouped_bill.lines.map((l) => l.candidates.map((x) => x.id).join('+')).join('|')} caseId={c.id} bill={data.grouped_bill} evidenceIds={data.evidence.map((e) => e.evidence_id)} dependencyRevision={c.dependency_revision} readOnly={readOnly} onDone={reload} onReload={reload} />
                  </>
                ) : null}
                {c.kind === 'duplicate_bundle' && data.classification_items ? (
                  <ClassifyForm caseId={c.id} items={data.classification_items} evidenceIds={data.evidence.map((e) => e.evidence_id)} dependencyRevision={c.dependency_revision} readOnly={readOnly} onDone={reload} onReload={reload} />
                ) : null}
              </Section>
            </div>
          </div>
        </>
      ) : null}
    </>
  );
}
