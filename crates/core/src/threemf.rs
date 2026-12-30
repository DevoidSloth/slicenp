//! Packages G-code as a `.gcode.3mf` for Bambu Studio and Bambu printers.
//! The layout is documented in docs/bambu-format.md.

use crate::{Error, Result};
use serde_json::{json, Map, Value};
use std::collections::{BTreeSet, HashMap};
use std::io::{Cursor, Read, Write};

pub struct FilamentUse<'a> {
    /// 1-based.
    pub slot: usize,
    pub kind: &'a str,
    /// `#RRGGBB`.
    pub color: &'a str,
    pub mm: f64,
    pub g: f64,
}

pub struct PlateMeta<'a> {
    pub printer_model: &'a str,
    pub nozzle: f64,
    pub bed_type: &'a str,
    pub time_s: f64,
    pub weight_g: f64,
    pub filaments: Vec<FilamentUse<'a>>,
    pub objects: Vec<String>,
    /// x min, y min, x max, y max in bed coordinates.
    pub bbox: [f64; 4],
    pub layers: usize,
    /// Square PNG, ideally 512x512. A plain box is drawn when absent.
    pub thumbnail_png: Option<&'a [u8]>,
}

/// Version written where Studio expects its own.
const STUDIO: &str = "02.04.00.70";

/// Bambu's model code, as named in the printer model definitions.
pub fn model_id(printer_model: &str) -> &'static str {
    match printer_model.trim_start_matches("Bambu Lab ") {
        "X1 Carbon" => "BL-P001",
        "X1" => "BL-P002",
        "X1E" => "C13",
        "P1P" => "C11",
        "P1S" => "C12",
        "P2S" => "N7",
        "A1" => "N2S",
        "A1 mini" => "N1",
        "H2C" => "O1C2",
        "H2D" => "O1D",
        "H2D Pro" => "O1E",
        "H2S" => "O1S",
        _ => "",
    }
}

/// Bambu's code for the generic filament of a material. Empty if there is none.
pub fn filament_id(kind: &str) -> &'static str {
    match kind.to_ascii_uppercase().as_str() {
        "PLA" => "GFL99",
        "PLA-CF" => "GFL98",
        "PETG" => "GFG99",
        "PETG-CF" => "GFG98",
        "PCTG" => "GFG97",
        "ABS" => "GFB99",
        "ASA" => "GFB98",
        "TPU" => "GFU99",
        "TPU-AMS" => "GFU98",
        "PA" => "GFN99",
        "PA-CF" => "GFN98",
        "PPA-CF" => "GFN97",
        "PPA-GF" => "GFN96",
        "PC" => "GFC99",
        "PVA" => "GFS99",
        "HIPS" => "GFS98",
        "BVOH" => "GFS97",
        "PP" => "GFP97",
        "PP-CF" => "GFP96",
        "PP-GF" => "GFP95",
        "PE" => "GFP99",
        "PE-CF" => "GFP98",
        "PPS" => "GFT97",
        "PPS-CF" => "GFT98",
        "EVA" => "GFR99",
        "PHA" => "GFR98",
        _ => "",
    }
}

fn bed_code(bed: &str) -> &'static str {
    match bed {
        "Cool Plate" => "cool_plate",
        "Engineering Plate" => "eng_plate",
        "High Temp Plate" => "hot_plate",
        "Supertack Plate" => "supertack_plate",
        _ => "textured_plate",
    }
}

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            c if (c as u32) < 32 => o.push(' '),
            c => o.push(c),
        }
    }
    o
}

struct Usage {
    /// Slots in print order, consecutive repeats removed.
    sequence: Vec<usize>,
    /// (slots, first layer, last layer), 0-based layers.
    ranges: Vec<(Vec<usize>, usize, usize)>,
}

/// Reads filament order from the `T` commands.
fn usage(gcode: &str, slots: &BTreeSet<usize>) -> Usage {
    let first = *slots.iter().next().unwrap_or(&1);
    let mut cur = first;
    let mut sequence: Vec<usize> = vec![];
    let mut layers: Vec<BTreeSet<usize>> = vec![];
    for l in gcode.lines() {
        if l.starts_with("; CHANGE_LAYER") {
            layers.push(BTreeSet::new());
            if sequence.is_empty() {
                sequence.push(cur);
            }
        } else if let Some(n) = l.strip_prefix('T').and_then(|t| t.split([' ', ';']).next()?.trim().parse::<usize>().ok()) {
            if slots.contains(&(n + 1)) {
                cur = n + 1;
                if !layers.is_empty() && sequence.last() != Some(&cur) {
                    sequence.push(cur);
                }
            }
        } else if l.starts_with("G1") || l.starts_with("G2") || l.starts_with("G3") {
            if let Some(s) = layers.last_mut() {
                let words = || l.split(';').next().unwrap_or("").split_ascii_whitespace();
                if words().any(|w| w.starts_with('E') && !w.starts_with("E-")) && words().any(|w| w.starts_with(['X', 'Y'])) {
                    s.insert(cur);
                }
            }
        }
    }
    if sequence.is_empty() {
        sequence.push(first);
    }
    let mut ranges: Vec<(Vec<usize>, usize, usize)> = vec![];
    for (i, s) in layers.into_iter().enumerate() {
        let s: Vec<usize> = s.into_iter().collect();
        match ranges.last_mut() {
            Some(r) if s.is_empty() || r.0 == s => r.2 = i,
            _ if s.is_empty() => ranges.push((vec![first], i, i)),
            _ => ranges.push((s, i, i)),
        }
    }
    Usage { sequence, ranges }
}

/// `; key = value` lines between the CONFIG_BLOCK markers.
fn config_block(gcode: &str) -> HashMap<&str, &str> {
    gcode
        .lines()
        .skip_while(|l| !l.starts_with("; CONFIG_BLOCK_START"))
        .take_while(|l| !l.starts_with("; CONFIG_BLOCK_END"))
        .filter_map(|l| l.strip_prefix("; ")?.split_once(" ="))
        .map(|(k, v)| (k.trim(), v.trim()))
        .filter(|(_, v)| !v.is_empty())
        .collect()
}

pub fn package(gcode: &str, meta: &PlateMeta) -> Result<Vec<u8>> {
    if meta.filaments.is_empty() {
        return Err(Error::Slice("A sliced project needs at least one filament.".into()));
    }
    if meta.filaments.iter().any(|f| f.slot == 0 || f.slot > 64) {
        return Err(Error::Slice("Filament slots must be between 1 and 64.".into()));
    }
    let slots: BTreeSet<usize> = meta.filaments.iter().map(|f| f.slot).collect();
    let n = *slots.iter().last().unwrap();
    let cfg = config_block(gcode);
    let mut used = usage(gcode, &slots);
    if used.ranges.is_empty() {
        used.ranges.push((slots.iter().copied().collect(), 0, meta.layers.max(1) - 1));
    }
    let model = if meta.printer_model.starts_with("Bambu Lab") { meta.printer_model.to_string() } else { format!("Bambu Lab {}", meta.printer_model) };
    let nozzle = format!("{}", (meta.nozzle * 1000.0).round() / 1000.0);
    let nozzles = cfg.get("nozzle_diameter").copied().unwrap_or(&nozzle).to_string();
    let heads = nozzles.split(',').count();
    // 1-based nozzle per filament; only dual-nozzle machines differ from 1.
    let map: Vec<usize> = {
        let m: Vec<usize> = cfg.get("filament_map").map(|s| s.split(',').filter_map(|x| x.trim().parse().ok()).collect()).unwrap_or_default();
        (0..n).map(|i| m.get(i).copied().unwrap_or(1).clamp(1, heads)).collect()
    };
    let map_text = map.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(" ");
    let of = |i: usize| meta.filaments.iter().find(|f| f.slot == i + 1);

    // Arrays hold one entry per slot up to the highest used.
    let per = |f: &dyn Fn(usize) -> String| Value::Array((0..n).map(|i| json!(f(i))).collect());
    let text = |k: &str, d: String| json!(cfg.get(k).map_or(d, |v| v.to_string()));
    let kind = |i: usize| of(i).map_or("PLA", |f| f.kind);
    let (x, y, h) = match model.as_str() {
        "Bambu Lab A1 mini" => (180, 180, 180),
        "Bambu Lab H2S" => (340, 320, 340),
        "Bambu Lab A1" | "Bambu Lab P2S" => (256, 256, 256),
        m if m.starts_with("Bambu Lab H2") => (350, 320, 325),
        _ => (256, 256, 250),
    };
    let area = format!("0x0,{x}x0,{x}x{y},0x{y}");
    let area: Vec<&str> = cfg.get("printable_area").copied().filter(|a| a.split(',').count() > 2).unwrap_or(&area).split(',').map(str::trim).collect();
    let front_corner = matches!(model.trim_start_matches("Bambu Lab "), "X1 Carbon" | "X1" | "X1E" | "P1P" | "P1S");
    let exclude = cfg.get("bed_exclude_area").copied().unwrap_or(if front_corner { "0x0,18x0,18x28,0x28" } else { "" });
    let mut ps = Map::new();
    for (k, v) in [
        ("from", json!("project")),
        ("name", json!("project_settings")),
        ("version", json!(STUDIO)),
        ("printer_model", json!(model)),
        ("printer_variant", json!(nozzle)),
        ("printer_settings_id", text("printer_settings_id", format!("{model} {nozzle} nozzle"))),
        ("print_settings_id", text("print_settings_id", "SliceNP".into())),
        ("gcode_flavor", json!("marlin")),
        ("nozzle_diameter", json!(nozzles.split(',').map(str::trim).collect::<Vec<_>>())),
        ("nozzle_volume_type", json!(vec!["Standard"; heads])),
        ("printable_area", json!(area)),
        ("bed_exclude_area", json!(exclude.split(',').map(str::trim).filter(|x| !x.is_empty()).collect::<Vec<_>>())),
        ("printable_height", text("printable_height", h.to_string())),
        ("layer_height", text("layer_height", "0.2".into())),
        ("curr_bed_type", json!(meta.bed_type)),
        ("filament_type", per(&|i| kind(i).into())),
        ("filament_colour", per(&|i| of(i).map_or("#FFFFFF", |f| f.color).into())),
        ("filament_ids", per(&|i| filament_id(kind(i)).into())),
        ("filament_settings_id", per(&|i| format!("Generic {}", kind(i)))),
        ("filament_map", per(&|i| map[i].to_string())),
        // Studio crashes when colours are present without a flush matrix.
        ("flush_volumes_matrix", json!((0..n * n * heads).map(|i| if i % (n * n) % (n + 1) == 0 { "0" } else { "140" }).collect::<Vec<_>>())),
        ("flush_multiplier", json!(vec!["1"; heads])),
    ] {
        ps.insert(k.into(), v);
    }
    for (k, d) in [("filament_diameter", "1.75"), ("filament_density", "1.24")] {
        let v: Vec<&str> = cfg.get(k).map(|s| s.split(',').map(str::trim).collect()).unwrap_or_default();
        ps.insert(k.into(), per(&|i| v.get(i).or(v.first()).unwrap_or(&d).to_string()));
    }

    let filaments: String = meta
        .filaments
        .iter()
        .map(|f| {
            format!(
                "    <filament id=\"{}\" tray_info_idx=\"{}\" type=\"{}\" color=\"{}\" used_m=\"{:.2}\" used_g=\"{:.2}\" group_id=\"{}\" nozzle_diameter=\"{:.2}\" volume_type=\"Standard\"/>\n",
                f.slot,
                filament_id(f.kind),
                esc(f.kind),
                esc(f.color),
                f.mm / 1000.0,
                f.g,
                map[f.slot - 1] - 1,
                meta.nozzle
            )
        })
        .collect();
    let objects: String = meta.objects.iter().enumerate().map(|(i, o)| format!("    <object identify_id=\"{}\" name=\"{}\" skipped=\"false\" />\n", i + 1, esc(o))).collect();
    let ranges: String = used
        .ranges
        .iter()
        .map(|(s, a, b)| {
            let l = s.iter().map(|x| (x - 1).to_string()).collect::<Vec<_>>().join(" ");
            format!("      <layer_filament_list filament_list=\"{l}\" layer_ranges=\"{a} {b}\" />\n")
        })
        .collect();
    let slice_info = format!(
        "{XML}<config>\n  <header>\n    <header_item key=\"X-BBL-Client-Type\" value=\"slicer\"/>\n    <header_item key=\"X-BBL-Client-Version\" value=\"{STUDIO}\"/>\n  </header>\n  <plate>\n{}{objects}{filaments}    <layer_filament_lists>\n{ranges}    </layer_filament_lists>\n  </plate>\n</config>\n",
        metadata(&[
            ("index", "1"),
            ("extruder_type", &vec!["0"; heads].join(" ")),
            ("nozzle_volume_type", "0"),
            ("printer_model_id", model_id(&model)),
            ("nozzle_diameters", &nozzles),
            ("timelapse_type", "0"),
            ("prediction", &format!("{:.0}", meta.time_s)),
            ("weight", &format!("{:.2}", meta.weight_g)),
            ("outside", "false"),
            ("support_used", if gcode.contains("; FEATURE: Support") { "true" } else { "false" }),
            ("label_object_enabled", "false"),
            ("filament_maps", &map_text),
            ("limit_filament_maps", &vec!["0"; n].join(" ")),
        ])
    );
    let model_settings = format!(
        "{XML}<config>\n  <plate>\n{}  </plate>\n</config>\n",
        metadata(&[
            ("plater_id", "1"),
            ("plater_name", ""),
            ("locked", "false"),
            ("filament_map_mode", "Auto For Flush"),
            ("filament_maps", &map_text),
            ("gcode_file", "Metadata/plate_1.gcode"),
            ("thumbnail_file", "Metadata/plate_1.png"),
            ("thumbnail_no_light_file", "Metadata/plate_no_light_1.png"),
        ])
    );
    let [x0, y0, x1, y1] = meta.bbox;
    let names = if meta.objects.is_empty() { "Plate 1".to_string() } else { meta.objects.join(", ") };
    let plate = json!({
        "bbox_all": meta.bbox,
        "bbox_objects": [{
            "area": (x1 - x0) * (y1 - y0),
            "bbox": meta.bbox,
            "id": 1,
            "layer_height": cfg.get("layer_height").and_then(|x| x.parse::<f64>().ok()).unwrap_or(0.2),
            "name": names,
        }],
        "bed_type": bed_code(meta.bed_type),
        "filament_colors": meta.filaments.iter().map(|f| f.color).collect::<Vec<_>>(),
        "filament_ids": meta.filaments.iter().map(|f| f.slot - 1).collect::<Vec<_>>(),
        "first_extruder": used.sequence[0] - 1,
        "is_seq_print": false,
        "nozzle_diameter": meta.nozzle,
        "version": 2,
    });

    let color = meta.filaments.iter().max_by(|a, b| a.g.total_cmp(&b.g)).map_or("#888888", |f| f.color);
    let big = meta.thumbnail_png.map_or_else(|| box_png(512, meta.bbox, color), <[u8]>::to_vec);
    let small = match decode_png(&big) {
        Some((w, h, px)) => {
            let (w, h, px) = shrink(w, h, &px, 128);
            encode_png(w, h, &px)
        }
        None => big.clone(),
    };

    let files: Vec<(&str, Vec<u8>)> = vec![
        ("[Content_Types].xml", format!("{XML}{CONTENT_TYPES}").into()),
        ("_rels/.rels", format!("{XML}{RELS}").into()),
        ("3D/3dmodel.model", format!("{XML}{}", MODEL.replace("@STUDIO", STUDIO)).into()),
        ("Metadata/plate_1.png", big.clone()),
        ("Metadata/plate_1_small.png", small),
        ("Metadata/plate_no_light_1.png", big),
        ("Metadata/plate_1.json", serde_json::to_vec(&plate)?),
        ("Metadata/project_settings.config", serde_json::to_vec_pretty(&ps)?),
        ("Metadata/model_settings.config", model_settings.into()),
        ("Metadata/_rels/model_settings.config.rels", format!("{XML}{GCODE_RELS}").into()),
        ("Metadata/slice_info.config", slice_info.into()),
        ("Metadata/filament_sequence.json", serde_json::to_vec(&json!({"plate_1": {"sequence": used.sequence}}))?),
        ("Metadata/plate_1.gcode.md5", format!("{:X}", md5::compute(gcode)).into()),
    ];
    let bad = |e: zip::result::ZipError| Error::Io(std::io::Error::other(e));
    let opt = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut z = zip::ZipWriter::new(Cursor::new(vec![]));
    for (name, data) in files.iter().map(|(n, d)| (*n, d.as_slice())).chain([("Metadata/plate_1.gcode", gcode.as_bytes())]) {
        z.start_file(name, opt).map_err(bad)?;
        z.write_all(data)?;
    }
    Ok(z.finish().map_err(bad)?.into_inner())
}

fn metadata(items: &[(&str, &str)]) -> String {
    items.iter().map(|(k, v)| format!("    <metadata key=\"{k}\" value=\"{}\"/>\n", esc(v))).collect()
}

const XML: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";
const CONTENT_TYPES: &str = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
 <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
 <Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/>
 <Default Extension="png" ContentType="image/png"/>
 <Default Extension="gcode" ContentType="text/x.gcode"/>
</Types>
"#;
const RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
 <Relationship Target="/3D/3dmodel.model" Id="rel-1" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/>
 <Relationship Target="/Metadata/plate_1.png" Id="rel-2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/thumbnail"/>
 <Relationship Target="/Metadata/plate_1.png" Id="rel-4" Type="http://schemas.bambulab.com/package/2021/cover-thumbnail-middle"/>
 <Relationship Target="/Metadata/plate_1_small.png" Id="rel-5" Type="http://schemas.bambulab.com/package/2021/cover-thumbnail-small"/>
</Relationships>
"#;
const GCODE_RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
 <Relationship Target="/Metadata/plate_1.gcode" Id="rel-1" Type="http://schemas.bambulab.com/package/2021/gcode"/>
</Relationships>
"#;
const MODEL: &str = r#"<model unit="millimeter" xml:lang="en-US" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02" xmlns:BambuStudio="http://schemas.bambulab.com/package/2021">
 <metadata name="Application">BambuStudio-@STUDIO</metadata>
 <metadata name="BambuStudio:3mfVersion">1</metadata>
 <metadata name="Description">Sliced by SliceNP</metadata>
 <metadata name="Thumbnail_Middle">/Metadata/plate_1.png</metadata>
 <metadata name="Thumbnail_Small">/Metadata/plate_1_small.png</metadata>
 <resources>
 </resources>
 <build/>
</model>
"#;

/// Encodes 8-bit RGBA pixels.
pub fn encode_png(w: usize, h: usize, rgba: &[u8]) -> Vec<u8> {
    assert_eq!(rgba.len(), w * h * 4);
    let mut e = flate2::write::ZlibEncoder::new(vec![], flate2::Compression::default());
    for row in rgba.chunks(w * 4) {
        e.write_all(&[0]).and_then(|_| e.write_all(row)).expect("writing to memory");
    }
    let data = e.finish().expect("writing to memory");
    let mut ihdr = [w as u32, h as u32].map(u32::to_be_bytes).concat();
    ihdr.extend([8, 6, 0, 0, 0]);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    for (kind, body) in [(b"IHDR", &ihdr[..]), (b"IDAT", &data), (b"IEND", &[])] {
        out.extend((body.len() as u32).to_be_bytes());
        out.extend(kind);
        out.extend(body);
        let mut c = flate2::Crc::new();
        c.update(kind);
        c.update(body);
        out.extend(c.sum().to_be_bytes());
    }
    out
}

/// Reads 8-bit RGB or RGBA, non-interlaced PNGs. None for anything else.
fn decode_png(p: &[u8]) -> Option<(usize, usize, Vec<u8>)> {
    let be = |i: usize| Some(u32::from_be_bytes(p.get(i..i + 4)?.try_into().ok()?) as usize);
    if !p.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let (w, h) = (be(16)?, be(20)?);
    let c = match p.get(24..29)? {
        [8, 6, 0, 0, 0] => 4,
        [8, 2, 0, 0, 0] => 3,
        _ => return None,
    };
    if w == 0 || h == 0 || w > 8192 || h > 8192 {
        return None;
    }
    let mut idat = vec![];
    let mut i = 8;
    while let Some(n) = be(i) {
        let body = p.get(i + 8..i + 8 + n)?;
        match &p[i + 4..i + 8] {
            b"IDAT" => idat.extend_from_slice(body),
            b"IEND" => break,
            _ => {}
        }
        i += 12 + n;
    }
    let stride = w * c;
    let mut raw = vec![];
    flate2::read::ZlibDecoder::new(&idat[..]).take(((stride + 1) * h) as u64).read_to_end(&mut raw).ok()?;
    if raw.len() != (stride + 1) * h {
        return None;
    }
    let mut px = vec![0u8; stride * h];
    for y in 0..h {
        let f = raw[y * (stride + 1)];
        for x in 0..stride {
            let at = y * stride + x;
            let a = if x >= c { px[at - c] } else { 0 } as i32;
            let b = if y > 0 { px[at - stride] } else { 0 } as i32;
            let d = if x >= c && y > 0 { px[at - stride - c] } else { 0 } as i32;
            let pred = match f {
                0 => 0,
                1 => a,
                2 => b,
                3 => (a + b) / 2,
                4 => {
                    let q = a + b - d;
                    let (pa, pb, pd) = ((q - a).abs(), (q - b).abs(), (q - d).abs());
                    if pa <= pb && pa <= pd {
                        a
                    } else if pb <= pd {
                        b
                    } else {
                        d
                    }
                }
                _ => return None,
            };
            px[at] = raw[y * (stride + 1) + 1 + x].wrapping_add(pred as u8);
        }
    }
    if c == 3 {
        px = px.chunks(3).flat_map(|q| [q[0], q[1], q[2], 255]).collect();
    }
    Some((w, h, px))
}

/// Box-filters down so the longer side is `max`. Never enlarges.
fn shrink(w: usize, h: usize, px: &[u8], max: usize) -> (usize, usize, Vec<u8>) {
    let long = w.max(h);
    if long <= max {
        return (w, h, px.to_vec());
    }
    let (w2, h2) = ((w * max / long).max(1), (h * max / long).max(1));
    let mut out = Vec::with_capacity(w2 * h2 * 4);
    for y in 0..h2 {
        for x in 0..w2 {
            let (rows, cols) = (y * h / h2..(y + 1) * h / h2, x * w / w2..(x + 1) * w / w2);
            let cells = (rows.len() * cols.len()) as u64;
            let mut s = [0u64; 4];
            for v in rows {
                for u in cols.clone() {
                    let q = &px[(v * w + u) * 4..][..4];
                    let a = q[3] as u64;
                    (0..3).for_each(|k| s[k] += q[k] as u64 * a);
                    s[3] += a;
                }
            }
            (0..3).for_each(|k| out.push(s[k].checked_div(s[3]).unwrap_or(0) as u8));
            out.push((s[3] / cells) as u8);
        }
    }
    (w2, h2, out)
}

/// Placeholder picture: a shaded box with the print's footprint proportions.
fn box_png(n: usize, bbox: [f64; 4], color: &str) -> Vec<u8> {
    let c = color.trim_start_matches('#').get(..6).and_then(|c| u32::from_str_radix(c, 16).ok()).unwrap_or(0x888888);
    let rgb = [(c >> 16) as f64, (c >> 8 & 255) as f64, (c & 255) as f64];
    let (w, d) = ((bbox[2] - bbox[0]).abs().max(1.0), (bbox[3] - bbox[1]).abs().max(1.0));
    let m = w.max(d);
    let (w, d) = (w / m, d / m);
    // Isometric edge vectors in units of the image size.
    let k = 0.42;
    let (ax, ay) = ((k * 0.866 * w, k * 0.5 * w), (-k * 0.866 * d, k * 0.5 * d));
    let up = (0.0, -k * w.min(d).max(0.25));
    let (cx, cy) = (0.5 - (ax.0 + ay.0) / 2.0, 0.5 - (ax.1 + ay.1 + up.1) / 2.0);
    let inside = |a: (f64, f64), b: (f64, f64), u: f64, v: f64| {
        let det = a.0 * b.1 - a.1 * b.0;
        let (s, t) = ((u * b.1 - v * b.0) / det, (a.0 * v - a.1 * u) / det);
        (0.0..=1.0).contains(&s) && (0.0..=1.0).contains(&t)
    };
    let mut px = vec![0u8; n * n * 4];
    for (i, q) in px.chunks_mut(4).enumerate() {
        let (u, v) = (((i % n) as f64 + 0.5) / n as f64 - cx, ((i / n) as f64 + 0.5) / n as f64 - cy);
        let shade = if inside(ax, ay, u, v - up.1) {
            1.0
        } else if inside(ax, up, u - ay.0, v - ay.1) {
            0.8
        } else if inside(ay, up, u - ax.0, v - ax.1) {
            0.62
        } else {
            continue;
        };
        (0..3).for_each(|i| q[i] = ((rgb[i] * 0.85 + 30.0) * shade).min(255.0) as u8);
        q[3] = 255;
    }
    encode_png(n, n, &px)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(filaments: Vec<FilamentUse>) -> PlateMeta {
        PlateMeta {
            printer_model: "Bambu Lab P1S",
            nozzle: 0.4,
            bed_type: "Textured PEI Plate",
            time_s: 948.4,
            weight_g: 3.75,
            filaments,
            objects: vec!["cube <1> & \"co\"".into()],
            bbox: [118.0, 118.0, 138.0, 138.0],
            layers: 2,
            thumbnail_png: None,
        }
    }
    fn unzip(b: &[u8]) -> HashMap<String, Vec<u8>> {
        let mut z = zip::ZipArchive::new(Cursor::new(b)).unwrap();
        (0..z.len())
            .map(|i| {
                let mut f = z.by_index(i).unwrap();
                let mut v = vec![];
                f.read_to_end(&mut v).unwrap();
                (f.name().to_string(), v)
            })
            .collect()
    }

    #[test]
    fn package_contents() {
        let g = "; CONFIG_BLOCK_START\n; layer_height = 0.24\n; CONFIG_BLOCK_END\nT0\n; CHANGE_LAYER\nG1 X1 E.1\nT2\nG1 Y1 E.1\n; CHANGE_LAYER\nG1 X1 E.1\n";
        let f = |slot, color| FilamentUse { slot, kind: "PLA", color, mm: 1240.0, g: 2.0 };
        let m = unzip(&package(g, &meta(vec![f(1, "#00AE42"), f(3, "#FF0000")])).unwrap());
        let text = |k: &str| String::from_utf8(m[k].clone()).unwrap();
        assert_eq!(text("Metadata/plate_1.gcode"), g);
        assert_eq!(text("Metadata/plate_1.gcode.md5"), format!("{:X}", md5::compute(g)));
        let s = text("Metadata/slice_info.config");
        assert!(s.contains("key=\"printer_model_id\" value=\"C12\"") && s.contains("cube &lt;1&gt; &amp; &quot;co&quot;"));
        assert!(s.contains("filament_list=\"0 2\" layer_ranges=\"0 0\"") && s.contains("filament_list=\"2\" layer_ranges=\"1 1\""));
        let p: Value = serde_json::from_slice(&m["Metadata/project_settings.config"]).unwrap();
        assert_eq!(p["filament_colour"], json!(["#00AE42", "#FFFFFF", "#FF0000"]));
        assert_eq!(p["flush_volumes_matrix"].as_array().unwrap().len(), 9);
        assert_eq!(p["layer_height"], "0.24");
        assert_eq!(text("Metadata/filament_sequence.json"), r#"{"plate_1":{"sequence":[1,3]}}"#);
        for x in ["Metadata/slice_info.config", "Metadata/model_settings.config", "Metadata/_rels/model_settings.config.rels", "3D/3dmodel.model", "_rels/.rels", "[Content_Types].xml"] {
            let t = text(x);
            let mut r = quick_xml::Reader::from_str(&t);
            while !matches!(r.read_event().unwrap(), quick_xml::events::Event::Eof) {}
        }
    }
    #[test]
    fn png_round_trip_and_thumbnail_sizes() {
        let px: Vec<u8> = (0..16 * 8 * 4).map(|i| (i * 7) as u8).collect();
        assert_eq!(decode_png(&encode_png(16, 8, &px)).unwrap(), (16, 8, px));
        assert!(decode_png(b"\x89PNG\r\n\x1a\n\0\0").is_none());
        let m = unzip(&package("G1", &meta(vec![FilamentUse { slot: 1, kind: "PLA", color: "#2AA7DE", mm: 1.0, g: 1.0 }])).unwrap());
        assert_eq!(decode_png(&m["Metadata/plate_1.png"]).unwrap().0, 512);
        assert_eq!(decode_png(&m["Metadata/plate_1_small.png"]).unwrap().0, 128);
    }
    /// Writes `$SLICENP_3MF_OUT` from `$SLICENP_3MF_GCODE` for a check with Bambu Studio's command line.
    #[test]
    #[ignore]
    fn write_sample() {
        let var = |k| std::env::var(k).unwrap();
        let g = std::fs::read_to_string(var("SLICENP_3MF_GCODE")).unwrap();
        let model = var("SLICENP_3MF_MODEL");
        let mut m = meta(vec![FilamentUse { slot: 1, kind: "PLA", color: "#00AE42", mm: 6250.0, g: 18.95 }, FilamentUse { slot: 2, kind: "PETG", color: "#FF0000", mm: 3460.0, g: 10.48 }]);
        m.printer_model = &model;
        std::fs::write(var("SLICENP_3MF_OUT"), package(&g, &m).unwrap()).unwrap();
    }
}
