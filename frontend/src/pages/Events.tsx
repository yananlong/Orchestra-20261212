import { api } from '../api/client';
import { VoiceEvents } from '../components/Events';
import { ContextBar, ErrorNote, Loading } from '../components/ui';
import { useLoad } from '../lib/hooks';

export function EventsPage() {
  const { data, error, loading, reload } = useLoad(() => api.orders(), []);
  return (
    <>
      <h1>Voice activity and test links</h1>
      <ContextBar env={data} />
      <ErrorNote error={error} onRetry={reload} />
      {loading && !data ? <Loading what="events" /> : null}
      {data ? <VoiceEvents events={data.voice_events} /> : null}
    </>
  );
}
