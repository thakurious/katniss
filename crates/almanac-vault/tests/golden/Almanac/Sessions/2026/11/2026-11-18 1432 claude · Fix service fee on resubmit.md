---
almanac_id: "session:claude:s1"
type: session
project: plat
date: 2026-11-18
tools: [claude]
status: done
feature: ad-1854
tags: [ad-1854]
---

# Fix service fee on resubmit

<!-- almanac:begin summary -->
> done · 12 prompts · claude · 14:32 to 15:32

## Goal
Make the service fee apply once.

## What changed
- `applyFee()` now checks `paid_at`
- Added a regression test

## Decisions
- Charge on first submit only; rejected: charging per resubmit

## Follow-ups
- Backfill old invoices

## Files
- `apps/web/fee.ts`
<!-- almanac:end summary -->

<!-- almanac:begin links -->
- Project: [[Almanac/Projects/plat|plat]]
- Feature: [[Almanac/Features/plat/Publishing order fulfilment|Publishing order fulfilment]]
- Day: [[Daybook/2026/2026-11-18|2026-11-18]]
- Branch: `fix/ad-1854-pro`

## Commits
- [`abc12345`](https://github.com/o/plat/commit/abc1234567890) fix(web): apply service fee once
<!-- almanac:end links -->
