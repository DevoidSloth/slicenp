//! `slicenp packs build`: turns a slicer's profile folder into a pack file.

use slicenp_core::profiles::Pack;
use std::path::{Path, PathBuf};

const USAGE: &str = "Usage: slicenp packs build --from <profiles folder> --name <name> --license <id> --out <file.npack> [--source <url>]";

/// Arguments after `packs`.
pub fn run(args: &[String]) -> Result<(), String> {
    if args.first().map(String::as_str) != Some("build") {
        return Err(USAGE.into());
    }
    let (mut from, mut name, mut license, mut out, mut source) = (None, None, None, None, None);
    let mut it = args[1..].iter();
    while let Some(k) = it.next() {
        let slot = match k.as_str() {
            "--from" => &mut from,
            "--name" => &mut name,
            "--license" => &mut license,
            "--out" => &mut out,
            "--source" => &mut source,
            _ => return Err(format!("Unknown option '{k}'.\n{USAGE}")),
        };
        *slot = Some(it.next().ok_or_else(|| format!("{k} needs a value.\n{USAGE}"))?.clone());
    }
    let need = |v: Option<String>, k: &str| v.ok_or_else(|| format!("{k} is missing.\n{USAGE}"));
    let (from, name, license) = (need(from, "--from")?, need(name, "--name")?, need(license, "--license")?);
    let out = PathBuf::from(need(out, "--out")?);
    if out.extension().is_none_or(|e| e != "npack") {
        return Err("The output file must end in .npack.".into());
    }
    let source = source.unwrap_or_else(|| name.clone());
    let (pack, skipped) = Pack::from_dir(Path::new(&from), &name, &source, &license).map_err(|e| e.to_string())?;
    if let Some(d) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d).map_err(|e| format!("Could not create {}: {e}", d.display()))?;
    }
    // Written beside the target first, so a failed run never leaves a broken pack.
    let tmp = out.with_extension("npack.tmp");
    pack.save(&tmp).map_err(|e| format!("Could not write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &out).map_err(|e| format!("Could not write {}: {e}", out.display()))?;
    let count = |f: fn(&slicenp_core::profiles::Vendor) -> usize| pack.vendors.values().map(f).sum::<usize>();
    println!(
        "{}: {} vendors, {} machine, {} filament, {} process presets",
        out.display(),
        pack.vendors.len(),
        count(|v| v.machine.len()),
        count(|v| v.filament.len()),
        count(|v| v.process.len())
    );
    for s in skipped {
        eprintln!("Skipped unreadable file: {s}");
    }
    Ok(())
}
