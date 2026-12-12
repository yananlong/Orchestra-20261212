import { startServer } from './harness';

export default async function globalSetup() {
  const { state } = await startServer();
  process.env.E2E_BASE_URL = state.base;
  console.log(`pecunia up at ${state.base}; pids ${state.pids.join(', ')}`);
}
