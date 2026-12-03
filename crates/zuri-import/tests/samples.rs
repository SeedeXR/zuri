//! The owner's real Rive and Lottie files (`sample_files/`, in Git LFS; credited in
//! `sample_files/CREDITS.md`): each imports, builds, loads, plays and draws, and what each
//! leaves out is what `sample_files/<name>.notes` records. An importer that brings more in,
//! or loses something, changes that list: run with `ZURI_BLESS=1` to write it again, and
//! read the difference. Without Git LFS the files are pointers: the test says so and passes,
//! unless `ZURI_SAMPLES=1` (CI) asks for them.

use std::path::{Path, PathBuf};
use zuri_core::{File, Fit, Instance, Raster};

#[test]
fn the_sample_files_come_in() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../sample_files");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
    let kind = |f: &PathBuf, of: &[&str]| f.extension().and_then(|e| e.to_str()).is_some_and(|e| of.iter().any(|k| e.eq_ignore_ascii_case(k)));
    // (A list of what one leaves out, with no file beside it, is one left behind.)
    let stems = |of: &[&str]| files.iter().filter(|f| kind(f, of)).map(|f| f.file_stem().unwrap().to_os_string()).collect::<Vec<_>>();
    let (samples, lists) = (stems(&["riv", "lottie"]), stems(&["notes"]));
    let orphans: Vec<_> = lists.iter().filter(|list| !samples.contains(list)).collect();
    assert!(orphans.is_empty(), "notes of no sample file: {orphans:?}");
    files.retain(|f| kind(f, &["riv", "lottie"]));
    files.sort();
    assert!(!files.is_empty(), "no sample files in {}", dir.display());
    let set = |name: &str| std::env::var(name).as_deref() == Ok("1");
    let (bless, required) = (set("ZURI_BLESS"), set("ZURI_SAMPLES"));
    let mut failed = Vec::new();
    for file in &files {
        let name = file.file_stem().unwrap().to_string_lossy().to_string();
        let bytes = std::fs::read(file).unwrap();
        if bytes.starts_with(b"version https://git-lfs") {
            assert!(!required, "{name} is a Git LFS pointer: run `git lfs pull`");
            eprintln!("skipped {name}: a Git LFS pointer (run `git lfs pull`)");
            continue;
        }
        let (source, notes) = zuri_import::import_with_notes(file).unwrap_or_else(|e| panic!("{name}: {e}"));
        let built = zuri_import::build(&source, Path::new(".")).unwrap_or_else(|e| panic!("{name}: {e}"));
        let loaded = File::load(&built).unwrap_or_else(|e| panic!("{name}: {e}"));
        // Each artboard plays two seconds of what it plays first; the first is then drawn
        // small (to see that it draws, not how: a hundredth of it at least is covered).
        for artboard in 0..loaded.artboards.len() {
            let mut inst = Instance::new(&loaded, artboard).unwrap();
            inst.autoplay();
            for _ in 0..120 {
                inst.advance(1.0 / 60.0);
            }
            if artboard == 0 {
                let (w, h) = (160, 120);
                let mut px = vec![0u8; w * h * 4];
                let view = inst.fit(Fit::Contain, 0.5, 0.5, w as f32, h as f32);
                inst.render(&mut Raster::default(), &mut px, w as u32, h as u32, view);
                let covered = px.chunks(4).filter(|p| p[3] > 0).count();
                assert!(covered * 100 >= w * h, "{name}: {covered} of {} pixels drawn", w * h);
            }
        }
        // What it leaves out, as recorded.
        let said = notes.join("\n") + "\n";
        let notes_file = dir.join(format!("{name}.notes"));
        if bless {
            std::fs::write(&notes_file, &said).unwrap();
        } else if std::fs::read_to_string(&notes_file).ok().as_deref() != Some(said.as_str()) {
            failed.push(format!("{name}: what it leaves out is not what {} records:\n{said}", notes_file.display()));
        }
    }
    assert!(failed.is_empty(), "{}\n(ZURI_BLESS=1 writes them again)", failed.join("\n"));
}
