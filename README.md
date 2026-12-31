# SliceNP

A slicer for FDM printers that can bend layers, not just stack them, and that predicts how strong the
result will be before you print it. Desktop app for Windows and macOS, command line tool, and an MCP
server so AI models can test parts themselves.

**Status: early.** The software is tested; the prints are not. Nobody has verified this code on real
printers yet. Read [Before your first curved print](#before-your-first-curved-print).

## What it does

**Non-planar layers**

| Layer shape | Use |
|---|---|
| Top surface | Curved skin over a planar body. Removes stair steps on gentle slopes |
| Conformal | Every layer follows the top |
| Wave, tilt, cone, freeform | Redirect layers relative to the load |

The slicer knows the shape of the toolhead. It flattens a requested shape until the head clears the part,
then replays the finished toolpath against the printed material and refuses to export if anything touches.
Extrusion follows the local layer thickness, so the deposited volume matches the model.

**Strength**

- Finite element analysis with separate strength in and across layers, and infill data from our own
  [simulation study](docs/infill-study.md) of 22 patterns
- Sweep of layer angles and directions for your loads
- Optimizer for layer shape, walls and infill at a similar weight
- Results are predictions from typical material data, not measurements. Test anything that matters

**Everything else a slicer needs**

- Printers: about 80 built-in profiles, plus an optional pack with about 1,250 (see below)
- About 75 materials, from PLA to PEEK, including flexibles, composites and support materials
- 22 infill patterns, tree and normal supports, brims, rafts, ironing, fuzzy skin, vase mode, scarf seams
- Settings per object, by height and in regions; painted colors, supports and seams
- Multi-material with AMS, MMU or tool changers, prime tower, and **manual color changes** on any printer:
  parks, pauses, purges and continues
- Calibration prints for temperature, flow, pressure advance, flow limit and retraction
- Upload to Klipper (Moonraker), OctoPrint and PrusaLink; `.gcode.3mf` for Bambu Lab printers and Bambu Connect
- Three levels of detail: Simple, Advanced, Expert

## Before your first curved print

1. Measure how far the nozzle sticks out below the lowest other part of the toolhead (sock, fan duct, probe).
   Enter it as *Nozzle protrusion* in the printer settings. Built-in values are estimates.
2. Start with *Top surface* on a gentle dome.
3. Watch the first curved layers with a hand near the power switch.

Stock toolheads allow little slope on wide parts: about 5 to 9 degrees was measured on a Bambu Lab A1. Steep
layers need a longer nozzle. Curved layers mainly improve surfaces. They rarely make parts stronger: in our simulations waves
added no useful infill strength and small tilts a few percent. Walls and part orientation matter far more. The
optimizer recommends flat layers unless a curve gains more than 3%.

## Install

Installers will be attached to releases. To build from source you need [Rust](https://rustup.rs) and Node 20 or later:

```sh
cd app
npm ci
npx tauri build
```

macOS builds run on Apple Silicon and Intel. They are not notarized by Apple, so macOS blocks the first
launch: try to open the app once, then choose Open Anyway in System Settings, Privacy & Security.

## Command line

```sh
cargo build --release -p slicenp

slicenp slice bracket.stl --printer "P1S 0.4" --process Strong -o bracket.gcode.3mf
slicenp slice sign.stl --printer Ender-3 --filament PLA --filament PLA --set color_change_mode=manual --change 2.4=2 -o sign.gcode
slicenp sweep bracket.stl --fix -x --load +x:0,0,-80
slicenp optimize bracket.stl --fix -x --load +x:0,0,-80 -o strong.gcode
slicenp help
```

## For AI models

`slicenp mcp` is a [Model Context Protocol](https://modelcontextprotocol.io) server. Add it to any MCP client:

```json
{"mcpServers": {"slicenp": {"command": "/path/to/slicenp", "args": ["mcp"]}}}
```

A model can load a part, find its faces, apply loads, compare layer angles, optimize, slice, look at a
picture of the toolpaths and export.

## Optional profile pack

Profiles converted from OrcaSlicer are **not part of this repository**. They are licensed under AGPL-3.0, so
they are kept as a separate file that the app loads if it is there. Everything works without it.

```sh
node scripts/fetch-orca-profiles.mjs     # downloads the profiles and writes packs/orca.npack
```

To use it, copy `orca.npack` into the `packs` folder of the app's settings folder:

- Windows: `%APPDATA%\com.slicenp.app\packs`
- macOS: `~/Library/Application Support/com.slicenp.app/packs`

Installers never contain the pack unless you ask for it with `npx tauri build --config src-tauri/tauri.packs.conf.json`.
If you distribute the pack, the AGPL applies to it. Delete the file to remove it.

## Documentation

- [Architecture and API](docs/architecture.md)
- [Research behind the defaults](docs/research.md)
- [Infill study on flat and curved layers](docs/infill-study.md)
- [Bambu Lab file format notes](docs/bambu-format.md)

## Development

```sh
cargo test --workspace
cargo run -p slicenp -- serve      # app in the browser at http://127.0.0.1:7878 after `npm run build` in app/
```

## License

Not decided yet. Until a license is added, all rights are reserved.
