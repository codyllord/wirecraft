# Phase 0 findings (2026-11-28)

Reproduce with `cargo run --release --example phase0`. Engine: necpp v2.3.5; cross-check:
Ubuntu nec2c 1.3.1. On the spike's cases they agree within about 0.5%.

## Against theory: 20 m dipole, free space, lossless, 1 mm radius

| quantity | result | expected |
|---|---|---|
| resonant length | 0.485 wl | 0.48-0.49 for wire this thin |
| feed resistance | 72.1 ohm | 70-73 |
| peak gain | 2.14 dBi | 2.13 |
| power reaching the far field | 99.9% | 100% |

## 40 m EFHW

**Geometry is assumed:** 20.3 m of 1 mm copper, fed at 3.8 m, far end 2.5 m, 2 m vertical
counterpoise, average ground (er 13, 5 mS/m), ideal 49:1. No house, gutter or coax.

| MHz | feed Z | SWR via 49:1 | far field / input | peak |
|---|---|---|---|---|
| 7.074 | 4230 +328j | 1.74 | 28% | 2.5 dBi at 85 deg |
| 14.074 | 1166 +741j | 2.34 | 42% | 4.2 dBi at 55 deg |
| 21.074 | 548 +531j | 4.70 | 52% | 5.2 dBi at 45 deg |
| 28.074 | 327 +434j | 7.73 | 56% | 5.9 dBi at 35 deg |

- **Ground dominates.** Wire loss is about 4%; ground takes most of the rest. Raising the
  wire 1.5 m takes 40 m from 28% to 44%.
- **Pattern and efficiency are stable** under segment and counterpoise changes.
- **Feed reactance is not converged.** At 7.074 MHz it goes +328j, -195j, -510j as segments
  shrink from 0.25 to 0.0625 m, and R moves 4230 to 4600. Counterpoise length swings it by
  about +/-900 ohm. Do not trim an EFHW from these impedances.
- The far-field figure excludes ground wave, and the SWR excludes real transformer loss.

## Engine gotchas

- **nec2c accepts crossing wires** without complaint; nec2++ rejects them. We default to nec2++.
- **NEC-2 near ground:** upstream necpp documents that every SOMNEC-based engine is badly
  wrong for a horizontal dipole 0.02 wl above near-perfect ground
  (`testharness/data/sommerfeld_near_ground.nec`). That is an extreme case; it was not tested
  here over real soil. Phase 1 validation should warn on very low wires.
- nec2++ prints `SEGMENT LENGTH TOO SMALL` below 0.02 wl, which is stricter than the usual
  NEC-2 guidance. It is a warning only.
- Over a range, list both endpoints in `RP` (0..360, not 0..350) or the average gain is wrong.

## For phase 1

- A source model for end-fed wires that converges, or a clear "impedance unreliable" flag.
- An automatic convergence check (re-run with finer segments and compare).
- Geometry validation of our own, so it does not depend on which engine is used.
