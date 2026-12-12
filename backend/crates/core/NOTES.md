# pecunia-core notes

- `domain.rs`: unchanged by the finance module (no additive changes).
- `finance/`: pure functions. `commission()` has no roster, so zero-weight rows (e.g. A4) appear only via `commission_with(.., &CommissionContext{roster, ..})`.
