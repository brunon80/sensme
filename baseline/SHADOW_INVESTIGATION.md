# Shadow Investigation — black accumulation at the far end of the album stack

Status: **root cause conclusively identified; minimal one-line fix implemented
and validated.** Nothing committed.

Reference: user screenshot of the live app (far cards fading to black) +
direct PSP check confirming the original has no such accumulation.

## 1. Root cause

Two compounding defects in the 3D shadow pass (`apps/web/src/ui/cards3d.ts`):

1. **Shadow blur margin did not scale with the card's transform scale.**
   `apply()` sized each shadow plane with
   `pad = (40 / viewH) / (np.size * c.scale)` — dividing by the card scale
   `c.scale` made the shadow's world-space blur margin a **constant 40 CSS px
   at every depth**. CSS `box-shadow` is painted in the element's local box
   and the element's `transform: scale(s)` scales the shadow with it, so the
   DOM fallback's far cards (s ≈ 0.3) have ~12 px shadows. The 3D far cards
   got 40 px shadows — 3–4× too large relative to their size.
   (The shadow *texture* was always built correctly in card-local units —
   `buildShadowTex` uses `p = 40/viewH/np.size` — but `apply()` over-enlarged
   the plane beyond the texture's designed margin, stretching the blur.)

2. **Transparent shadow planes stack over every farther card face.**
   Shadows use `depthTest: false` + `renderOrder = order − 0.01`, i.e. each
   card's shadow is drawn **after all farther cards' faces** (this matches
   DOM stacking: a nearer element's shadow paints over lower-z elements).
   Because the slot chain converges at the far end (card spacing < the 40 px
   margin), every far card's face received the 0.6-alpha black shadow layer
   of many nearer cards: `1 − Π(1 − 0.6·aᵢ)` → black.

The DOM fallback has the same stacking (cause 2) but never showed the bug
because its shadows scale with the cards (cause 1 absent) and mostly fall in
the gaps between cards. **Cause 1 is the regression; cause 2 is the
mechanism that turns it into accumulation.**

## 2. Diagnostic experiments

Temporary `?shadowdiag=<mode>` modes were added to `cards3d.ts` (all six
requested experiments), the same 12-track stack state was captured under
each at 1280×720, and the **mean luminance of every card face** was sampled
at the DOM proxy rects (near → far). Screenshots: `baseline/shadow/diag/`.

| mode | experiment | face luminance (near → far) | verdict |
|---|---|---|---|
| `default` | current behavior | 182,173,157,149,141,133,126,120,111,**92** | bug reproduced |
| `off` | no shadow planes | 182,178,173,173,173,173,172,170,170,170 | shadows are the cause |
| `only` | shadow planes only | 66,56,45,39,44,35,25,22,20,15 | far end is one black smear of overlapping planes |
| `opaque` | transparency disabled | flat (173) | accumulation is a **transparent-blend** artifact (opaque pass sorts front-to-back, faces overwrite) |
| `nozw` | depthWrite+depthTest enabled | identical to default | **depth sorting is not involved** (planes are coplanar at z=0) |
| `order` | all shadows before all cards | flat (173) | **stacking order is the mechanism**: shadows never land on farther faces |
| `heat` | solid-red shadow planes | 182,153,137,128,121,115,109,104,97,96 | red saturation grows toward the far end = **overlap count grows with depth** |
| `fix` | blur margin scaled by card scale | 182,173,169,169,169,169,169,168,166,166 | candidate fix |
| `dom` | DOM fallback (approved PSP-fidelity reference) | 180,176,171,170,170,168,167,164,163,158 | reference curve |

Ruled out: geometry intersection (planes are coplanar behind their cards,
never intersect), wrong positioning/scaling of the shadow *offset* (the 8 px
y-offset was already correctly scaled by `c.scale`), depth test/write,
water-reflection interaction (shadows are not in `reflScene`).

## 3. Fix (implemented)

One line in `Cards3D.apply()` — express the blur margin in card-LOCAL units
(constant pad), exactly mirroring how CSS scales `box-shadow` with the
element transform:

```ts
// before: world margin = 40 px at every depth
const pad = (40 / this.viewH) / (np.size * c.scale);
// after: world margin = 40·s px (s = card scale) — same as DOM
const pad = 40 / this.viewH / np.size;
```

The shadow texture (`buildShadowTex`) already encodes the blur in card-local
units, so the plane scale now matches the texture's designed margin at every
depth — no texture change needed. The y-offset was already scale-correct.
All `?shadowdiag` diagnostic code was removed after the experiment.

Reversible: restore the single `pad` expression to revert.

## 4. Validation

- **Face luminance (12-track stack, 1280×720)** after fix:
  `182,173,169,169,169,169,169,168,166,166` — no collapse; matches the DOM
  reference shape (`180,176,171,170,170,168,167,164,163,158`), slightly
  brighter at the far end. Depth/separation preserved (gaps + near-card
  shadows unchanged).
- **Full capture set** (`baseline/shadow/shots/`, 4 viewports) vs the
  Phase 0 DOM baseline: all above-water diffs in the documented noise band
  (1.2–9.2; 06b/480×272 are the known capture-jitter shots) — and **lower
  than the buggy build was** (01: 1.56 vs 2.27, 03: 3.71 vs 5.56,
  480×272: 7.3 vs 10.6): the fix moves the 3D render *closer* to the
  approved reference.
- Side-by-side of shot 03 (receding stack): 3D and DOM are visually
  equivalent; far cards retain brightness.
- Typecheck + build clean; zero console/page errors in all probe runs.

## 5. Expected visual impact

- Far stack cards keep their artwork brightness (no black gradient).
- Shadows near the selected card are unchanged (s ≈ 1 → identical margin).
- Mid/far shadows shrink proportionally — matching the DOM fallback and the
  PSP reference: separation comes from gaps and slight dimming, not from
  stacked darkening.

## 6. Trade-offs

- The 3D far end is marginally *brighter* than the DOM fallback curve
  (166 vs 158 at the last card): the DOM's nearer-element-shadow-over-
  farther-element stacking overlaps slightly more at the very far end.
  Both are within the PSP-fidelity target (no accumulation); not worth
  compensating.
- Shadow planes still draw over farther cards (DOM-faithful stacking).
  With scale-correct margins the overlap is small and matches the
  reference; the `order` diagnostic proved a zero-overlap alternative is
  possible but it would *remove* the near-card shadow cast onto the next
  card, which the DOM/PSP reference has.

## 7. Files

- `apps/web/src/ui/cards3d.ts` — one-line `pad` fix + comment update
  (diagnostic code added and fully removed during the investigation).
- Artifacts: `baseline/shadow/` — `probe-shadow.mjs`, `diag/shadow-*.png`
  (all diagnostic modes), `shadow-default.png` (post-fix), `shots/` +
  `geometry/` (post-fix capture set).
