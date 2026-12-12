import { useEffect, useRef, useState, type FormEvent } from 'react';
import { Link, useSearchParams } from 'react-router-dom';
import { api } from '../api/client';
import type { MemoryProposal, RuleVersion } from '../api/types';
import { ErrorNote, Field, Section, StatusPill } from '../components/ui';
import { useAction } from '../lib/hooks';
import { friendlyTime, formatDay } from '../lib/format';
import { evidenceCountText, ruleMeaning, scopeText } from '../lib/plain';

const stateText = (s: string) => (s === 'approved' ? 'Approved' : 'Proposed, not active');

function RuleRow({ r }: { r: RuleVersion }) {
  return (
    <tr>
      <th scope="row" data-label="Rule">{ruleMeaning(r.kind)}</th>
      <td data-label="Applies to">{scopeText(r.scope)}</td>
      <td data-label="Status"><StatusPill text={stateText(r.state)} tone={r.state === 'approved' ? 'ok' : 'pending'} /></td>
      <td data-label="Approved by">{r.approved_by ? `${r.approved_by}${r.approved_at ? `, ${friendlyTime(r.approved_at)}` : ''}` : 'Not approved yet'}</td>
      <td data-label="Based on">
        {evidenceCountText(r.evidence_ids)}
        <details className="tech">
          <summary>Technical details</summary>
          <div className="tech-body">
            <span>Rule {r.rule_id} version {r.version}</span>
            <span>Evidence: {r.evidence_ids.join(', ') || 'none'}</span>
          </div>
        </details>
      </td>
    </tr>
  );
}

/** Same look and focus behaviour as the confirm step on the case pages (`.confirm`). */
function ApproveConfirm({ busy, onBack, scope }: { busy: boolean; onBack: () => void; scope: string }) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => { ref.current?.focus(); }, []);
  return (
    <div className="confirm" role="group" aria-label="Confirm approving the rule" tabIndex={-1} ref={ref}>
      <p><strong>Approve this rule?</strong></p>
      <p>Once approved, the rule starts applying to later invoices that match it: {scope}. Your decision on the case stays as it is.</p>
      <div className="actions">
        <button type="submit" className="primary" disabled={busy}>{busy ? 'Approving…' : 'Yes, approve this rule'}</button>
        <button type="button" onClick={onBack} disabled={busy}>Go back</button>
      </div>
    </div>
  );
}

export function MemoryPage() {
  const [params] = useSearchParams();
  const propose = useAction();
  const approve = useAction();
  const prefilledDecision = !!params.get('decision');
  const prefilledEvidence = !!params.get('evidence');
  const [decisionId, setDecisionId] = useState(params.get('decision') ?? '');
  const [supplier, setSupplier] = useState('S1');
  const [product, setProduct] = useState('shuttle');
  const [from, setFrom] = useState('2026-12-05');
  const [evidence, setEvidence] = useState(params.get('evidence')?.split(',').join(', ') ?? '');
  const [proposal, setProposal] = useState<MemoryProposal | null>(null);
  const [versions, setVersions] = useState<RuleVersion[]>([]);
  const [confirming, setConfirming] = useState(false);

  const evidenceIds = evidence.split(',').map((s) => s.trim()).filter(Boolean);
  const missing = [
    !decisionId.trim() && 'settle the unit-meaning case first, then use its “Propose a reusable rule” link',
    !evidenceIds.length && 'add the evidence you relied on (open “Technical details”)',
    (!supplier.trim() || !product.trim() || !from) && 'fill in the supplier, product and start date',
  ].filter(Boolean);
  const canPropose = missing.length === 0;

  async function submit(e: FormEvent) {
    e.preventDefault();
    if (!canPropose) return;
    const p = await propose.run(() => api.propose({
      decision_id: decisionId.trim(), kind: 'source_unit_meaning',
      evidence_ids: evidenceIds,
      scope: { supplier, product, effective_from: from }, source_label: 'unit', meaning: 'vehicle',
    }));
    if (p) { setProposal(p); setVersions((v) => [...v, p.rule]); }
  }
  async function approveIt(e: FormEvent) {
    e.preventDefault();
    if (!proposal || !confirming) return;
    const r = await approve.run(() => api.approveProposal(proposal.proposal_id, {
      proposal_version: proposal.version, dependency_revision: proposal.dependency_revision,
    }));
    if (r) {
      setConfirming(false);
      setProposal({ ...proposal, state: 'approved' });
      setVersions((v) => [...v.filter((x) => !(x.rule_id === r.rule.rule_id && x.state === 'proposed')), r.rule]);
    }
  }
  const fromCase = prefilledDecision || !!proposal;
  const scopeSentence = proposal ? scopeText(proposal.rule.scope) : '';
  return (
    <>
      <h1>Company memory</h1>
      <p>Use this page after you settle a unit-meaning case, to turn that one decision into a reusable rule for future invoices from the same supplier.</p>
      <p className="muted">Settling a case only fixes that case. A rule is applied to every later invoice that matches it, so it needs its own approval.</p>
      {!fromCase ? (
        <Section title="Propose a reusable rule">
          <div className="memory-empty">
            <p>Settle a unit-meaning case first — then come back here from its “Propose a reusable rule” link.</p>
            <p className="muted">That link brings the decision and its evidence with it, so there is nothing to look up or type in.</p>
            <Link to="/" className="button-link">Go to the review queue</Link>
          </div>
        </Section>
      ) : (
      <Section title="Propose a reusable rule">
        <form onSubmit={submit}>
          {prefilledDecision ? (
            <div className="memory-summary note note-ok">
              <p><strong>Proposed from the unit-meaning case you just settled.</strong></p>
              <p>{ruleMeaning('source_unit_meaning')}. {prefilledEvidence ? `Based on ${evidenceCountText(evidenceIds)} from that case.` : 'No evidence came with the link, so add it under “Technical details”.'}</p>
            </div>
          ) : null}
          <div className="form-row">
            <Field label="Supplier">{(id) => <input id={id} value={supplier} onChange={(e) => setSupplier(e.target.value)} />}</Field>
            <Field label="Product">{(id) => <input id={id} value={product} onChange={(e) => setProduct(e.target.value)} />}</Field>
            <Field label="Applies to bookings created on or after" hint={from ? formatDay(from) : undefined}>{(id) => <input id={id} type="date" value={from} onChange={(e) => setFrom(e.target.value)} />}</Field>
          </div>
          <p>What the rule will say: when this supplier’s invoice says “unit”, it means one vehicle, not one traveler. The number of travelers does not change.</p>
          <details className="tech" open={!(prefilledDecision && prefilledEvidence)}>
            <summary>Technical details</summary>
            <div className="tech-body">
              <Field label="Case decision ID" hint="Filled in for you when you follow the link from the settled case.">{(id) => <input id={id} value={decisionId} onChange={(e) => setDecisionId(e.target.value)} />}</Field>
              <Field label="Evidence IDs (comma separated)">{(id) => <input id={id} value={evidence} onChange={(e) => setEvidence(e.target.value)} />}</Field>
            </div>
          </details>
          {!canPropose ? <p className="muted">To continue: {missing.join(', ')}.</p> : null}
          <button type="submit" className="primary" disabled={propose.busy || !!proposal || !canPropose}>Propose rule</button>
          {proposal ? <p className="muted">The rule is proposed. Approve it below to start using it.</p> : null}
          <ErrorNote error={propose.error} />
        </form>
      </Section>
      )}
      {proposal ? (
        <Section title="Approve the rule">
          <form onSubmit={approveIt}>
            <p>
              Status: <StatusPill text={stateText(proposal.state)} tone={proposal.state === 'approved' ? 'ok' : 'pending'} />
              {' '}
              {proposal.state === 'approved'
                ? 'The rule now applies to later invoices that match it.'
                : 'Until you approve it, the rule is not used anywhere. Once approved, it starts applying to later invoices that match it.'}
            </p>
            <p>{ruleMeaning(proposal.rule.kind)}. Applies to: {scopeSentence}.</p>
            <details className="tech">
              <summary>Technical details</summary>
              <div className="tech-body">
                <span>Proposal {proposal.proposal_id} version {proposal.version}</span>
                <span>Revision {proposal.dependency_revision}</span>
              </div>
            </details>
            {proposal.state === 'approved' ? <p className="muted">Nothing more to do here.</p> : null}
            {confirming && proposal.state !== 'approved' ? (
              <ApproveConfirm busy={approve.busy} scope={scopeSentence} onBack={() => setConfirming(false)} />
            ) : (
              <button type="button" className="primary" disabled={proposal.state === 'approved'} onClick={() => setConfirming(true)}>Approve rule</button>
            )}
            <ErrorNote error={approve.error} onRetry={() => { approve.clear(); setConfirming(false); setProposal(null); }} />
          </form>
        </Section>
      ) : null}
      {fromCase ? (
      <Section title="Rules from this visit">
        {versions.length === 0 ? <p className="muted">Nothing here yet — rules you propose or approve during this visit will be listed here. Rules from earlier visits are not shown on this page.</p> : (
          <table className="stack">
            <caption className="visually-hidden">Rules proposed or approved during this visit</caption>
            <thead><tr><th scope="col">Rule</th><th scope="col">Applies to</th><th scope="col">Status</th><th scope="col">Approved by</th><th scope="col">Based on</th></tr></thead>
            <tbody>{versions.map((r) => <RuleRow key={`${r.rule_id}-${r.version}-${r.state}`} r={r} />)}</tbody>
          </table>
        )}
      </Section>
      ) : null}
    </>
  );
}
