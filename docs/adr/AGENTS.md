# Purpose

- durable architectural decision records: the non-obvious *why* behind the code.

## Ownership

- [README.md](README.md) indexes the records; one file per decision area, `NNNN-<slug>.md`.
- runtime contracts stay in [../src/AGENTS.md](../src/AGENTS.md); a record holds only the constraint or trade-off behind them.

## Local Contracts

- a record explains the decision, not the implementation: constraints, alternatives rejected, and consequences.
- update or replace the record when the decision changes; never restate it as a code comment.
- new records take the next free number and get a README row.

## Work Guidance

- terse, factual, lowercase prose. link the code path when the record reads oddly without it.

## Verification

- `cargo test --locked comment_budget` fails when code comments grow; budgets only shrink.

## Child DOX Index

- none.
