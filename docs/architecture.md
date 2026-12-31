# Architecture

```
crates/core   slicenp-core: everything that is not UI. No I/O beyond files it is handed.
crates/cli    slicenp: command line, HTTP server for UI development, MCP server for AI models.
app/          Desktop app (Tauri 2 shell, TypeScript UI). Windows and macOS.
packs/        Optional third-party profile packs. Built locally, never committed.
```

## Core idea

A curved layer is `z = zeta + g(x, y)`. Subtracting `g` from the mesh makes curved slicing
planar slicing (`field.rs`), so walls, infill and supports are generated in 2D "field space".
`Field::local(layer, point)` gives nozzle height and deposited thickness when G-code is written.
Curved layers are clamped between a planar base and cap, which conserves volume exactly.

A 3-axis toolhead cannot tilt, so the usable slope depends on nozzle protrusion **and part size**.
`Field::build` scales `g` until every pair of points on a layer clears `ToolShape`; the finished
toolpath is then checked again by simulation (`collide.rs`).

## Core modules

| Module | Owns |
|---|---|
| `geom` `mesh` | 2D regions, triangle meshes, STL/OBJ/3MF import |
| `field` | layer shapes, clearance limits, layer planning |
| `slice` `walls` `infill` `support` | 2D toolpath generation |
| `plan` | turns a `Job` into ordered 3D toolpaths |
| `gcode` `estimate` `collide` `threemf` | output, time estimate, verification, Bambu packaging |
| `strength` | voxel FEA, layer-angle sweep, optimizer |
| `settings` `profiles` `native` `materials` `template` | configuration |
| `session` | stateful JSON API used by the app, the CLI and MCP |

## Session API

One entry point: `Session::call(method, params) -> Result<Value>`. The app reaches it through the
Tauri command `rpc {method, params}`; browsers in development through `POST /rpc` with
`{"method": ..., "params": ...}` answering `{"ok": value}` or `{"error": "message"}`
(`slicenp serve --port 7878`, which also serves `app/dist`).
Lengths mm, angles degrees, forces N, stresses MPa. Slots are 1-based. Binary arrays are base64, little endian.

| Method | Params | Result |
|---|---|---|
| `catalog.printers` | | `[{id, vendor, model, nozzle, name, source}]` |
| `catalog.filaments` | `{printer}` | `[{id, name, kind, source, note, default}]` |
| `catalog.processes` | `{printer}` | same shape; `kind` is the layer height |
| `catalog.packs` | | `[{id, name, source, license, vendors}]` |
| `project.new` | | empties the plate; keeps printer, filaments and quality |
| `preset.list` | | the user's own presets: `[{id, kind, name, base, values}]`; ids start with `user/` and work wherever a preset id does |
| `preset.save` | `{kind: printer\|filament\|process, name, slot?, overwrite?}` | stores the current preset plus its overrides and switches the project to it |
| `preset.delete` | `{id}` | the project keeps the values as overrides |
| `preset.import` | `{path, overwrite?}` | file or folder of SliceNP, Bambu Studio or OrcaSlicer presets; `{imported, skipped: [{file, reason}], notes: [text]}`; show the notes, they name replaced parent presets |
| `preset.sources` | | user preset folders of other slicers on this computer: `[{name, path, files}]` |
| `preset.export` | `{id, path}` | |
| `settings.defs` | | `{process: [Def], filament: [Def], printer: [Def]}`; `Def = {key, kind: float/int/bool/string/enum, default, level: simple/advanced/expert, category, group, label, unit, min, max, options, tip}` |
| `project.get` | | `{printer, process, filaments: [id], overrides: {printer: {}, process: {}, filaments: [{}]}, resolved: {printer: {}, process: {}, filaments: [{}]}, changes: [Change], objects: [Object]}` |
| `project.set` | any subset of `{printer, process, filaments, overrides, changes}` | as `project.get`. Changing `printer` picks its default process/filament unless given |
| `project.save` / `project.open` | `{path}` | saved project as JSON file |
| `model.load` | `{path}` or `{name, data}` (base64) | `[Object]`; `Object = {id, name, slot, info: {triangles, size, min, max, volume_mm3, watertight, open_edges, nonmanifold_edges}, transform: {translate:[x,y], rotate:[rx,ry,rz], scale:[x,y,z]}}` |
| `model.mesh` | `{id}` | `{positions: base64 f32 xyz per triangle corner, in plate coordinates, paint: base64 u8 per triangle}` |
| `model.update` | `{id, name?, slot?, transform?, settings?: {}, modifiers?: [Modifier], lines?: [LineZone]}` | `Object`. Turning, scaling or cutting clears `lines` |
| `model.paint` | `{id, triangles: [int], slot}` (0 clears) | `Object` |
| `model.cut` | `{id, z}` or `{id, point, normal}`, `keep?: both\|lower\|upper` | plate coordinates; `[Object]` with closed halves. Refused while the object has modifiers |
| `model.duplicate` / `model.remove` | `{id}` | `[Object]` |
| `model.arrange` | | `[Object]` |
| `model.orient` | `{id, triangle?}` lay that face down, or automatic | `Object` |
| `model.faces` | `{id}` | faces, largest first: `[{kind: "flat"\|"curved", area_mm2, min, max, normal?, pick: Pick}]`. Closed walls such as holes have no normal |
| `slice.run` | | `Summary` |
| `slice.summary` | | last `Summary` or null |
| `slice.preview` | | see below |
| `slice.image` | `{view?: iso/top/front/side/section, layer?, size?}` | `{mime, data: base64 PNG}` |
| `slice.export` | `{path, thumbnail?: base64 PNG}` ending `.gcode` or `.gcode.3mf` | `{path, bytes}` |
| `calibration.create` | `{kind: temperature_tower/flow/pressure_advance/max_flow/retraction, from?, to?, step?}` | replaces the plate; as `project.get` plus `guide` |
| `calibration.end` | | restores the plate and settings from before the test; loading a model does this too. `project.get.calibrating` tells whether a test is active |
| `printer.test` | `{kind: moonraker/octoprint/prusalink, url, api_key?}` | `{ok, info}` |
| `printer.send` | as above plus `{start?: bool}` | `{ok, name}` |
| `strength.analyze` | `LoadCase` | `StrengthReport` |
| `strength.sweep` | `LoadCase` + `{angles?: [..], azimuths?: [..]}` | `{rows: [{angle, azimuth, mode, safety_factor, printable, limited_angle}], best}` |
| `strength.optimize` | `LoadCase` + `{apply?: bool}` | `{baseline, candidates: [...], best: {field, settings, lines?, safety_factor}, gain, orientations, notes}`. Reported numbers use the same grid and method as `strength.analyze`. A curved shape is recommended only if it is at least 2 degrees steep and 3% stronger than the best flat result |
| `progress` | | `{stage, fraction}` (safe to poll while another call runs) |
| `cancel` | | stops the running slice or analysis |

`Change = {z, slot?: n, pause?: bool, message?: string, gcode?: string}`: from height `z` on, print with `slot`, and/or pause.

`Summary = {layers, time_s, filament: [{slot, mm, g, cost}], cost, changes, manual_pauses, warnings: [str],
 field: {mode, limited, max_slope_deg}, collisions: [{x, y, z, depth, layer}], can_export, time_by_role: {role: s}}`

`slice.preview = {count, start: b64 f32 xyz*, end: b64 f32 xyz*, width: b64 f32, height: b64 f32, speed: b64 f32,
 role: b64 u8, slot: b64 u8, layer: b64 u32, roles: [name], layer_z: [f]}` one entry per extruded or travel segment
(role `travel` included; `layer` indexes `layer_z`).

`Object` also carries `settings` (print settings that differ for this object) and `modifiers`. Only the keys in
`settings.defs → local` may be used there.
`Modifier = {name, purpose: settings|support_enforcer|support_blocker|seam_enforcer|seam_blocker, volume, settings: {}, slot?: n}`,
`volume = {height: {from, to}} | {box: {min, max}} | {cylinder: {center, radius, height}} | {sphere: {center, radius}} | {facets: {triangles: [int]}}`.
Coordinates are relative to the object's `translate`, z from the bed. Painting supports or seams means one modifier with `facets`.

`LoadCase = {fixtures: [Pick], loads: [{pick: Pick, force: [fx, fy, fz], case?: int}], voxel?: mm, object?: id}`
Loads with the same `case` (default 0) act together. Different numbers are separate situations, at most 12: the part has to
survive each one, and the optimizer works on the worst.
`LineZone = {z: [from, to], area?: [x0, y0, x1, y1], angles?: [deg, ..], outline?: bool}`
says how solid lines run between two heights: one angle per layer, repeated upwards, or along the outline. Areas no zone
covers keep the print settings. In an `Object`, `area` is relative to `translate`; in optimizer results it is in plate coordinates.
`Pick = {face: "+x"|"-x"|"+y"|"-y"|"+z"|"-z"} | {box: {min: [..], max: [..]}} | {sphere: {center: [..], radius}} | {surface: {triangle: n, curved?: bool}}`
selects surface voxels, in plate coordinates. `surface` is the mesh face that holds triangle `n` of `model.mesh`: the flat
area around it, or with `curved` everything up to the next sharp edge. Use it for holes: a box also takes in the top and
bottom around them. `model.faces` lists faces with ready-made picks.

`StrengthReport = {safety_factor, failure_mode: "tension across layers"|"interlayer shear"|"in-plane"|"between lines",
 case, cases: [{case, safety_factor, failure_mode, failure_region, critical_point, max_displacement}],
 failure_region: "shell"|"infill", critical_point: [x,y,z],
 max_displacement, max_von_mises, mass_g, voxel, elements, iterations, converged, hint, warnings: [str],
 cloud: {count, positions: b64 f32 xyz, utilization: b64 f32, displacement: b64 f32 xyz}}`
