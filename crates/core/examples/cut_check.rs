//! Cuts a model file at several heights and reports whether the halves are closed.
//! `cargo run --release --example cut_check -- model.stl`
fn main() {
    let f = std::env::args().nth(1).expect("model file");
    let m = slicenp_core::mesh::load(&f, &std::fs::read(&f).unwrap()).unwrap().remove(0).mesh;
    let (lo, hi) = m.bounds();
    println!("input closed: {}", m.info().watertight);
    for k in 1..20 {
        let z = lo[2] + (hi[2] - lo[2]) * k as f64 / 20.0;
        match slicenp_core::cut::cut(&m, [0.0, 0.0, z], [0.2, 0.0, 1.0]) {
            Ok((a, b)) => println!("{z:.2}: closed {} {}, open {} non-manifold {}, volume error {:.4} %", a.info().watertight, b.info().watertight, a.info().open_edges, a.info().nonmanifold_edges, ((a.volume() + b.volume()) / m.volume() - 1.0) * 100.0),
            Err(e) => println!("{z:.2}: {e}"),
        }
    }
}
