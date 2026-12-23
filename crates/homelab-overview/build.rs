use std::path::Path;

fn main() {
    let dist = Path::new("../../frontend/dist");
    println!("cargo:rerun-if-changed=../../frontend/dist");
    if !dist.join("index.html").exists() {
        panic!(
            "Svelte frontend build not found at frontend/dist/index.html. \
             Build it first with: npm --prefix frontend ci && npm --prefix frontend run build"
        );
    }
}
