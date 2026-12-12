import { useState } from 'react';
import { Link, Route, Routes } from 'react-router-dom';
import { DEMO_OPERATOR_KEY, getOperatorKey, MOCK, setOperatorKey } from './api/client';
import { Layout } from './components/Layout';
import { SignIn } from './pages/SignIn';
import { ReviewQueue } from './pages/ReviewQueue';
import { OrdersPage } from './pages/Orders';
import { OrderDetailPage } from './pages/OrderDetail';
import { CaseDetail } from './pages/CaseDetail';
import { MemoryPage } from './pages/Memory';
import { ComparePage } from './pages/Compare';
import { CompetitorsPage } from './pages/Competitors';
import { IngestPage } from './pages/Ingest';
import { EventsPage } from './pages/Events';
import { TestPayPage } from './pages/TestPay';
import { SourcesPage } from './pages/Sources';
import { AgentsPage } from './pages/Agents';
import { ToursPage } from './pages/Tours';

function Operator() {
  const [authed, setAuthed] = useState(() => {
    if (MOCK || getOperatorKey()) return true;
    setOperatorKey(DEMO_OPERATOR_KEY);
    return true;
  });
  if (!authed) return <SignIn onDone={() => setAuthed(true)} />;
  return (
    <Routes>
      <Route element={<Layout />}>
        <Route index element={<ReviewQueue />} />
        <Route path="orders" element={<OrdersPage />} />
        <Route path="orders/:id" element={<OrderDetailPage />} />
        <Route path="reviews/:id" element={<CaseDetail />} />
        <Route path="memory" element={<MemoryPage />} />
        <Route path="compare" element={<ComparePage />} />
        <Route path="competitors" element={<CompetitorsPage />} />
        <Route path="ingest" element={<IngestPage />} />
        <Route path="events" element={<EventsPage />} />
        <Route path="sources" element={<SourcesPage />} />
        <Route path="agents" element={<AgentsPage />} />
        <Route path="tours" element={<ToursPage />} />
        <Route path="*" element={<><h1>Page not found</h1><p>We could not find that page. The link may be wrong. <Link to="/">Go back to the review queue</Link>.</p></>} />
      </Route>
    </Routes>
  );
}

export function App() {
  return (
    <Routes>
      <Route path="/test-pay/:token" element={<TestPayPage />} />
      <Route path="*" element={<Operator />} />
    </Routes>
  );
}
