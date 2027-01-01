use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

fn collect_files(base: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_files(base, &path, out);
        } else if path.is_file() {
            if let Ok(rel) = path.strip_prefix(base) {
                let rel_str = rel.to_string_lossy().replace('\\', "/");
                if let Ok(abs) = path.canonicalize() {
                    out.push((rel_str, abs));
                }
            }
        }
    }
}

fn main() {
    let web_dir = Path::new("../../out/web");
    println!("cargo:rerun-if-changed=../../out/web");
    println!("cargo:rerun-if-env-changed=MINT_REQUIRE_WEB_ASSETS");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let dest = out_dir.join("embedded_web.rs");
    let mut file = fs::File::create(&dest).expect("failed to create embedded_web.rs");

    let mut assets = Vec::new();
    if web_dir.is_dir() {
        collect_files(web_dir, web_dir, &mut assets);
    }
    // Release builds set this so a standalone binary can never ship without its UI.
    if env::var("MINT_REQUIRE_WEB_ASSETS").as_deref() == Ok("1")
        && !assets.iter().any(|(rel, _)| rel == "index-web.html")
    {
        panic!("out/web/index-web.html is missing; run `npm run build:web` first");
    }

    writeln!(
        file,
        "pub fn get_embedded_web_asset(path: &str) -> Option<&'static [u8]> {{"
    )
    .unwrap();
    if assets.is_empty() {
        writeln!(file, "    let _ = path;").unwrap();
        writeln!(file, "    None").unwrap();
    } else {
        writeln!(file, "    match path {{").unwrap();
        for (rel, abs) in &assets {
            println!("cargo:rerun-if-changed={}", abs.display());
            writeln!(
                file,
                "        {:?} => Some(include_bytes!({:?})),",
                rel,
                abs.to_string_lossy()
            )
            .unwrap();
        }
        writeln!(file, "        _ => None,").unwrap();
        writeln!(file, "    }}").unwrap();
    }
    writeln!(file, "}}").unwrap();
}
