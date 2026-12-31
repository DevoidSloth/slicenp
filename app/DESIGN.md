# Interface design

SliceNP is a dense desktop tool for people who own a 3D printer. Its one unusual idea is that layers can
curve. The interface exists to make that curvature visible and controllable, and is quiet everywhere else.

## Tokens

| Name | Dark | Light | Used for |
|---|---|---|---|
| Casting | `#1a1d22` | `#ffffff` | Panels and bars |
| Chamber | `#111317` | `#e6eaef` | The space around the plate |
| Plate (`--pei`) | `#1f2329` | `#f8f9fb` | The build plate: neutral, so filament colors read true |
| Ink | `#edeff2` | `#15181d` | Text and icons, in three strengths |
| Accent | `#3574ea` | `#1f62e6` | The next step, selection, focus and switches |
| Heat | `#ff7b7b` | `#cf2f36` | Collisions, failure and out-of-bounds. Warnings use rust |

Stress and other magnitudes run from calm blue through pale yellow to red; material past its limit is crimson.
Toolpaths use one hue family per job: blues for walls, orange for infill, teal for visible surfaces, greens for supports.

## Type

One family, Inter Variable (SIL Open Font License 1.1, bundled, no network). Text is 12.5 px, section names 12.5 to
13 px at weight 600, results that matter (print time, safety factor) 26 px at weight 600. Values use tabular figures.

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
2. **One primary button.** Solid accent marks the next step: Slice before slicing, Export after it, Analyze in the
   strength view. Everything else is outlined or plain.
3. **One surface per region.** Panels are divided by space and a single rule where content really changes. No cards
   inside panels, no shadows except on things that float above the plate.
4. **Say what is known.** Strength numbers are labelled as predictions, limits say what caused them, and a disabled
   button says why.

## Shape

Corners are 5 px on small parts, 7 px on controls and 10 px on floating panels. Controls are 30 px high with a light
border; shadows belong to things that float above the plate.
