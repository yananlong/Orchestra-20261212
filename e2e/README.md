# Pecunia browser end-to-end tests

Playwright (Chromium) drives the real dashboard against the real `pecunia` binary. Synthetic data only.

## Run

```sh
cd backend && cargo build            # target/debug/pecunia
cd ../frontend && npm ci             # the suite runs `npm run build` itself
cd ../e2e && npm install && npx playwright install chromium
npx playwright test
```

The suite starts its own server on a free port with a temp data dir, builds `frontend/dist`, and stops everything afterwards. It records the server PID and its descendants (the graph gateway) and stops exactly those: SIGTERM, then SIGKILL after 4 s. No `pkill`.

- `tests/01-run-of-show.spec.ts`: sign-in, baseline, late_invoice A vs B, keyboard-only I1 draft and pickup flows, M1 and rule, G1 identity and allocation (underallocation blocked), D classification, voice test link and test-pay page, historical read-only.
- `tests/02-screen-checks.spec.ts`: axe scans, 1280x800 and 390x844 layouts, 44px targets, focus, labels, skip link, disclosures. Runs after file 01 against the same server.

Screenshots go to `e2e/artifacts/` (gitignored). Set `E2E_KEEP_DATA=1` to keep the temp data dir.
