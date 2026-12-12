import { useEffect, useRef, useState } from 'react';
import { Link } from 'react-router-dom';
import { api } from '../api/client';
import { ErrorNote, Loading, Section, StatusPill } from '../components/ui';
import { LoadProblem } from '../components/Provenance';
import { friendlyTime, humanize } from '../lib/format';
import { useAction, useLoad } from '../lib/hooks';
import type { Agent, AgentRun } from '../api/types';

export const REFRESH_MS = 10_000;

export function scheduleText(seconds: number | null | undefined): string {
  if (!seconds || seconds <= 0) return 'No schedule';
  if (seconds < 60) return `Every ${seconds} seconds`;
  const m = Math.round(seconds / 60);
  if (seconds < 3600) return m === 1 ? 'Every minute' : `Every ${m} minutes`;
  const h = Math.round(seconds / 3600);
  if (seconds < 86400) return h === 1 ? 'Every hour' : `Every ${h} hours`;
  return seconds === 86400 ? 'Every day' : `Every ${Math.round(seconds / 86400)} days`;
}

const STATUS_TEXT: Record<string, string> = {
  ok: 'Updated the graph',
  unchanged: 'Nothing new',
  skipped: 'Skipped',
  failed: 'Failed',
};
const statusTone = (s: string): 'ok' | 'pending' | 'error' | 'neutral' =>
  s === 'ok' ? 'ok' : s === 'failed' ? 'error' : s === 'skipped' ? 'pending' : 'neutral';

const REASONS: Record<string, string> = {
  portal_unavailable: 'The source could not be reached',
  network: 'The source could not be reached',
  timeout: 'The source took too long to answer',
  login_required: 'The source asked for a login',
  blocked: 'The source refused the request',
  rate_limited: 'The source asked us to slow down',
  page_too_large: 'The page was larger than we accept',
  unexpected_final_url: 'The source sent us to a different page than expected',
  cache_hit: 'The source returned an old saved copy instead of the live page',
  unparseable: 'The source answered, but not in a form we could read',
};
export function reasonText(code: string | null | undefined): string {
  if (!code) return 'The reason was not reported';
  return REASONS[code] ?? `The pull did not complete (${humanize(code).toLowerCase()})`;
}

export function changesText(c: AgentRun['changes']): string {
  if (!c) return 'No change details';
  const parts: string[] = [];
  const add = (n: number, one: string, many: string) => { if (n > 0) parts.push(`${n} ${n === 1 ? one : many}`); };
  add(c.new_orders, 'new order', 'new orders');
  add(c.new_claims, 'new claim', 'new claims');
  add(c.new_evidence, 'new evidence item', 'new evidence items');
  add(c.new_cases, 'new review case', 'new review cases');
  add(c.offers_new ?? 0, 'new competitor offer', 'new competitor offers');
  add(c.offers_updated ?? 0, 'competitor offer updated', 'competitor offers updated');
  add(c.price_changes ?? 0, 'price change', 'price changes');
  add(c.seats_changes ?? 0, 'seat change', 'seat changes');
  return parts.length ? parts.join(', ') : 'No changes';
}

function RunStatus({ run }: { run: AgentRun }) {
  return <StatusPill text={STATUS_TEXT[run.status] ?? humanize(run.status)} tone={statusTone(run.status)} />;
}

function AgentRow({ a, busy, onRun, onPause }: { a: Agent; busy: boolean; onRun: () => void; onPause: () => void }) {
  const r = a.last_run;
  return (
    <tr>
      <th scope="row">
        {a.name}
        <div className="muted small">{humanize(a.kind)}</div>
      </th>
      <td>{a.source}</td>
      <td>{scheduleText(a.schedule_seconds)}</td>
      <td>
        {r ? (
          <>
            <RunStatus run={r} /> <span className="muted">{friendlyTime(r.finished_at ?? r.started_at)}</span>
            <div className="muted small">{r.status === 'failed' ? reasonText(r.error_code) : changesText(r.changes)}</div>
          </>
        ) : <span className="muted">Has not run yet</span>}
      </td>
      <td>{a.paused ? <StatusPill text="Paused" tone="pending" /> : friendlyTime(a.next_run_at)}</td>
      <td>
        <div className="actions">
          <button type="button" className="primary" disabled={busy} onClick={onRun} aria-label={`Run ${a.name} now`}>Run now</button>
          <button type="button" disabled={busy} onClick={onPause} aria-label={`${a.paused ? 'Resume' : 'Pause'} ${a.name}`}>{a.paused ? 'Resume' : 'Pause'}</button>
        </div>
      </td>
    </tr>
  );
}

/** Link to Compare for the snapshot a run produced, against the previous different one when known. */
function compareTo(runs: AgentRun[], i: number): string | null {
  const snap = runs[i].snapshot;
  if (!snap) return null;
  const prev = runs.slice(i + 1).find((r) => r.snapshot && r.snapshot !== snap)?.snapshot;
  return prev ? `/compare?a=${encodeURIComponent(prev)}&b=${encodeURIComponent(snap)}` : `/compare?b=${encodeURIComponent(snap)}`;
}

export function AgentsPage() {
  const agents = useLoad(() => api.agents(), []);
  const runs = useLoad(() => api.agentRuns(50), []);
  const action = useAction();
  const [busyId, setBusyId] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const reloadAll = useRef(() => {});
  reloadAll.current = () => { agents.reload(); runs.reload(); };
  useEffect(() => {
    const t = setInterval(() => reloadAll.current(), REFRESH_MS);
    return () => clearInterval(t);
  }, []);

  const list = agents.data?.agents ?? [];
  const log = runs.data?.runs ?? [];
  const nameOf = (r: AgentRun) => r.agent_name ?? list.find((a) => a.id === (r.agent_id ?? r.agent))?.name ?? r.agent_id ?? r.agent ?? 'Unknown agent';

  async function act(a: Agent, kind: 'run' | 'pause') {
    setBusyId(a.id);
    setNotice(null);
    const ok = await action.run(() => (kind === 'run' ? api.runAgent(a.id) : api.pauseAgent(a.id, !a.paused)).then(() => true));
    setBusyId(null);
    if (ok) {
      setNotice(kind === 'run' ? `${a.name} was asked to run now. Results appear in the run log below.` : `${a.name} is now ${a.paused ? 'running on its schedule' : 'paused'}.`);
      reloadAll.current();
    }
  }

  return (
    <>
      <h1>Pull agents</h1>
      <p className="intro">
        Each agent reads one source on a schedule and adds what is new to the graph. If a pull fails, the graph simply stays on the last good
        saved version. <Link to="/sources">See how the data comes together</Link>. This page refreshes every 10 seconds.
      </p>
      <LoadProblem error={agents.error} onRetry={agents.reload} what="The pull agents list" />
      {agents.loading && !agents.data ? <Loading what="agents" /> : null}
      {notice ? <p className="note note-ok" role="status">{notice}</p> : null}
      <ErrorNote error={action.error} />
      {agents.data ? (
        <Section title="Agents">
          {list.length === 0 ? <p>No pull agents are set up yet.</p> : (
            <div className="scroll" role="region" aria-label="Pull agents" tabIndex={0}>
              <table>
                <caption className="visually-hidden">Pull agents, their schedule and last run</caption>
                <thead>
                  <tr><th scope="col">Agent</th><th scope="col">Source</th><th scope="col">Schedule</th><th scope="col">Last run</th><th scope="col">Next run</th><th scope="col">Actions</th></tr>
                </thead>
                <tbody>
                  {list.map((a) => (
                    <AgentRow key={a.id} a={a} busy={busyId === a.id} onRun={() => act(a, 'run')} onPause={() => act(a, 'pause')} />
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </Section>
      ) : null}
      {agents.data ? (
        <Section title="Run log">
          <LoadProblem error={runs.error} onRetry={runs.reload} what="The run log" />
          {runs.loading && !runs.data ? <Loading what="run log" /> : null}
          {runs.data && log.length === 0 ? <p>No runs yet. Use Run now above to start one.</p> : null}
          {log.length ? (
            <div className="scroll" role="region" aria-label="Run log" tabIndex={0}>
              <table>
                <caption className="visually-hidden">The 50 most recent pulls, newest first</caption>
                <thead><tr><th scope="col">Started</th><th scope="col">Agent</th><th scope="col">Result</th><th scope="col">What changed</th><th scope="col">Saved version</th></tr></thead>
                <tbody>
                  {log.map((r, i) => {
                    const to = compareTo(log, i);
                    return (
                      <tr key={`${r.agent_id ?? r.agent}-${r.started_at}-${i}`}>
                        <td>{friendlyTime(r.started_at)}</td>
                        <th scope="row">{nameOf(r)}</th>
                        <td><RunStatus run={r} /></td>
                        <td>
                          {r.status === 'failed' ? (
                            <>
                              {reasonText(r.error_code)}. The graph stayed on the last good saved version.
                              {r.error_code ? <details className="tech tech-quiet"><summary>Technical details</summary><div className="tech-body small"><span>Error code <code>{r.error_code}</code></span></div></details> : null}
                            </>
                          ) : r.status === 'skipped' ? 'Skipped, so nothing was read this time.' : changesText(r.changes)}
                        </td>
                        <td>{to ? <Link to={to}>Compare this version</Link> : <span className="muted">None</span>}</td>
                      </tr>
                    );
                  })}
                </tbody>
              </table>
            </div>
          ) : null}
        </Section>
      ) : null}
    </>
  );
}
