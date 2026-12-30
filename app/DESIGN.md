# Interface design

SliceNP is a dense desktop tool for people who own a 3D printer. Its one unusual idea is that layers can
curve. The interface exists to make that curvature visible and controllable, and is quiet everywhere else.

## Tokens

| Name | Dark | Light | Used for |
|---|---|---|---|
| Chamber | `#3a4348` | `#d9dfe1` | The viewport: a lit build chamber, always the brightest or calmest plane on screen |
| Casting | `#252b2f` | `#f4f6f6` | Panels and bars, like the machine's painted frame |
| Graphite | `#e8ecee` | `#1d2428` | Text, icons, focus rings, selected controls |
| Brass | `#d9a83c` | `#d9a83c` | The nozzle. Only what prints next: the Slice button and the current layer |
| PEI | `#5b5240` | `#c9b98f` | The build plate itself |
| Heat | `#f0716b` | `#c23a36` | Collisions, failure and out-of-bounds. Warnings use rust, `#ee9358` / `#a9501a` |

Filament colors come from the user's spools and are the most saturated thing on screen. Data uses viridis
(magnitude) and a validated eight-hue order (sweep lines).

## Type

One family, Archivo Variable (SIL Open Font License 1.1, bundled, no network). Its width axis does the work a
second typeface usually does:

- Panel text and values: 12.5 px, width 92, tabular figures. Numbers align in columns without a monospace face.
- Section names: 13 px, weight 640, width 100.
- Results that matter (print time, safety factor): 24 px, weight 560, width 82.

Sentence case throughout. Text is left aligned; values are right aligned against their unit.

## Layout

The machine order, left to right: what goes in, the plate, what is on it, and height.

    +----------------------------------------------------------------------+
    | mark  open save   Prepare Preview Strength     Simple Advanced Expert |
    +-----------------+----------------------------------+----------+------+
    | printer         | tools                            | objects  |layers|
    | filament        |                                  | or       |  |   |
    | quality         |            build plate           | results  |  |   |
    | nav | settings  |                                  | or loads |  |   |
    |     |           |                                  |          |  |   |
    | [ Slice plate ] | status                           |          |      |
    +-----------------+----------------------------------+----------+------+

Simple mode removes the right column and the settings list; the plate takes the space.

## Principles

1. **Show the curve.** The one bold element. Unsliced parts wear contour lines of the chosen layer shape, the shape
   picker is a set of cross-sections drawn with the same formulas the slicer uses, and the layer rail is drawn as a
   section through the print. Everything around them is flat and plain.
2. **Brass means the nozzle.** If it is brass, it is about to be printed or is being printed. Selection and focus use
   graphite, so state never competes with it.
3. **One surface per region.** Panels are divided by space and a single rule where content really changes. No cards
   inside panels, no shadows except on things that float above the plate.
4. **Say what is known.** Strength numbers are labelled as predictions, limits say what caused them, and a disabled
   button says why.

## Review against common defaults

- First draft: near-black panels with one bright gold accent used for tabs, toggles, focus and selection. That is the
  stock dark tool with an accent swapped in. Changed: mid-tone chamber and casting greys, the viewport lighter than
  the chrome around it, and brass restricted to printing.
- First draft: a rounded card per settings group. Changed to headed runs of rows on one surface.
- Not used: cream and serif, hairline broadsheet columns, purple or gradient washes, tracked capitals above headings,
  middle-dot metadata, monospace for small data, arrows on buttons.
- Corner radius follows size: 3 px on inputs, 5 px on buttons, 8 px on floating panels.
