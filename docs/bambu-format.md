# Bambu sliced project (`.gcode.3mf`)

Observed in output of the Bambu Studio 02.04.00.70 command line: a 20 mm cube and a two-filament plate,
sliced for P1S, A1, A1 mini, X1 Carbon and H2D. Implemented in `crates/core/src/threemf.rs`.

## Package

A deflate ZIP. This is the list Studio writes with `--min-save` (G-code only, no meshes).

| Path | Content |
|---|---|
| `[Content_Types].xml` | default types for `rels`, `model`, `png`, `gcode` (`text/x.gcode`) |
| `_rels/.rels` | 3D model, thumbnail, middle and small cover thumbnails |
| `3D/3dmodel.model` | metadata, empty `<resources>` and `<build/>` |
| `Metadata/plate_1.gcode` | the G-code, byte for byte |
| `Metadata/plate_1.gcode.md5` | MD5 of that file, 32 uppercase hex digits, no newline |
| `Metadata/_rels/model_settings.config.rels` | relationship to the G-code, type `.../package/2021/gcode` |
| `Metadata/model_settings.config` | XML: plate id, filament map, G-code and thumbnail paths |
| `Metadata/slice_info.config` | XML: printer code, time in seconds, weight, filaments, objects, filaments per layer range |
| `Metadata/project_settings.config` | JSON: flat settings; numbers are strings, per-filament values are arrays |
| `Metadata/plate_1.json` | bounding boxes, bed type code, filament colors, first filament |
| `Metadata/filament_sequence.json` | filaments in print order, 1-based |
| `Metadata/plate_1.png`, `plate_no_light_1.png` | 512x512 RGBA |
| `Metadata/plate_1_small.png` | 128x128 RGBA |
| `Metadata/top_1.png`, `pick_1.png`, `cut_information.xml` | not written by SliceNP |

- `slice_info.config` filament `id` is 1-based. `filament_list` and `filament_ids` are 0-based. Layer ranges are 0-based and inclusive.
- `used_m` is metres. `prediction` is whole seconds.
- `filament_maps` gives a 1-based nozzle per filament; `group_id` is the same value minus one.
- Bed codes: `cool_plate`, `hot_plate`, `textured_plate`, `supertack_plate` were observed. `eng_plate` is inferred.
- `printer_model_id` is empty in command line output. SliceNP fills it with the `model_id` of Studio's printer definition (P1S is `C12`).
- `flush_volumes_matrix` must be present whenever `filament_colour` is, or Studio's command line crashes.
  It also crashes when `project_settings.config` is missing.
- Studio's command line reads a package with a wrong or missing MD5 without complaint. Whether printers check it is unknown.

## G-code

`; HEADER_BLOCK_START` is line 1. Then the header, `; HEADER_BLOCK_END`, `; CONFIG_BLOCK_START`,
`; key = value` lines (line breaks written as `\n`), `; CONFIG_BLOCK_END`, `; EXECUTABLE_BLOCK_START`,
the program, `; EXECUTABLE_BLOCK_END`.

Header fields: `model printing time: 8m 36s; total estimated time: 15m 48s`, `total layer number:`,
`total filament length [mm] :`, `total filament volume [cm^3] :` (the value is really mm³),
`total filament weight [g] :`, `filament_density:`, `filament_diameter:`, `max_z_height:`, `filament:`.

| Marker | Where |
|---|---|
| `; MACHINE_START_GCODE_END`, `; MACHINE_END_GCODE_START` | after start G-code, before end G-code |
| `; CHANGE_LAYER`, `; Z_HEIGHT: 0.6`, `; LAYER_HEIGHT: 0.2` | start of each layer, in this order |
| `; FEATURE: Outer wall` | on every change of role |
| `; LINE_WIDTH: 0.42`, `; LAYER_HEIGHT: 0.2` | when width or thickness changes |
| `; WIPE_START`, `; WIPE_END` | around wipe moves |
| `; WIPE_TOWER_START`, `; WIPE_TOWER_END` | around the prime tower |
| `; FLUSH_START`, `; FLUSH_END` | around purging, from the filament change G-code |
| `; PAUSE_PRINTING` | the line before the pause command (`M400 U1`) |
| `; CUSTOM_GCODE` | the line before custom layer G-code |
| `; OBJECT_ID: 15`, `; start printing object, unique label id: 15` | object labels, optional |

Roles seen in slices: Inner wall, Outer wall, Sparse infill, Internal solid infill, Top surface, Bottom surface,
Bridge, Floating vertical shell, Prime tower, Custom.
Roles found only as text in the program: Overhang wall, Gap infill, Ironing, Skirt, Brim, Support,
Support interface, Support transition. A `COLOR_CHANGE` marker exists there too; its line format was not seen.

## Checks

Studio's command line refuses any package without a mesh, including its own `--min-save` output, so the shipped form
cannot be loaded there. SliceNP packages with a test cube added to `3D/` and `model_settings.config`
were loaded with `--info` and re-exported with `--export-3mf` for P1S, A1 mini, X1 Carbon and H2D. Both succeeded and every
project setting came back unchanged. The program found the G-code entry but does not parse G-code in this mode.

Not checked: the preview in Studio's window, sending to a printer, and acceptance by printer firmware.
