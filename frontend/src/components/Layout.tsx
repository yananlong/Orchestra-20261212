import { useEffect, useState } from 'react';
import { NavLink, Outlet, Link, useLocation } from 'react-router-dom';
import { clearOperatorKey, DEMO_OPERATOR_KEY, getOperatorKey, MOCK } from '../api/client';
import { useSnapshotParam } from '../lib/hooks';
import { usePageTitle } from '../lib/usePageTitle';
import { MockBadge } from './ui';

const NARROW = '(max-width: 640px)';

/** True on phone-width screens, where the less-used tools fold into a menu. Desktop is never narrow. */
function useNarrow(): boolean {
  const query = () => (typeof window !== 'undefined' && typeof window.matchMedia === 'function' ? window.matchMedia(NARROW) : null);
  const [narrow, setNarrow] = useState(() => query()?.matches ?? false);
  useEffect(() => {
    const mq = query();
    if (!mq) return;
    const on = () => setNarrow(mq.matches);
    on();
    mq.addEventListener?.('change', on);
    return () => mq.removeEventListener?.('change', on);
  }, []);
  return narrow;
}

export function Layout() {
  const { snapshot, withSnapshot } = useSnapshotParam();
  const narrow = useNarrow();
  const [moreOpen, setMoreOpen] = useState(false);
  const { pathname } = useLocation();
  usePageTitle();
  useEffect(() => { setMoreOpen(false); }, [pathname]);
  // The demo restores its built-in key on every load, so "Sign out" would only land back here.
  const demoSession = getOperatorKey() === DEMO_OPERATOR_KEY;
  // Only pages that actually load a saved version carry ?snapshot=; Test links and Company memory ignore it.
  const carries = (to: string) => (to === '/' || to === '/orders' ? withSnapshot(to) : to);
  const nav: [string, string][] = [
    ['/', 'Review queue'],
    ['/orders', 'Orders'],
    ['/events', 'Test links'],
    ['/tours', 'Tour bookings'],
    ['/competitors', 'Competitor prices'],
  ];
  // Setup and history tools sit apart from the everyday pages.
  const tools: [string, string][] = [
    ['/sources', 'How data came together'],
    ['/agents', 'Pull agents'],
    ['/compare', 'Compare versions'],
    ['/memory', 'Company memory'],
    ['/ingest', 'Update data'],
  ];
  const toolLinks = tools.map(([to, label]) => (
    <NavLink key={to} to={carries(to)} end={false} className="nav-tool">
      {label}
    </NavLink>
  ));
  return (
    <>
      <a className="skip" href="#main">Skip to main content</a>
      <header className="topbar">
        <div className="shell topbar-inner">
          <Link to="/" className="brand"><img src="/favicon.svg" alt="" width="24" height="24" className="brand-mark" />Pecunia</Link>
          <MockBadge />
          {snapshot ? (
            <span className="pill pill-pending" title="You opened a saved version instead of the latest. The notice under the page title says whether it can be changed.">Viewing saved version</span>
          ) : <span className="muted">Latest</span>}
          <span className="spacer" />
          {!MOCK ? (
            <button
              type="button"
              className="link-button"
              title={demoSession ? 'This demo signs you in again automatically with its built-in key. Resetting clears this tab and starts over.' : undefined}
              onClick={() => { clearOperatorKey(); location.assign('/'); }}
            >
              {demoSession ? 'Reset session' : 'Sign out'}
            </button>
          ) : null}
        </div>
        <nav aria-label="Primary" className="shell nav">
          {nav.map(([to, label]) => (
            <NavLink key={to} to={carries(to)} end={to === '/'}>
              {label}
            </NavLink>
          ))}
          {narrow ? (
            <details className="nav-more" open={moreOpen} onToggle={(e) => setMoreOpen(e.currentTarget.open)}>
              <summary>More tools</summary>
              <div className="nav-more-body">{toolLinks}</div>
            </details>
          ) : (
            <>
              <span className="nav-group muted">More tools</span>
              {toolLinks}
            </>
          )}
        </nav>
      </header>
      <main id="main" tabIndex={-1} className="shell">
        <Outlet />
      </main>
    </>
  );
}
