import { NavLink, Outlet, Link } from 'react-router-dom';
import { clearOperatorKey, MOCK } from '../api/client';
import { useSnapshotParam } from '../lib/hooks';
import { MockBadge } from './ui';

export function Layout() {
  const { snapshot, withSnapshot } = useSnapshotParam();
  const nav: [string, string][] = [
    ['/', 'Review queue'],
    ['/orders', 'Orders'],
    ['/compare', 'Compare snapshots'],
    ['/memory', 'Company memory'],
    ['/events', 'Test links'],
    ['/ingest', 'Ingest'],
  ];
  return (
    <>
      <a className="skip" href="#main">Skip to main content</a>
      <header className="topbar">
        <div className="shell topbar-inner">
          <Link to="/" className="brand">Pecunia</Link>
          <span className="pill pill-neutral">Synthetic data</span>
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
        </nav>
      </header>
      <main id="main" tabIndex={-1} className="shell">
        <Outlet />
      </main>
    </>
  );
}
