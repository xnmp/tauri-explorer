// Times Arke's own Windows operations on perf_ops' fixtures (#2444). Temporary.
use arke_platform::{types::{FileOp, OpOutcome, OpProgress}, windows::fileops};
use std::{fs, path::{Path, PathBuf}, sync::Arc, time::Instant};
fn bench<S>(name: &str, runs: usize, mut setup: impl FnMut() -> S, mut work: impl FnMut(S)) {
    let mut times: Vec<f64> = (0..runs).map(|_| { let s = setup(); let t = Instant::now(); work(s); t.elapsed().as_secs_f64() * 1000.0 }).collect();
    times.sort_by(f64::total_cmp);
    println!("{name}\t{:.2}\t{:.2}\t{runs}", times[runs / 2], times[0]);
}
fn flat(root: &Path, files: usize) -> PathBuf {
    let dir = root.join(format!("flat-{files}"));
    fs::create_dir_all(&dir).unwrap();
    for i in 0..files { fs::write(dir.join(format!("Entry_{:07}.{}", (i * 7919) % files, ["txt", "rs", "png"][i % 3])), b"").unwrap(); }
    dir
}
fn tree(at: &Path, packages: usize) -> PathBuf {
    for package in 0..packages { for inner in ["", "lib", "dist", "dist/esm", "dist/cjs", "src"] {
        let dir = at.join(format!("p{package:04}")).join(inner);
        fs::create_dir_all(&dir).unwrap();
        for i in 0..10 { fs::write(dir.join(format!("f{i}.js")), [b'x'; 2000]).unwrap(); }
    } }
    at.to_path_buf()
}
fn op(op: FileOp) {
    let progress = Arc::new(OpProgress::default());
    let (end, log) = fileops::run_on_sta(|| {
        let _com = fileops::Com::init().unwrap();
        (fileops::perform_tracked(&op, None, &progress).0, progress.log.paths())
    }).unwrap();
    assert!(matches!(end, Ok(OpOutcome::Done)), "{end:?}");
    eprintln!("arke ran: {log:?}");
}
fn main() {
    let parent = std::env::args().nth(1).map_or_else(std::env::temp_dir, PathBuf::from);
    let root = tempfile::Builder::new().prefix("explorer-perf-").tempdir_in(parent).unwrap();
    let root = root.path();
    println!("solid state\t{}", arke_platform::windows::fast_copy::solid_state_at(root));
    // On by default in the app.
    arke_platform::windows::fast_copy::set_enabled(true);
    let source = tree(&root.join("tree"), 334);
    let big = root.join("big.bin");
    fs::write(&big, vec![7u8; 1 << 30]).unwrap();
    let dest = root.join("into");
    let clear = || { let _ = fs::remove_dir_all(&dest); fs::create_dir(&dest).unwrap(); };
    let copy = |from: &Path| op(FileOp::Copy { sources: vec![from.to_path_buf()], dest: dest.clone() });
    bench("copy tree 20k files", 7, clear, |()| copy(&source));
    clear();
    bench("copy one 1 GiB file", 7, clear, |()| copy(&big));
    clear();
    let gone = |p: PathBuf| op(FileOp::Delete { paths: vec![p], recycle: false });
    bench("delete tree 20k files", 7, || tree(&root.join("doomed"), 334), gone);
    bench("delete flat folder 20k files", 7, || flat(root, 20_000), gone);
    bench("delete tree 60 files", 31, || tree(&root.join("small"), 1), gone);
}
