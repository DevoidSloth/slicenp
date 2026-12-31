<p align="center">
  <img src="docs/media/logo.svg" width="96" alt="">
</p>
<h1 align="center">SliceNP</h1>
<p align="center">
  A slicer for FDM printers that can bend layers, not just stack them,<br>
  and that predicts how strong the result will be before you print it.
</p>
<p align="center">
  Windows and macOS app, command line tool, and an MCP server so AI models can test parts themselves.
</p>
<p align="center">
  <a href="#install">Install</a> &nbsp;&nbsp;
  <a href="#what-it-does">Features</a> &nbsp;&nbsp;
  <a href="#before-your-first-curved-print">First curved print</a> &nbsp;&nbsp;
  <a href="#command-line">Command line</a> &nbsp;&nbsp;
  <a href="#for-ai-models">AI models</a> &nbsp;&nbsp;
  <a href="#documentation">Documentation</a>
</p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/media/preview-dark.webp">
  <img src="docs/media/preview-light.webp" alt="SliceNP showing the toolpaths of a suspension arm with curved layers, colored by feature">
</picture>

> [!IMPORTANT]
> **Early software.** The code is tested; the prints are not. Nobody has verified it on real printers yet.
> If you try it, please add your printer to [Tested printers](TESTED_PRINTERS.md).
> Read [Before your first curved print](#before-your-first-curved-print).

## See it work

Open a part, choose a layer shape, slice, then hold one hole and load the other.

[![Tour: opening a part, slicing it with curved layers, scrubbing through the layers and analyzing its strength](docs/media/tour.gif)](docs/media/tour.mp4)

<sub>Recorded in the app with the real slicing engine; waiting times are shortened. [Full quality video](docs/media/tour.mp4)</sub>

## What it does

### Curved layers

![The same part built up layer by layer, with flat layers on the left and conformal layers on the right](docs/media/layers.webp)

| Layer shape | Use |
|---|---|
| Top surface | Curved skin over a planar body. Removes stair steps on gentle slopes |
| Conformal | Every layer follows the top |
| Wave, tilt, cone, freeform | Redirect layers relative to the load |

The slicer knows the shape of the toolhead. It flattens a requested shape until the head clears the part,
then replays the finished toolpath against the printed material and refuses to export if anything touches.
In the picture above that limit keeps the layers under 10 degrees. Extrusion follows the local layer
thickness, so the deposited volume matches the model.

### Strength

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/media/strength-dark.webp">
  <img src="docs/media/strength-light.webp" alt="Strength view: the arm is held at one hole and loaded with 300 newtons at the other, with stress shown in color">
</picture>

- Click the faces that are held and loaded, set the force, and get a safety factor, the weakest spot and what to change
- Finite element analysis with separate strength along lines, between lines and across layers, and infill data from our own
  [simulation study](docs/infill-study.md) of 22 patterns
- Sweep of layer angles and directions for your loads
- Loads that act at once or one at a time: the part is judged by the worst case
- Optimizer that turns the solid lines along your loads, and tunes layer shape, walls and infill at a similar weight.
  See its line directions on the part before you slice
- Results are predictions from typical material data, not measurements. Test anything that matters

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/media/lines-dark.webp">
  <img src="docs/media/lines-light.webp" alt="Suggested line directions drawn as strokes on a part, with a list of angles for each height">
</picture>

### Colors and materials

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/media/color-dark.webp">
  <img src="docs/media/color-light.webp" alt="A two-color plaque with one manual filament change at 2.6 mm, shown on the layer rail">
</picture>

- **Manual color changes on any printer:** point at a height on the layer rail and add a change. The printer
  parks, pauses, waits for the new spool, purges and continues
- Automatic changes with AMS, MMU or tool changers, and a prime tower
- Painted colors, supports and seams
- About 75 materials, from PLA to PEEK, including flexibles, composites and support materials

### Simple when you want it, complete when you need it

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/media/expert-dark.webp">
  <img src="docs/media/expert-light.webp" alt="Expert mode with every wall, shell and infill setting">
</picture>

Three levels of detail. *Simple* is a printer, a filament, a quality and a slice button. *Advanced* adds the
settings people usually change. *Expert* shows everything, with search.

- Printers: about 80 built-in profiles, plus an [optional pack](#optional-profile-pack) with about 1,250
- `.gcode.3mf` for Bambu Lab printers and Bambu Connect; upload to Klipper (Moonraker), OctoPrint and PrusaLink
- Settings per object, by height and in regions
- Tree and normal supports, brims, rafts, ironing, fuzzy skin, vase mode, scarf seams
- Calibration prints for temperature, flow, pressure advance, flow limit and retraction

### 22 infill patterns

![Cutaway of all 22 infill patterns at 15% density](docs/media/infills.webp)

<sub>Real toolpaths at 15% density, cut open partway up. Lightning is cut higher, because it only grows under top surfaces.</sub>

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

Download the installer for Windows or macOS from [Releases](https://github.com/DevoidSloth/slicenp/releases).
Windows may warn about an unknown publisher: choose More info, then Run anyway.

SliceNP checks for updates when it starts and installs one only when you say so. To check yourself, use
Help, Check for updates; on macOS it is also in the SliceNP menu. Version 0.1.0 has no updater, so install
0.1.1 or later by hand once.

To build from source you need [Rust](https://rustup.rs) and Node 20 or later:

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
slicenp optimize bracket.stl --fix -x --load +x:0,0,-80@1 --load +x:0,50,0@2   # one load at a time
slicenp help
```

## For AI models

`slicenp mcp` is a [Model Context Protocol](https://modelcontextprotocol.io) server. Add it to any MCP client:

```json
{"mcpServers": {"slicenp": {"command": "/path/to/slicenp", "args": ["mcp"]}}}
```

A model can load a part, find its faces and holes, apply loads, compare layer angles, optimize, slice, look at a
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
