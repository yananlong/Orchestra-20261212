import { useEffect, useState } from 'react';
import { NavLink, Outlet, Link, useLocation } from 'react-router-dom';
import { clearOperatorKey, MOCK } from '../api/client';
import { useSnapshotParam } from '../lib/hooks';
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
  useEffect(() => { setMoreOpen(false); }, [pathname]);
  const nav: [string, string][] = [
    ['/', 'Review queue'],
    ['/orders', 'Orders'],
    ['/events', 'Test links'],
  ];
  // Setup and history tools sit apart from the everyday pages.
  const tools: [string, string][] = [
    ['/compare', 'Compare versions'],
    ['/memory', 'Company memory'],
    ['/ingest', 'Update data'],
  ];
  const toolLinks = tools.map(([to, label]) => (
    <NavLink key={to} to={to === '/compare' || to === '/ingest' ? to : withSnapshot(to)} end={false} className="nav-tool">
      {label}
    </NavLink>
  ));
  return (
    <>
      <a className="skip" href="#main">Skip to main content</a>
      <header className="topbar">
        <div className="shell topbar-inner">
          <Link to="/" className="brand">Pecunia</Link>
          <MockBadge />
          {snapshot ? <span className="pill pill-pending">Snapshot {snapshot.slice(0, 10)} · read-only</span> : <span className="muted">Latest</span>}
          <span className="spacer" />
          {!MOCK ? (
            <button type="button" className="link-button" onClick={() => { clearOperatorKey(); location.assign('/'); }}>
              Sign out
            </button>
          ) : null}
        </div>
        <nav aria-label="Primary" className="shell nav">
          {nav.map(([to, label]) => (
            <NavLink key={to} to={to === '/compare' || to === '/ingest' ? to : withSnapshot(to)} end={to === '/'}>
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
