# Infill study: flat and curved layers

Which infill gives the most stiffness and strength per gram, and does that change when
layers are curved? This study simulates the toolpaths SliceNP really prints. Its results
feed the strength model (`INFILL_LAWS` in `crates/core/src/strength/material.rs`).

**Everything here is simulation. No part was printed or broken for it.**

## Conclusions

1. **Wavy layers do not make infill meaningfully better.** At equal mass, waves changed
   the stiffness of seven of the eight patterns tested by -10 to +4% at 25% density.
   Gyroid gained 5 to 13% strength within the layer; cubic lost 5 to 11%. 3D honeycomb
   gained more, but most of that vanished on a finer mesh, and it stayed weaker than cubic.
2. **Tilted layers matter mostly because they turn the infill** relative to the load.
   Cubic changed by -14 to +23% depending on direction at 20 degrees. Honeycomb lost 54%
   of its strength across layers, because its walls no longer stand upright.
3. **Quarter cubic and cubic are the best all-round patterns** in this model once
   patterns with doubtful crossings are set aside (next point). Gyroid is about 22%
   weaker than cubic by mean strength, but has no crossings at all.
4. **Triangles, tri-hexagon and grid rank high here but low in published tests.** Their
   lines cross at the same place in every layer. The model treats those crossings as
   perfect; a real nozzle drags through them. We do not recommend them on this evidence.
5. Walls matter more than any of this. Spend filament there first.

## Recommended patterns

| Use | Pattern | Why |
|---|---|---|
| Default, flat or curved | **gyroid** | No crossings, similar in all directions, little affected by curving |
| Strong preset, flat layers | **cubic**, 20 to 25% | 28% higher mean strength than gyroid; also the choice supported by published work |
| Strong preset, tilted layers | **cubic** | Keeps its mean stiffness and strength at 20 degrees |
| Strong preset, wavy layers | **gyroid** or **cubic** | Cubic stays stronger, but loses up to 22% in one direction at 15% density |
| Load straight along the build direction, flat layers | **honeycomb** | Strongest across layers per gram of the usual choices, weakest within them |
| Avoid on tilted layers | honeycomb | Loses a third of its stiffness and half its strength across layers |
| Never for strength | lightning | Only holds up top surfaces |

Quarter cubic scored about 10% above cubic. We found no measured data for it, so it is an
option for the optimizer rather than a default.

A "Strong non-planar" preset that uses waves gets **no strength from its infill** that a
flat print would not have. Any benefit has to come from how layers in the walls lie
relative to the load, which `strength.analyze` and `strength.sweep` evaluate per part.

## Method

- SliceNP slices a block without walls or skins and writes the toolpath. Each extrusion
  move becomes solid at its true path, layer height and extruded volume. Ends are cropped
  so edge effects of the path generator do not count.
- The bead is 0.448 mm wide, the layer 0.2 mm high. Voxels are half a bead wide.
- Material is the library PLA, stiffer and stronger along layers than across them. On
  curved layers this direction follows the local layer.
- Six load cases (three pulls, three shears) are applied by prescribing uniform strain on
  the block's surface. Stiffness is given as a percentage of solid material.
- **Strength** is the average stress at which the worst 2% of the printed volume reaches
  the failure criterion, ignoring 1.5 mm next to the loaded surface. A plain maximum would
  depend on the mesh. Using 1% or 5% instead mostly shifts strength by 5 to 20%, and by up to
  about 50% for 3D honeycomb and cross hatch.
- **All comparisons use deposited mass**, not the density setting. The two differ: adaptive
  cubic at "40%" deposited 22%, honeycomb 7% more than set.

### What was run, and what was cut

- Flat layers at 10, 15, 25 and 40% for 17 patterns; at 10, 25 and 40% for concentric,
  Hilbert curve, Archimedean chords, octagram spiral and lightning.
- Curved layers at 25% for eight patterns: gyroid, cubic, quarter cubic, triangles,
  tri-hexagon, grid, honeycomb and 3D honeycomb. Shapes: waves of 0.3 mm over 6 mm, 0.6 mm
  over 12 mm and 1.0 mm over 12 mm, and tilts of 10 and 20 degrees. Gyroid and cubic also
  at 15%.
- **Cut to keep the run short:** all other curved densities, and the other patterns on
  curved layers. The fitted laws therefore come from flat layers only and are used
  unchanged on curved ones.
- Lightning at 25 and 40% formed no connected structure, so it has no result.
- Tool clearance was ignored. A 20 degree tilt is not printable on large parts.

## Results on flat layers

At 25% deposited density, percent of solid. "Mean" is the geometric mean of the values in
the layer, across layers and in shear; "weakest" is the lowest of the three.

| Pattern | Stiffness, mean | Stiffness, weakest | Strength, mean | Strength, weakest |
|---|---|---|---|---|
| triangles | 14.7 | 10.1 | 13.6 | 9.0 |
| grid | 11.9 | 5.0 | 13.5 | 8.4 |
| tri-hexagon | 14.4 | 9.9 | 13.0 | 8.9 |
| quartercubic | 12.6 | 10.7 | 12.2 | 11.2 |
| cubic | 11.9 | 10.5 | 11.0 | 9.6 |
| adaptivecubic | 11.8 | 10.3 | 10.6 | 8.9 |
| honeycomb | 12.0 | 5.1 | 10.6 | 4.9 |
| supportcubic | 11.3 | 9.2 | 9.7 | 9.0 |
| tpmsd | 11.6 | 10.2 | 9.2 | 7.5 |
| gyroid | 10.9 | 9.1 | 8.6 | 6.3 |
| tpmsp | 10.2 | 8.3 | 8.1 | 6.6 |
| 3dhoneycomb | 8.2 | 7.1 | 6.2 | 5.5 |
| rectilinear | 5.8 | 2.3 | 5.7 | 4.1 |
| zigzag | 5.8 | 2.3 | 5.7 | 4.1 |
| line | 5.2 | 2.1 | 5.5 | 3.5 |
| crosshatch | 8.3 | 5.9 | 5.4 | 4.7 |

Aligned rectilinear, concentric, Hilbert curve, Archimedean chords and octagram spiral are
left out. Their lines barely connect sideways, so the test block's clamped edges hold them
together and flatter them. All raw values, with directions, are in
[infill-study.csv](infill-study.csv) (fractions of solid, not percent).

## Results on curved layers

Change against the same pattern on flat layers at equal mass, 25% density. The range covers
all six directions.

| Pattern | Waves: stiffness | Waves: strength | Tilt 20: stiffness | Tilt 20: strength |
|---|---|---|---|---|
| gyroid | -1 to +4% | 0 to +13% | -6 to +4% | -1 to +15% |
| cubic | -3 to +1% | -11 to +5% | -14 to +18% | -8 to +23% |
| quartercubic | -10 to +1% | -10 to +2% | -7 to +9% | -3 to +17% |
| triangles | -1 to +2% | 0 to +5% | -2 to +2% | 0 to +11% |
| tri-hexagon | -1 to +3% | 0 to +7% | -2 to +2% | 0 to +11% |
| grid | -1 to +2% | -1 to +7% | -1 to +2% | -7 to +11% |
| honeycomb | -1 to +2% | 0 to +7% | -34 to +69% | -54 to +29% |
| 3dhoneycomb | -7 to +26% | 0 to +21% | -20 to +25% | -14 to +35% |

## Fitted laws

Value relative to solid = c x density^n, with deposited density from 0 to 1. "Fill" is
deposited density divided by the setting.

| Pattern | Fill | E in layer | E across | G across | S in layer | S across | S shear | Largest fit error |
|---|---|---|---|---|---|---|---|---|
| gyroid | 0.98 | 0.687, 1.43 | 0.749, 1.29 | 0.776, 1.32 | 0.410, 1.31 | 0.424, 0.97 | 0.457, 1.13 | 5% |
| cubic | 1.00 | 0.520, 1.12 | 0.507, 1.12 | 0.635, 1.05 | 0.375, 0.98 | 0.355, 0.81 | 0.482, 1.01 | 1% |
| adaptivecubic | 0.86 | 0.498, 1.14 | 0.562, 1.19 | 0.665, 1.10 | 0.365, 1.03 | 0.407, 0.91 | 0.442, 1.02 | 4% |
| supportcubic | 0.40 | 0.636, 1.19 | 0.501, 1.23 | 0.666, 1.18 | 0.444, 1.09 | 0.378, 0.97 | 0.389, 1.00 | 9% |
| grid | 1.01 | 0.510, 1.72 | 0.867, 0.96 | 0.617, 1.08 | 0.270, 0.89 | 0.867, 0.96 | 0.365, 0.81 | 7% |
| line | 1.00 | 1.964, 2.39 | 1.530, 1.96 | 2.058, 3.15 | 0.480, 1.28 | 0.853, 1.88 | 0.580, 1.88 | 23% |
| rectilinear | 1.00 | 1.680, 2.16 | 1.477, 1.96 | 2.038, 3.14 | 0.465, 1.27 | 0.853, 1.92 | 0.825, 2.07 | 29% |
| alignedrectilinear | 1.00 | 0.069, 1.36 | 0.913, 0.96 | 0.115, 1.47 | 1.135, 1.21 | 0.913, 0.96 | 0.394, 1.30 | 8% |
| zigzag | 1.00 | 1.680, 2.16 | 1.477, 1.96 | 2.038, 3.14 | 0.465, 1.27 | 0.853, 1.92 | 0.825, 2.07 | 29% |
| triangles | 1.02 | 0.457, 1.09 | 0.832, 0.93 | 0.585, 1.06 | 0.344, 0.97 | 0.833, 0.93 | 0.383, 0.89 | 6% |
| tri-hexagon | 0.98 | 0.473, 1.11 | 0.842, 0.95 | 0.597, 1.07 | 0.362, 1.01 | 0.842, 0.95 | 0.398, 0.94 | 2% |
| honeycomb | 1.07 | 0.624, 1.76 | 0.970, 0.98 | 0.671, 1.14 | 0.295, 1.22 | 0.970, 0.98 | 0.421, 1.05 | 10% |
| 3dhoneycomb | 1.05 | 0.707, 1.42 | 1.111, 1.94 | 1.165, 1.90 | 0.448, 1.30 | 0.347, 1.22 | 0.506, 1.52 | 11% |
| tpmsd | 0.97 | 0.687, 1.35 | 0.773, 1.21 | 0.797, 1.40 | 0.418, 1.21 | 0.546, 1.07 | 0.535, 1.31 | 7% |
| tpmsp | 0.98 | 0.776, 1.57 | 0.851, 1.60 | 0.776, 1.18 | 0.430, 1.33 | 0.324, 1.01 | 0.546, 1.17 | 7% |
| crosshatch | 1.06 | 0.556, 1.43 | 1.360, 1.67 | 0.630, 1.64 | 0.318, 1.27 | 0.465, 1.26 | 0.240, 1.11 | 17% |
| concentric | 1.01 | 0.116, 1.44 | 0.912, 0.93 | 0.364, 0.93 | 0.408, 1.30 | 0.912, 0.93 | 0.384, 0.95 | 27% |
| hilbertcurve | 0.98 | 0.092, 1.27 | 0.972, 1.00 | 0.191, 0.83 | 0.325, 1.26 | 0.972, 1.00 | 0.210, 0.85 | 9% |
| archimedeanchords | 1.00 | 0.166, 1.26 | 1.004, 1.00 | 0.435, 1.00 | 0.530, 1.44 | 1.004, 1.00 | 0.482, 1.04 | 9% |
| octagramspiral | 1.02 | 0.202, 1.58 | 1.025, 1.02 | 0.449, 1.13 | 0.285, 1.18 | 1.025, 1.02 | 0.447, 1.10 | 26% |
| quartercubic | 1.00 | 0.527, 1.11 | 0.508, 1.12 | 0.636, 0.98 | 0.390, 0.91 | 0.341, 0.78 | 0.466, 0.88 | 1% |

In use, each value is capped at the density itself and brought to 1 at 100%. Changes made by
judgement before use:

- For the five barely connected patterns, relative strength in the layer is set to relative
  stiffness, because the fitted strength mostly reflects the clamped edges. For aligned
  rectilinear the same is done in shear.
- Lightning is zero.
- The fill of adaptive and support cubic depends on the part. The values here are from the
  middle of a block.
- Densities outside 10 to 40% are extrapolated.

## How far to trust the numbers

**Mesh.** Halving the voxels, at 25% density on a 14 mm block:

| Case | In-layer stiffness | Across layers |
|---|---|---|
| gyroid, flat | 9.0 to 7.9% | 12.1 to 11.2% |
| gyroid, wave | 9.1 to 8.0% | 12.3 to 11.6% |
| cubic, flat | 11.1 to 10.5% | 10.8 to 9.9% |
| cubic, tilt 20 | 12.9 to 12.3% | 10.6 to 9.9% |
| grid, flat | 2.5 to 2.1% | 22.7 to 23.1% |
| rectilinear, flat | 6.1 to 3.9% | 10.7 to 8.6% |
| 3D honeycomb, flat | 12.4 to 11.2% | 7.8 to 6.1% |
| 3D honeycomb, wave | 12.5 to 11.1% | 9.5 to 6.6% |

So absolute stiffness is up to about 15% too high for most patterns and up to 35% for those
that touch only at crossings. The effect of waves is steadier: gyroid gains 1 to 3% on
either mesh. For 3D honeycomb the gain across layers falls from 23 to 9%.

**Boundary.** Uniform strain on the surface gives an upper bound. A 28 mm block instead of
14 mm lowers gyroid from 9.0 to 8.1% and cubic from 11.1 to 10.8%. Leaving the sides free
gives 7.8 to 8.1% and 10.6 to 11.0%. Grid pulled between its lines depends most on the
block: 1.8 to 3.1%.

**Differences under about 10% between patterns should be ignored.**

### Against published values

At about 25% density. Sources are in [research.md](research.md), section 3.

| Quantity | Published | Here | Difference |
|---|---|---|---|
| Gyroid, stiffness in layer (simulated) | 6.9% | 8.4% | +21% |
| Gyroid, stiffness in layer (compression test) | 5.7% | 8.4% | +48% |
| Gyroid, stiffness across (simulated) | 9.7% | 11.8% | +21% |
| Cubic, stiffness in layer (simulated) | 11.0% | 10.9% | -1% |
| Cubic, stiffness across (simulated) | 9.8% | 10.5% | +7% |
| Honeycomb, stiffness in layer (simulated) | 4.4% | 6.0% | +39% |
| Honeycomb, stiffness across (simulated) | 21.2% | 26.4% | +24% |
| Triangles, stiffness in layer (theory) | 8.4% | 10.0% | +20% |
| Triangles, stiffness across (theory) | 25.1% | 23.5% | -6% |
| TPMS diamond, stiffness in layer (test) | 6.2% | 9.0% | +44% |
| TPMS primitive, stiffness in layer (test) | 3.5% | 7.4% | +112% |
| Gyroid, strength (simulated, metal) | 8.9% | 6.2% in layer, 10.7% across | -31%, +20% |
| 3D honeycomb, strength (compression test, PA6-CF) | 15% | 6.4% across | -58% |

Simulations agree within about 20 to 40%. Printed samples are clearly softer than this
model. Two disagreements concern ranking and are not resolved:

- [Sherrill and Bishay](https://doi.org/10.3390/polym18233004) measured 3D honeycomb among
  the strongest per mass and grid and triangles among the weakest. This model says the
  reverse. We side with the measurements for recommendations: the optimizer never switches
  to grid, triangles or tri-hexagon. It also avoids honeycomb, because the laws, fitted on
  flat layers, miss its losses on tilted ones; analysis warns about that combination.
- The model may be unfair to 3D honeycomb, whose strength here depends heavily on the
  chosen 2% share.

### Not modelled

- **Bond quality.** Beads that touch are bonded as in the solid library material. Weak
  bonds, gaps and nozzle drag at crossings are missing, and these are what most separates
  one real print from another. Curved layers also vary layer height and tool angle, which
  probably affects bonding.
- Buckling of thin walls, which lowers compressive strength at low density.
- Rounded bead edges, voids, cooling, warping and residual stress.
- Other materials, nozzle sizes and layer heights.

The most useful next step is to print and break samples: gyroid, cubic and triangles, flat
and at a 10 degree tilt, at equal weight.

## Reproduce

```
cargo run --release -p slicenp-core --example infill_study -- --csv out.csv
```

`--quick` takes under a minute, `--checks` runs the mesh and boundary cases, `--all` runs
the full curved matrix (hours). `--reuse docs/infill-study.csv` rebuilds the tables from the
stored results.
