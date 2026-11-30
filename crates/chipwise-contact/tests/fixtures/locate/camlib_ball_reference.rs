use std::io;

use camlib::surface::{SurfaceMesh, SurfaceWork};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mesh: SurfaceMesh = serde_json::from_reader(io::stdin().lock())?;
    let origin = [-60.0, -45.0, 0.0];
    let (nx, ny) = (61, 46);
    let step = 2.0;
    let (t_min, t_max) = (-10.0, 45.0);
    let radius = 3.0;
    let prepared = mesh.prepare(t_min, 1e-9, &|| false)?;
    let mut work = SurfaceWork::default();
    let mut tip_z = Vec::with_capacity(nx * ny);
    for row in 0..ny {
        for column in 0..nx {
            let xy = [
                origin[0] + column as f64 * step,
                origin[1] + row as f64 * step,
            ];
            let contact = prepared.contact(xy, radius, &mut work, &|| false)?;
            tip_z.push(if contact.on_base() {
                None
            } else {
                let tip = contact.center_z - radius;
                assert!((t_min..=t_max).contains(&tip));
                Some(tip)
            });
        }
    }
    println!(
        "{}",
        serde_json::json!({
            "origin": origin,
            "nx": nx,
            "ny": ny,
            "step": step,
            "t_min": t_min,
            "t_max": t_max,
            "radius": radius,
            "tip_z": tip_z,
        })
    );
    Ok(())
}
