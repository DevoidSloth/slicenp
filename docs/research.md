# Research notes

Status: December 2026. Evidence behind default values, the strength model, Bambu output and the feature list.

How to read the marks:

- No mark: read in the linked source.
- **[snippet]**: seen only in a search-result extract or abstract; the full source was not readable.
- **[secondary]**: from a community, vendor or reverse-engineering source, not from the manufacturer or an experiment.
- **[calc]**: our own arithmetic from linked numbers.
- **[judgement]**: our recommendation, not a published result.

No source code of GPL or AGPL slicers was read for this document.

---

## 1. Non-planar printing on 3-axis machines

### 1.1 How much room is under the toolhead

Two different limits apply. Low surfaces are limited by the nozzle cone. Taller ones are limited by the sock, fan ducts, probe and gantry, so one angle per printer is not enough.

| Machine | Published value | Source |
|---|---|---|
| Bambu A1, stock | Measured clearance 10/10/8/10 degrees by side. Usable: 9 sides and front, 7 back, 5.5 diagonal | [Non-Planar Orca plugin, A1 guide](https://github.com/AnteDfff5/Non-Planar-OrcaSlicer-Plugin) [secondary] |
| Bambu A1, fan, ducts and sock removed | 45/45/38/45 measured, about 44/37/31 usable. Nozzle length 4.76 to 4.8 mm | [same](https://github.com/AnteDfff5/Non-Planar-OrcaSlicer-Plugin) [secondary] |
| Bambu A1 | Nozzle 4.76 mm below sock and ducts; ducts 8 to 24 mm away in X; tip radius 0.3 mm; 35 degree cone; gantry 25 mm | [PancakeSlicer](https://pancake.cooking/blog/how-non-planar-slicing-works/) [secondary] |
| Prusa MK3S, MINI | Probe only about 1.5 mm above the tip | [PancakeSlicer printers](https://pancake.cooking/printers/) [secondary] |
| Prusa MINI | About 20 degrees for small parts; larger parts hit the probe | [CNC Kitchen, conical slicing](https://www.cnckitchen.com/blog/conical-slicing-a-different-angle-of-3d-printing) |
| Prusa MK3S+ | About 5 mm of exposed standard E3D nozzle; 10 mm with a custom nozzle, parts up to 45 degrees | [Bengtsson et al., DESIGN 2024](https://doi.org/10.1017/pds.2024.175) |
| Ultimaker 2 | 8 degrees for 50 mm height (whole head), or 45 degrees for 7.5 mm (nozzle only) | [Ahlers et al. 2019](https://tams.informatik.uni-hamburg.de/publications/2019/case_ahlers_2019.pdf) |
| Bambu H2D, H2D Pro, H2C, X2D | "Very limited" | [PancakeSlicer printers](https://pancake.cooking/printers/) [secondary] |
| Voron, one Stealthburner-type mod | 2.37 mm tip to duct | [Voron mods](https://mods.vorondesign.com/detail/ly4CVpexSOO7wDPLCeSqPA) [secondary], a mod, not the stock part |
| Rotated Volcano block | About 30 degree ceiling | [CNC Kitchen, bending G-code](https://www.cnckitchen.com/blog/non-planar-3d-printing-by-bending-g-code) |

**Not found:** measured clearances for X1, P1, H2S, MK4, XL, K1 and a stock Stealthburner. PancakeSlicer lists several of these as working but publishes no numbers. We also did not verify E3D V6 and Volcano drawings. Presets for these printers must be labelled as estimates.

### 1.2 What people do on Bambu machines

- The [A1 guide](https://github.com/AnteDfff5/Non-Planar-OrcaSlicer-Plugin) removes the fan, ducts and sock, warns above 25 degrees and reports 0.18 mm of tip rub at 20 degrees [secondary].
- A [Bambu forum tool](https://forum.bambulab.com/t/non-planar-printing/93890) writes non-planar `.gcode.3mf` files; its author reports tests on A1, A1 mini, X2D and A2L [secondary].
- Orca offers [Z contouring](https://www.orcaslicer.com/wiki/print_settings/quality/quality_settings_z_contouring), which varies Z within a layer to reduce stair steps. It is a surface feature, not curved layers through the part.

### 1.3 Angle, flow, speed and tip

- [CurviSlicer](https://cims.nyu.edu/gcl/papers/2019-CurviSlicer.pdf) used 30 degrees at most for all prints. Local thickness stayed between 0.1 and 0.75 of the nozzle diameter. Flow followed local thickness and speed was adjusted for constant extrusion rate. Prints took about twice as long on an Ultimaker 2, but not on an A8.
- [Atarihuana et al. 2024](https://doi.org/10.3390/pr12122811): inclined layers were good at 20 degrees and showed defects at 30. They advise not exceeding 30.
- [Ahlers' thesis](https://tams.informatik.uni-hamburg.de/publications/2018/MSc_Daniel_Ahlers.pdf): 5 to 40 degree ramps all printed. Non-planar was smoother below about 20 degrees, planar smoother above. The Z axis limited speed. Flow was scaled by the cosine of the slope.
- [Bengtsson et al.](https://doi.org/10.1017/pds.2024.175): reducing the nozzle's flat from 1.0 to 0.6 mm was the largest factor for surface defects. Fill angle was second. Layer height was not significant.
- [arXiv 2406.03966](https://arxiv.org/abs/2406.03966): paths up and down the slope avoid stair steps, but steep ones gouge.
- [Wüthrich et al. 2021 (RotBot)](https://doi.org/10.3390/app11188760): a 4-axis printer with a 45 degree nozzle prints overhangs up to 100 degrees without support. Back-transformed layers shrink from 0.28 to 0.2 mm, so flow must be corrected. The 100 degree figure does not transfer to a vertical nozzle.
- [S3-Slicer](https://mewangcl.github.io/pubs/SIGAsia22S3Slicer.pdf): robot arm, layer thickness held between 0.4 and 1.0 nozzle diameters.

A flat tip of radius r on a slope of angle a digs in by r tan(a). For r = 0.5 mm this is 0.18 mm at 20 degrees and 0.29 mm at 30 degrees [calc], consistent with the A1 report.

### 1.4 Recommendation

| Setting | Now | Recommended | Basis |
|---|---|---|---|
| `np_max_angle` | 30 | **20** default, 30 for advanced users | Good at 20, defects at 30 |
| `np_speed` | 80 mm/s | **50 mm/s** | [judgement]: Z axis and cooling limits; no controlled speed study found |
| Local layer thickness | not checked | clamp to 0.1 to 0.75 of nozzle diameter | CurviSlicer |
| Flow | on | E = XY length x XY spacing x vertical thickness | Same volume as Ahlers' cosine rule; do not also apply the cosine |
| `np_tip_compensation` | 0% | keep **0%** and optional; 50% is a reasonable trial value | [judgement]. See patent US 10899071 in section 6 |
| Tip flat radius | 0.5 mm | keep 0.5 mm; let users enter it | Published range 0.3 to 0.5 mm |
| A1 clearance | generic | 4.76 mm nozzle, 9/7/5.5 degree head limit stock | A1 guide |
| MK3S, MINI clearance | generic | 1.5 mm probe height | PancakeSlicer |
| H2D family, unmeasured printers | generic | planar by default; if enabled, 15 degrees and a "not measured" warning | [judgement] |

Also provide a measuring guide: hold a straight edge from the tip to the first obstacle on each side and enter height and distance. A ring of printed cones at rising angles can confirm it.

---

## 2. Strength

### 2.1 Strength across layers compared with in-plane

Bambu data sheets, 100% infill specimens, tensile strength in MPa. Drying and annealing make these better than a normal print.

| Material | XY | Z | Z/XY [calc] |
|---|---|---|---|
| [PLA Basic](https://cdn.shopify.com/s/files/1/0380/5149/files/Bambu_PLA_Basic_Technical_Data_Sheet.pdf) | 39 | 35 | 0.90 |
| [PLA Tough](https://cdn.shopify.com/s/files/1/0380/5149/files/Bambu_PLA_Tough_Technical_Data_Sheet.pdf) | 44 | 39 | 0.89 |
| [PLA Matte](https://cdn.shopify.com/s/files/1/0380/5149/files/Bambu_PLA_Matte_Technical_Data_Sheet.pdf) | 32 | 25 | 0.78 |
| [PLA Silk](https://cdn.shopify.com/s/files/1/0645/5876/0155/files/Bambu_PLA_Silk_Technical_Data_Sheet.pdf) | 35 | 18 | 0.51 |
| [PLA-CF](https://cdn.shopify.com/s/files/1/0380/5149/files/Bambu_PLA-CF_Technical_Data_Sheet.pdf) | 38 | 26 | 0.68 |
| [PETG Basic](https://cdn.shopify.com/s/files/1/0380/5149/files/Bambu_PETG_Basic_Technical_Data_Sheet.pdf) | 48 | 39 | 0.81 |
| [PETG HF](https://cdn.shopify.com/s/files/1/0584/7236/6216/files/Bambu_PETG_HF_Technical_Data_Sheet.pdf) | 34 | 23 | 0.68 |
| [PETG-CF](https://cdn.shopify.com/s/files/1/0380/5149/files/Bambu_PETG-CF_Technical_Data_Sheet.pdf) | 59 | 38 | 0.64 |
| [ABS](https://cdn.shopify.com/s/files/1/0584/7236/6216/files/Bambu_ABS_Technical_Data_Sheet.pdf) | 41 | 32 | 0.78 |
| [ABS-GF](https://cdn.shopify.com/s/files/1/0584/7236/6216/files/Bambu_ABS-GF_Technical_Data_Sheet.pdf) | 36 | 29 | 0.81 |
| ASA, [copy A](https://cdn.shopify.com/s/files/1/0645/5876/0155/files/Bambu_ASA_Technical_Data_Sheet.pdf) / [copy B](https://cdn.shopify.com/s/files/1/0584/7236/6216/files/Bambu_ASA_Technical_Data_Sheet.pdf) | 37 / 52 | 31 / 35 | 0.84 / 0.67 |
| PC, [copy A](https://cdn.shopify.com/s/files/1/0645/5876/0155/files/Bambu_PC_Technical_Data_Sheet.pdf) / [copy B](https://cdn.shopify.com/s/files/1/0584/7236/6216/files/Bambu_PC_Technical_Data_Sheet.pdf) | 55 / 62 | 34 / 56 | 0.62 / 0.90 |
| [PC-FR](https://cdn.shopify.com/s/files/1/0380/5149/files/Bambu_PC_FR_Technical_Data_Sheet.pdf) | 60 | 21 | 0.35 |
| [PET-CF](https://cdn.shopify.com/s/files/1/0645/5876/0155/files/Bambu_PET-CF_Technical_Data_Sheet.pdf) | 74 | 35 | 0.47 |
| [PA6-CF](https://cdn.shopify.com/s/files/1/0584/7236/6216/files/Bambu_PA6-CF_Technical_Data_Sheet.pdf) | 102 | 48 | 0.47 |
| [PA6-GF](https://cdn.shopify.com/s/files/1/0574/3116/2995/files/Bambu_PA6-GF_Technical_Data_Sheet.pdf) | 75 | 27 | 0.36 |
| [PAHT-CF](https://cdn.shopify.com/s/files/1/0380/5149/files/Bambu_PAHT-CF_Technical_Data_Sheet.pdf) | 88 | 64 | 0.73 |
| [PPS-CF](https://cdn.shopify.com/s/files/1/0584/7236/6216/files/Bambu_PPS-CF_Technical_Data_Sheet.pdf) | 87 | 24 | 0.28 |

Two data sheets for the same product disagree by up to 40% (ASA in-plane), so material values need an uncertainty shown to the user.

Independent tests are lower:

| Material | Result | Source |
|---|---|---|
| PETG | 31.3 to 15.3 MPa (ratio 0.49) | [Polymers 2027 review](https://www.mdpi.com/2073-4360/19/1/35) |
| ABS | 24.4 to 13.4 MPa (0.55) | same |
| PLA | 37 to 77% weaker upright | same |
| PEI 9085 | 72.7 to 83.5 in-plane, 27.3 MPa upright (about 0.35) | same |
| PLA / PETG / ASA hooks | 55% / 46% / 29% retained | [CNC Kitchen](https://www.cnckitchen.com/blog/comparing-pla-petg-amp-asa-feat-prusament) |

### 2.2 Tilted and curved layers

- [Li et al. 2024](https://opus.lib.uts.edu.au/bitstream/10453/186075/2/1-s2.0-S026382312400243X-main.pdf), solid PLA, 0.8 mm width, 0.2 mm layers: strength fell from 49.5 MPa with load in the layers to 29.4 MPa at 75 degrees. A 0.05 mm overlap between beads added 8 to 9% on average.
- [S3-Slicer](https://mewangcl.github.io/pubs/SIGAsia22S3Slicer.pdf): curved layers raised one model's breaking force by 25.3%. This used a multi-axis robot and one geometry.
- A study limited to 30 degrees reports about +24% in Z and +11% in an XY-inclined direction ([ScienceDirect](https://www.sciencedirect.com/science/article/pii/S1755581725001762)) [snippet].
- Counter-evidence: planar domes were 16 to 24% **stiffer** than curved-layer domes in compression ([2025 dome study](https://doi.org/10.1007/s40964-025-01329-5)). Another PLA study found non-planar parts stiffer but failing earlier ([2026](https://doi.org/10.1007/s40964-026-01598-8)).

For pure tension along Z, a Tsai-Hill estimate with in-plane 50, Z 27.5 and shear 27 MPa gives +4% at 15 degrees, +8% at 20 and +18% at 30 [calc]. **A uniform tilt within a safe 3-axis angle is a small gain.** Re-orienting the part is usually worth much more.

### 2.3 Wavy and interlocking layers

- [ZigZagZ, Allum et al.](http://fullcontrolgcode.com/wp-content/uploads/2021/07/ZigZagZ-Improving-mechanical-performance-in-extrusion-additive-manufacturing-by-nonplanar-toolpaths.pdf), single-bead PLA walls, 0.4 mm nozzle, 0.2 mm layers, 25 mm/s: planar about 30 MPa. Zigzag gave 24.4 MPa at the smallest setting, then 39.8 and 47.5 MPa (up to +62%). So a small wave can be **weaker** than planar. The best case had walls about 0.78 mm wide.
- [Active-Z](https://utw10945.utweb.utexas.edu/sites/default/files/2017/Manuscripts/ActiveZPrintingANewApproachtoIncreasing3.pdf): ABS flexural strength ranged from 16.7 to 48.7 MPa across settings; air gap mattered strongly. It gives no clean planar comparison.
- [Z-pinning, Duty et al.](https://www.osti.gov/servlets/purl/1808415): more than 3.5 times the Z strength of an unpinned grid.
- An open-source script adds sine waves to infill and walls, but [reports no strength data](https://hackaday.com/2025/04/23/improved-and-open-source-non-planar-infill-for-fdm/).

We found **no published strength test of wavy sparse infill inside a normal walled part.** Our own simulation or prints must be presented as our own.

### 2.4 Brick layers

- [CNC Kitchen](https://www.cnckitchen.com/blog/brick-layers-make-3d-prints-stronger): PLA +14% and PETG +10% at 0.25 mm layers, four walls, no infill. Not significant at 0.2 or 0.3 mm.
- [UW-Stout thesis 2025](https://minds.wisc.edu/handle/1793/95939): offset variants in vertical ABS lost up to 12.3 MPa, about half.
- [IRMES 2025](https://doi.ub.kg.ac.rs/?p=98241): improved PLA on an X1C, more so with 5 to 10% extra flow (abstract page only; no percentages).

The evidence is mixed. The gain seems to depend on extra flow filling the voids.

### 2.5 Process settings

| Setting | Effect | Source |
|---|---|---|
| Width | Layer adhesion peaks near 150% of nozzle size. Hooks held 20 kg (2 walls at 100%), 33 (4 at 100%), 37 (3 at 133%), 39 (2 at 200%) | [CNC Kitchen](https://cnckitchen.com/blog/the-effect-of-extrusion-width-on-strength-and-quality-of-3d-prints) |
| Walls | 3 to 11: +57% (ABS, 50% infill). 1 to 3: +51% (PLA, 60%) | [review](https://www.mdpi.com/2073-4360/19/1/35) |
| Infill density | 30 to 90%: +34% (ABS). 40 to 100%: +60% (PLA) | same |
| Fan | Full to off: about +10 to 12% upright PLA, in bending | same |
| Time per layer | 21 to 105 s: 25.5 to 21 MPa | same |
| Layer height | 0.06 to 0.24 mm: upright 28.8 to 46.6 MPa | same |
| Temperature, ABS | Upright optimum 231 C in a 220 to 260 C range; all walls and no infill was best | [Foppiano et al.](https://www.torontomu.ca/content/dam/frames/publications/Foppiano_Saluja_Fayazbakhsh_2021.pdf) |
| Temperature, PLA | Vertical flexural optimum at 227 C and 100% flow; 50 to 70 mm/s made no significant difference | [Kechagias 2025](https://doi.org/10.1007/s00170-025-15124-7) |
| Shells on flat bars | 15% gyroid went from 2.48 to 28.08 MPa with five top and bottom layers. Side walls mattered least | [Sherrill and Bishay 2026](https://doi.org/10.3390/polym18233004) |

"Walls beat infill" therefore depends on the load. Material belongs far from the neutral axis: side walls for upright parts, top and bottom shells for flat ones.

### 2.6 Recommendation

Strength preset [judgement, from the table above]:

- Width 150% of nozzle; layer 0.2 to 0.24 mm for a 0.4 mm nozzle.
- 4 walls, 5 top and 5 bottom layers; add walls before raising infill above about 25%.
- PLA +10 C, near 225 C. ABS near 230 C, not simply the maximum.
- Fan capped at 30 to 50% for PLA and PETG except on overhangs, bridges and short layers. No fan for ABS, ASA, PC and PA where geometry allows.
- Bead overlap of about 0.05 mm, stated as a spacing change and not stacked on extra flow.
- `brick_layers` **off**. If enabled, suggest +5% flow and call it experimental.
- Wave mode: require line width of at least 150% and warn at small amplitudes.

Strength model Z/XY values for ordinary, un-annealed prints: PLA, PETG, ABS and ASA **0.55**; PC-FR 0.35; PA6-GF 0.36; PEI 9085 0.35; PPS-CF 0.28; PET-CF and PA6-CF 0.47. Our current PET-CF (0.49) and PA6-CF (0.44) are fine. Our PPS-CF (0.34), PA6-GF (0.50), PC-FR (0.60) and PEI 9085 (0.58) are optimistic.

### 2.7 Strength along and across lines

[Jiang and Smith 2016](https://utw10945.utweb.utexas.edu/sites/default/files/2016/071-Jiang.pdf) pulled solid coupons with
lines at different angles to the load. Tensile strength in MPa, with the 90 degree value as a share of 0 degrees [calc]:

| Material | 0 | +45/-45 | 45 | 90 | 90/0 strength | 90/0 stiffness |
|---|---|---|---|---|---|---|
| PLA | 60.0 | 52.2 | 49.6 | 45.5 | 0.76 | 0.90 |
| ABS | 38.2 | 34.7 | 34.8 | 32.4 | 0.85 | 0.90 |
| PETG | 46.1 | 41.3 | 41.9 | 41.4 | 0.90 | 0.92 |
| CF-PLA | 68.4 | 54.6 | 50.7 | 43.7 | 0.64 | 0.50 |
| CF-ABS | 50.9 | 29.2 | 30.1 | 27.3 | 0.54 | 0.42 |
| CF-PETG | 68.3 | 50.9 | 45.2 | 42.6 | 0.62 | 0.38 |

These ratios are the defaults of `mech_line_strength` and `mech_line_stiffness`. Other materials take the mean of the filled
or unfilled group, which is a guess.

**The bond between lines varies a lot.** [Another PETG study](https://www.mdpi.com/2076-3417/16/19/9401) found only about 30%
of the strength at 90 degrees. With such a bond, turning the lines matters far more than we predict, and so does getting it wrong.

[Schiele et al. 2026](https://doi.org/10.1016/j.mtcomm.2026.114621) broke PLA plates with a hole: 1312 N with 0/90 lines,
1351 N with +45/-45, 1530 N with all lines along the load and 1681 N with lines following the stress. Our model gives 1.17
times the 0/90 strength for lines along the load (measured 1.17) and 1.20 for lines around the hole (measured 1.28). It is
wrong about +45/-45: 0.94 instead of 1.03. Its absolute forces are about half the measured ones.

---

## 3. Infill

### 3.1 Findings

- [Alymani et al. 2026](https://doi.org/10.3390/app162211482) homogenised real slicer toolpaths. A single density law missed cubic by 2.9 times and honeycomb by 2.1 times. A full tensor kept beam stiffness within about 5%. **Use a tensor per pattern.** The study is numerical only.
- In the same study, a complete beam with walls was only about 5% softer with gyroid than cubic at equal mass. Leaving out solid layers halved stiffness. Shells matter more than the pattern.
- The same setting gives different real densities. At "15%" honeycomb was 18.9% dense, cubic and gyroid 14.0%. Compare patterns by mass, not by setting.
- Skipping G2/G3 arcs when reading G-code overstated the gyroid moment by 7 to 24%.
- [Sherrill and Bishay](https://doi.org/10.3390/polym18233004), 16 patterns in in-plane tension: 3D honeycomb, support cubic and adaptive cubic had the best strength per mass at 20 to 80%. Octagram spiral, grid and triangles were lowest. Values are in figures only.
- [Lambiase et al. 2026](https://doi.org/10.1007/s00170-026-18397-8), PA6-CF compression: cross hatch lost 68% when loaded sideways; gyroid stayed near isotropic (index 1.0 to 1.9).
- [Bean et al. 2022](https://doi.org/10.3390/app12042180): gyroid is nearly isotropic, checked against compression tests.
- Lightning only holds up top surfaces ([UltiMaker](https://support.ultimaker.com/articles/Knowledge/1667411002588)) [snippet]. No structural data found.

### 3.2 Coefficients for the homogenised model

Relative modulus = C x density^n, with density as the real volume fraction (0 to 1).

| Pattern | In-plane E: C, n | Build-direction E: C, n | Shear Gxy: C, n | Basis |
|---|---|---|---|---|
| Gyroid | 0.56, 1.49 | 0.53, 1.21 | 0.22, 1.72 | Fit [calc] to two densities (14 to 23%) in [Alymani](https://doi.org/10.3390/app162211482), solid E = 3.0 GPa |
| Cubic | 0.52, 1.12 | 0.51, 1.19 | 0.20, 1.11 | same (14 to 23%) |
| Honeycomb | 1.89, 2.84 | 0.76, 0.96 | 1.02, 3.23 | same (19 to 30%) |
| Honeycomb, theory | 1.5, 3 | 1, 1 | 0.375, 3 | [Arabnejad and Pasini 2013](https://mdog.mcgill.ca/paper%20pdf%20to%20upload/Homogeneization%20methods%20comparison.pdf), Table 2 (note 1) |
| Triangles, tri-hexagon | 0.333, 1 | 1, 1 | 0.125, 1 | same, theory (note 1) |
| Grid, along its lines | 0.5, 1 | 1, 1 | 0.0625, 3 | same, theory (note 1). Very soft along the diagonal |
| TPMS diamond | 0.918, 1.91 | use the same | not found | [PLA compression, in-plane only](https://www.mdpi.com/2313-7673/11/11/774), density 0.22 to 0.56 |
| TPMS primitive | 0.609, 2.04 | use the same | not found | same |
| Gyroid, cross-check | 0.651, 1.74 | not tested | not found | same |
| Quarter, adaptive and support cubic | use cubic with local density | use cubic | use cubic | [judgement] |
| Rectilinear, cross hatch, line | half of grid | 0.4, 1 | near 0 | [judgement]; layers touch only at crossings |
| 3D honeycomb | use gyroid | use gyroid | use gyroid | [judgement]; no modulus found |
| Concentric, Hilbert, Archimedean, octagram | not found | not found | not found | Show "not modelled" |
| Lightning | 0 | 0 | 0 | Treat as non-structural |

Note 1: the table text was partly garbled by PDF extraction. We matched the terms to the standard formulas; check the printed table before relying on shear values. Theory rows assume perfect, unbroken walls. The build-direction value of 1 is the standard result for straight vertical walls.

Alternative gyroid fits: `E = D - (1 - D)^0.77 x D^1.2` over the full range ([Bean](https://doi.org/10.3390/app12042180)), and 0.695, 1.50 for metal ([Eng. Proc. 2024](https://doi.org/10.3390/engproc2024065007)). At 20% density the four gyroid laws give 0.040 to 0.078 [calc]. That factor of two is the honest uncertainty.

Strength, relative yield = C x density^n:

| Pattern | C, n | Basis |
|---|---|---|
| Gyroid | 0.691, 1.46 | [numerical, metal](https://doi.org/10.3390/engproc2024065007) |
| Gyroid | 5.32, 2.72 | [PA6-CF compression](https://doi.org/10.1007/s00170-026-18397-8), 10 to 30% |
| 3D honeycomb | 8.80, 3.03 | same |
| Cross hatch, along build direction | 0.42, 1.0 | same |

The two gyroid laws agree at 20% (0.066 and 0.067) but differ by more than two times at 10% [calc]. The higher exponent includes wall buckling, so use the lower of the two in compression.

### 3.3 Recommendation

- Implement six constants per pattern, multiplied by the printed material's own XY and Z values.
- Cap every result at the density itself, since 1.89 x density^2.84 is not valid for dense infill.
- Mark results outside the fitted density range as extrapolated.
- Default **gyroid at 15%** for unknown loads. Prefer **cubic at 20 to 25%** in the strength preset. Suggest honeycomb only for loads along the build direction.
- Curved-layer infill has no published ranking. Gyroid and cubic are sensible first candidates because they do not depend on one direction [judgement].

---

## 4. Bambu output

Bambu publishes no full specification. The Bambu wiki pages refused automated reading, so **no wiki page was read**. Items below rest on Bambu's blog and community work.

### 4.1 `.gcode.3mf`

From the [bambox format notes](https://github.com/estampo/bambox/blob/HEAD/docs/gcode-3mf-format.md) [secondary], hardware-tested by its author on a **P1S only**:

- ZIP with `[Content_Types].xml`, `_rels/.rels`, `3D/3dmodel.model` (may be empty), `Metadata/plate_1.gcode`, `plate_1.gcode.md5`, `plate_1.json`, `model_settings.config` and its `.rels`, `slice_info.config`, `project_settings.config`.
- The MD5 is uppercase hex and must match.
- `slice_info.config` needs a non-empty client version. Filament entries carry `id`, `tray_info_idx`, `type`, `color`, `used_m`, `used_g`.
- `project_settings.config` has about 550 keys. Filament arrays must be padded to the slot count (5 on a P1S), or Bambu Connect rejects the file without a message.
- `plate_1.json`: `textured_plate` was accepted, `cool_plate` rejected.
- Preview PNGs are optional but their references are not. Some other write-ups call thumbnails required; include them.
- Model ID for P1S is `C12`.

### 4.2 G-code comments and commands

| Item | Use | Source |
|---|---|---|
| `; HEADER_BLOCK_START` / `END` | Metadata block; bambox treats its absence as an error | [bambox](https://github.com/estampo/bambox/blob/HEAD/docs/gcode-3mf-format.md) [secondary] |
| `; CHANGE_LAYER`, `; Z_HEIGHT:`, `; FEATURE:`, `; LINE_WIDTH:` | Bambu Studio preview | [3dSynth](https://app.3dsynth.app/docs/export.html) [secondary] |
| `M73 P R` / `M73 L` | Progress / layer; `L` is undocumented | [42prints](https://www.42prints.com/blog/reading-gcode-bambu-orca), [P1S profile](https://github.com/adripo/bambulab-p1-machine-profile/blob/main/Bambu_Lab_P1S_layer_change.gcode) [snippet] |
| `M991 S0 P<layer>` | Layer-change notice | [OpenBambuAPI](https://github.com/Doridian/OpenBambuAPI/blob/main/gcode.md) [secondary] |
| `M620 S<n>A` ... `M621 S<n>A` | AMS block; skipped if AMS is off | same |
| `M622 J1` ... `M623` | Runs only if a firmware flag is set | same |
| `M106 P1/P2/P3` | Part, auxiliary and chamber fan | same |

Not verified: the exact contents of the config, thumbnail and executable blocks, and whether firmware (rather than Studio) reads the feature comments. The 42prints page describes M622 to M624 differently from two other sources; we do not rely on it for those.

### 4.3 AMS change sequence

For X1, P1 and A1 ([OpenBambuAPI](https://github.com/Doridian/OpenBambuAPI/blob/main/gcode.md), [forum example for P1S](https://forum.bambulab.com/t/bambu-x1-and-p1-minimal-toolchange-g-code/46511)) [secondary]:

1. Retract, fan off, `M620 S<n>A`.
2. Lift, move to the cut and purge area.
3. `M620.1 E F.. T..` for the old filament, `T<n>`, `M620.1 E F.. T..` for the new one.
4. Flush, retract, wipe.
5. `M621 S<n>A`, restore fan and acceleration, return and prime.

`n` is zero-based. `T255` unloads at the end. `M620.1` speed must not fall below 1 mm/min, a known packaging error in bambox. H2-series machines use a [different sequence](https://georgebashi.github.io/bambu-gcode-atlas/ams/) (`M620.10`, `M620.11`, `M628`, `M1020`).

### 4.4 Pause

- `M400 U1` pauses until the user resumes. The [parking position is fixed in firmware](https://forum.bambulab.com/t/how-to-change-the-default-pause-settings/147603) [secondary].
- One user reports that the [nozzle heater turns off and the bed stays on](https://forum.bambulab.com/t/more-user-friendly-pause/5542) [secondary]. No timeout was found.
- Other forum reports mention blobs on resume, and on one A1 firmware a rising park height after repeated pauses [snippet].

After `M400 U1`, always reset temperature and wait, purge, wipe, then restore Z, fan and extruder mode.

### 4.5 Authorization and third-party printing

- [Bambu's blog](https://blog.bambulab.com/updates-and-third-party-integration-with-bambu-connect/): standard LAN mode includes authorization. Developer Mode leaves MQTT, live stream and FTP open, must be enabled on the printer, and has no support. Bambu Connect in LAN mode needs neither internet nor an account.
- Developer Mode starts at firmware X1 01.08.03, P1 01.08.02, A1 01.05.00, H2D 01.01.00.01, and is on P2 from launch. It needs LAN-only mode, so Bambu Handy stops working ([SimplyPrint](https://help.simplyprint.io/en/article/bambu-lab-lan-only-mode-and-developer-mode-how-to-enable-xa0hch/)) [secondary].
- Starting prints, motion, temperature, fan and AMS control need authorization; reading status does not ([rackrew](https://rackrew.com/handbook/bambu-lan-only-developer-mode)) [secondary].
- Bambu Connect opens a file through `bambu-connect://import-file?path=<encoded>&name=<encoded>&version=1.0.0` ([bambox](https://github.com/estampo/bambox/blob/HEAD/docs/gcode-3mf-format.md)) [secondary]. The user still confirms and picks the printer. No Linux version was reported [snippet].

### 4.6 Recommendation

1. Default: write `.gcode.3mf` and offer "Open in Bambu Connect" on Windows and macOS.
2. Always offer plain export for SD card or USB.
3. Direct LAN sending only when the user has enabled Developer Mode; explain the lost cloud features.
4. Identify the client honestly as SliceNP. Do not imitate Bambu Studio's credentials or signing.
5. Test packages on each printer family. Only the P1S layout has reported hardware evidence.
6. Replace the `M0` pause with `M400 U1` for Bambu machines.

---

## 5. Feature gaps

**No usage survey was found.** Comparison articles are reviewer opinion. The order below is our judgement, based on what the [Orca wiki](https://www.orcaslicer.com/wiki/), [Orca feature list](https://github.com/OrcaSlicer/OrcaSlicer), [PrusaSlicer 2.9 notes](https://github.com/prusa3d/PrusaSlicer/releases/tag/version_2.9.0) and [one 2026 comparison](https://nozzledown.com/orcaslicer-vs-bambu-studio-vs-prusaslicer-which-slicer-should-you-use-in-2026/) present first.

"Missing" means not found by searching `crates/core/src` at commit 841d150. Parallel work may already cover some items.

| Rank | Feature | State | Priority |
|---|---|---|---|
| 1 | Support painting (enforce, block) | missing | must |
| 2 | Per-object settings and modifier volumes | missing | must |
| 3 | Calibration prints: temperature, flow, pressure advance, max flow, retraction | missing | must |
| 4 | Send to printer: Bambu Connect, Klipper, OctoPrint, PrusaLink | missing | must |
| 5 | Height-range settings | missing | must |
| 6 | Flush volume per colour pair | only a multiplier | must |
| 7 | Seam painting | missing | must |
| 8 | Bridge controls: thick bridges, bridge density | flow only | must |
| 9 | Print by object with clearance checks | missing | should |
| 10 | Arc fitting (G2/G3) | missing | should; not on curved layers |
| 11 | Preview thumbnails in output | not a setting | must for Bambu |
| 12 | Exclude or skip objects | missing | should |
| 13 | Cut tool with connectors | missing | should |
| 14 | Extra walls on overhangs, printable overhangs | missing | should |
| 15 | Organic tree supports | tree only | should |
| 16 | Precise outer wall, polyholes | missing | should |
| 17 | STEP import | missing | should |
| 18 | Multiple plates | missing | should |
| 19 | Ooze prevention, standby temperature | missing | should; must for multi-nozzle printers |
| 20 | Interlocking between materials | missing | should |
| 21 | Brim ears | missing | should |
| 22 | Post-processing scripts, file name template | missing | should; scripts need a trust prompt |
| 23 | Timelapse, draft shield | missing | could |
| 24 | Fuzzy skin painting | on/off only | could |
| 25 | Text, emboss, mesh boolean, in-app CAD | missing | could |
| 26 | Belt and IDEX modes | missing | could |

Recommendation: build one "region" system (painted faces, volumes, height ranges) that overrides any setting. It delivers ranks 1, 2, 5, 7 and 24 together, and lets users limit curved layers to part of a model.

---

## 6. Patents

Factual notes only, not legal advice. Status and dates are as listed by Google Patents, which states they are assumptions. Claims are summarised, not quoted. Only US documents were checked.

| Document | Owner | Listed status | Independent claims, in short |
|---|---|---|---|
| [US 12709067 B2](https://patents.google.com/patent/US12709067B2/en), Infill structure with increased Z-strength | Ultimaker | Active, granted 2026-08-18, listed to 2042-11 | Three infill layers: parallel traces with gaps; traces offset over those gaps and touching at least one other trace in their layer; offset traces with gaps again. Covers creating instructions and printing |
| [US 10926529 B2](https://patents.google.com/patent/US10926529B2/en), Internal wave sparse structure | Stratasys, University of Michigan | Active, listed to 2037-05 | Sinusoidal infill between two boundary walls, uninterrupted path, with a property such as amplitude, width or frequency varied by region. The wave described is within the layer |
| [US 11331848 B2](https://patents.google.com/patent/US11331848B2/en), 3D printing bead configuration | Addman | Active, listed to 2040-06 | Layers with one end bead about half width, alternating sides between layers |
| [US 11813789 B2](https://patents.google.com/patent/US11813789B2/en), division | Addman | Active, listed to 2040-06 | Beads of reduced height between layers, by halving flow, doubling feed rate, or alternating two heights |
| [US 20240217167 A1](https://patents.google.com/patent/US20240217167A1/en), division | Addman | Listed pending; notice of allowance dated 2026-11-20 | Object with stepped-height first layer, equal middle layers and a reversed last layer |
| [US 20240383194 A1](https://patents.google.com/patent/US20240383194A1/en), Interlocking infill | Addman | Pending | Walls of alternating width with infill placed into the gaps |
| [US 10899071 B2](https://patents.google.com/patent/US10899071B2/en), Improved 3D printing | Autodesk | Active, listed to 2035-10 | Correcting nozzle height by surface slope, with different factors uphill and downhill, to even out deposited thickness |
| [US 11566349 B2](https://patents.google.com/patent/US11566349B2/en), High strength structures | US Army | Active, listed to 2036-09 | Two polymers, with annealing between their flow temperatures |
| [US 5653925 A](https://patents.google.com/patent/US5653925A/en), Controlled porosity modeling | Stratasys | Expired (2015) | Controlled porosity by dispensing rate. Its description includes parallel beads offset by half a diameter between layers |

SliceNP features that touch the same subjects:

| Feature | Related document |
|---|---|
| `np_tip_compensation` | US 10899071 |
| `brick_layers` | US 11331848, 11813789, 20240217167; also US 5653925 (expired) |
| `alternate_extra_wall` with infill | US 20240383194 (pending) |
| Offset infill over gaps | US 12709067 |
| Wave infill varied by region | US 10926529 |

Recommendation: keep these five features separately removable at build time and off by default where practical, so the owner can decide after proper legal review. We did not search for other patents exhaustively, check non-US family members, or compare our code with any claim.

---

## 7. Open items

- Measure toolhead clearance on X1, P1, H2S, MK4, XL, K1 and a stock Stealthburner.
- Confirm Bambu wiki statements by hand in a browser.
- Validate `.gcode.3mf` on A1, X1 and H2 hardware.
- Test wavy infill inside walled parts; no published data exists.
- Not readable: an ETS impact study reporting up to +50% for vertical non-planar samples [snippet, unverified].
