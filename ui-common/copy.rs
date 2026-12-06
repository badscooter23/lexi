// Included by both apps' build.rs (`include!`): copy `ui-common/web` to the
// app's `frontend/common/` (gitignored), which Tauri serves and embeds with
// the rest of the frontend. A file is written only when it changed, and
// files no longer in `ui-common/web` are removed, so the copy is exact and a
// rebuild doesn't touch what's already right.

fn copy_ui_common() {
    use std::path::{Path, PathBuf};
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let from = manifest.join("../ui-common/web");
    let to = manifest.join("frontend/common");
    println!("cargo:rerun-if-changed={}", from.display());

    fn files(dir: &Path, base: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                files(&p, base, out);
            } else if let Ok(rel) = p.strip_prefix(base) {
                out.push(rel.to_path_buf());
            }
        }
    }
    let mut want = Vec::new();
    files(&from, &from, &mut want);
    assert!(
        !want.is_empty(),
        "ui-common/web is missing ({})",
        from.display()
    );
    for rel in &want {
        let src = std::fs::read(from.join(rel)).expect("read ui-common");
        let dst = to.join(rel);
        if std::fs::read(&dst).ok().as_deref() != Some(&src[..]) {
            std::fs::create_dir_all(dst.parent().unwrap()).expect("make frontend/common");
            std::fs::write(&dst, &src).expect("write frontend/common");
        }
    }
    let mut have = Vec::new();
    files(&to, &to, &mut have);
    for rel in have.iter().filter(|r| !want.contains(r)) {
        let _ = std::fs::remove_file(to.join(rel));
    }
}
