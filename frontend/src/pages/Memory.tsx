import { useState, type FormEvent } from 'react';
import { useSearchParams } from 'react-router-dom';
import { api } from '../api/client';
import type { MemoryProposal, RuleVersion } from '../api/types';
import { ErrorNote, Field, Section, StatusPill } from '../components/ui';
import { useAction } from '../lib/hooks';
import { formatTime } from '../lib/format';

function RuleRow({ r }: { r: RuleVersion }) {
  return (
    <tr>
      <th scope="row">{r.rule_id} v{r.version}</th>
      <td>{r.kind === 'source_unit_meaning' ? 'unit → vehicle' : r.kind}</td>
      <td>{Object.entries(r.scope).map(([k, v]) => `${k} ${v}`).join(', ')}</td>
      <td><StatusPill text={r.state === 'approved' ? 'Approved' : 'Proposed, not active'} tone={r.state === 'approved' ? 'ok' : 'pending'} /></td>
      <td>{r.approved_by ?? 'Not approved'} {r.approved_at ? `· ${formatTime(r.approved_at)}` : ''}</td>
      <td>{r.evidence_ids.join(', ') || 'None'}</td>
    </tr>
  );
}

export function MemoryPage() {
  const [params] = useSearchParams();
  const propose = useAction();
  const approve = useAction();
  const [decisionId, setDecisionId] = useState(params.get('decision') ?? '');
  const [supplier, setSupplier] = useState('S1');
  const [product, setProduct] = useState('shuttle');
  const [from, setFrom] = useState('2026-12-05');
  const [evidence, setEvidence] = useState(params.get('evidence')?.split(',').join(', ') ?? '');
  const [proposal, setProposal] = useState<MemoryProposal | null>(null);
  const [versions, setVersions] = useState<RuleVersion[]>([]);

  async function submit(e: FormEvent) {
    e.preventDefault();
    const p = await propose.run(() => api.propose({
      decision_id: decisionId.trim(), kind: 'source_unit_meaning',
      evidence_ids: evidence.split(',').map((s) => s.trim()).filter(Boolean),
      scope: { supplier, product, effective_from: from }, source_label: 'unit', meaning: 'vehicle',
    }));
    if (p) { setProposal(p); setVersions((v) => [...v, p.rule]); }
  }
  async function approveIt() {
    if (!proposal) return;
    const r = await approve.run(() => api.approveProposal(proposal.proposal_id, {
      proposal_version: proposal.version, dependency_revision: proposal.dependency_revision,
    }));
    if (r) {
      setProposal({ ...proposal, state: 'approved' });
      setVersions((v) => [...v.filter((x) => !(x.rule_id === r.rule.rule_id && x.state === 'proposed')), r.rule]);
    }
  }
  return (
    <>
      <h1>Company memory</h1>
      <p className="muted">A case decision is not a reusable rule. Propose a scoped rule, then approve it separately.</p>
      <Section title="Propose reusable rule: source unit meaning">
        <form onSubmit={submit}>
          <Field label="Case decision ID" hint="Resolve the unit-meaning case first, then use its decision ID.">
            {(id) => <input id={id} required value={decisionId} onChange={(e) => setDecisionId(e.target.value)} />}
          </Field>
          <div className="form-row">
            <Field label="Supplier">{(id) => <input id={id} value={supplier} onChange={(e) => setSupplier(e.target.value)} required />}</Field>
            <Field label="Product">{(id) => <input id={id} value={product} onChange={(e) => setProduct(e.target.value)} required />}</Field>
            <Field label="Effective from (booking created on or after)">{(id) => <input id={id} type="date" value={from} onChange={(e) => setFrom(e.target.value)} required />}</Field>
          </div>
          <Field label="Evidence IDs (comma separated)">{(id) => <input id={id} value={evidence} onChange={(e) => setEvidence(e.target.value)} required />}</Field>
          <p>Proposed meaning: source label <code>unit</code> means <code>vehicle</code>. Traveler count is unchanged.</p>
          <button type="submit" className="primary" disabled={propose.busy || !!proposal}>Propose rule</button>
          <ErrorNote error={propose.error} />
        </form>
      </Section>
      {proposal ? (
        <Section title="Approve proposal">
          <p>Proposal {proposal.proposal_id} v{proposal.version}: <StatusPill text={proposal.state === 'approved' ? 'Approved' : 'Proposed, not active'} tone={proposal.state === 'approved' ? 'ok' : 'pending'} /></p>
          <button type="button" className="primary" disabled={approve.busy || proposal.state === 'approved'} onClick={approveIt}>Approve rule</button>
          <ErrorNote error={approve.error} onRetry={() => { approve.clear(); setProposal(null); }} />
        </Section>
      ) : null}
      <Section title="Rule versions in this session">
        {versions.length === 0 ? <p className="muted">No rule proposed or approved in this session. The API has no list route; see NOTES.md.</p> : (
          <table>
            <thead><tr><th scope="col">Rule</th><th scope="col">Meaning</th><th scope="col">Scope</th><th scope="col">State</th><th scope="col">Approver</th><th scope="col">Evidence</th></tr></thead>
            <tbody>{versions.map((r) => <RuleRow key={`${r.rule_id}-${r.version}-${r.state}`} r={r} />)}</tbody>
          </table>
        )}
      </Section>
    </>
  );
}
