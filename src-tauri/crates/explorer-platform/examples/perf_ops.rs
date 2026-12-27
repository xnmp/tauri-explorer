//! Times the shared backend's hot paths, to compare builds (#2433):
//!
//! `cargo run --release -p explorer-platform --example perf_ops -- [ROOT] [FILTER]`
//!
//! ROOT (default: the system temp folder) picks the filesystem. FILTER is a
//! group (`listing`, `operations`, `thumbnails`, `search`), of which only the
//! fixtures are then made, or part of a name. Each line is
//! `name<TAB>median ms<TAB>min ms<TAB>runs`; caches are warm.
use explorer_core::{DirArena, OsVfs, PaneModel, ScanOptions, SortSpec, Vfs};
use std::fs;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

struct Bench {
    filter: String,
}

impl Bench {
    /// Times `work` on what `setup` makes for each run; dropping what it
    /// returns is not timed.
    fn run<S, T>(
        &self,
        name: &str,
        runs: usize,
        mut setup: impl FnMut() -> S,
        mut work: impl FnMut(S) -> T,
    ) {
        if !name.contains(&self.filter) {
            return;
        }
        let mut times: Vec<f64> = (0..runs)
            .map(|_| {
                let input = setup();
                let started = Instant::now();
                let output = black_box(work(input));
                let elapsed = started.elapsed().as_secs_f64() * 1000.0;
                drop(output);
                elapsed
            })
            .collect();
        times.sort_by(f64::total_cmp);
        println!("{name}\t{:.2}\t{:.2}\t{runs}", times[runs / 2], times[0]);
    }
}

fn flat(root: &Path, files: usize) -> PathBuf {
    let dir = root.join(format!("flat-{files}"));
    fs::create_dir_all(&dir).unwrap();
    for i in 0..files {
        let name = format!(
            "Entry_{:07}.{}",
            (i * 7919) % files,
            ["txt", "rs", "png"][i % 3]
        );
        fs::write(dir.join(name), b"").unwrap();
    }
    dir
}

/// A `node_modules`-like tree: `packages` × 6 folders of 10 small files.
fn tree(at: &Path, packages: usize) -> PathBuf {
    for package in 0..packages {
        for inner in ["", "lib", "dist", "dist/esm", "dist/cjs", "src"] {
            let dir = at.join(format!("p{package:04}")).join(inner);
            fs::create_dir_all(&dir).unwrap();
            for i in 0..10 {
                fs::write(dir.join(format!("f{i}.js")), [b'x'; 2000]).unwrap();
            }
        }
    }
    at.to_path_buf()
}

fn scan(dir: &Path) -> Arc<DirArena> {
    let path = explorer_core::wire_path::encode_path(dir).into_owned();
    Arc::new(OsVfs.scan_dir(&path, &ScanOptions::default()).unwrap().0)
}

fn model(arena: &Arc<DirArena>) -> PaneModel {
    PaneModel::new(Arc::clone(arena), SortSpec::default(), false, String::new())
}

fn listing(bench: &Bench, root: &Path) {
    const FILES: usize = 100_000;
    let dir = flat(root, FILES);
    bench.run("scan 100k", 15, || (), |()| scan(&dir));
    bench.run("sort fresh listing 100k", 15, || scan(&dir), |a| model(&a));
}

#[cfg(unix)]
fn operations(bench: &Bench, root: &Path) {
    use explorer_platform::files::{anchored_copy, file_identity, native_directory::Directory};
    use explorer_platform::progress::ProgressTracker;
    use std::ffi::OsStr;

    let source = tree(&root.join("tree"), 334);
    let big = root.join("big.bin");
    fs::write(&big, vec![7u8; 1 << 30]).unwrap();
    let copy = |from: &Path, to: &str| {
        let parent = Directory::open(root).unwrap();
        let name = from.file_name().unwrap();
        let expected = file_identity::version_at(&parent, name).unwrap();
        let mut tracker = ProgressTracker::new(None, "", "", 0, 0, None);
        anchored_copy::copy_entry_buffered(
            &parent,
            name,
            &parent,
            OsStr::new(to),
            from,
            &expected,
            &mut tracker,
        )
        .unwrap();
    };
    let clear = || {
        let _ = fs::remove_dir_all(root.join("copied"));
        let _ = fs::remove_file(root.join("copied"));
    };
    bench.run("copy tree 20k files", 7, clear, |()| {
        copy(&source, "copied")
    });
    clear();
    bench.run("copy one 1 GiB file", 7, clear, |()| copy(&big, "copied"));
    clear();
    bench.run(
        "delete tree 20k files",
        7,
        || tree(&root.join("doomed"), 334),
        |p| explorer_platform::files::permanent_delete::delete(&p).unwrap(),
    );
    bench.run(
        "delete flat folder 20k files",
        7,
        || flat(root, 20_000),
        |p| explorer_platform::files::permanent_delete::delete(&p).unwrap(),
    );
}

/// As the app runs them: a copy is a session that also counts the folder's size.
#[cfg(windows)]
fn operations(bench: &Bench, root: &Path) {
    use explorer_core::wire_path::encode_path;
    use explorer_platform::{
        files::copy_session::{self, Control, ItemOutcome, NativeWork, Request},
        lifetime::Owner,
    };

    let source = tree(&root.join("tree"), 334);
    let big = root.join("big.bin");
    fs::write(&big, vec![7u8; 1 << 30]).unwrap();
    let into = root.join("into");
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let copy = |from: &Path| {
        let request = Request::new(
            vec![encode_path(from).into_owned()],
            encode_path(&into).into_owned(),
        )
        .unwrap();
        let control = Arc::new(Control::new(Owner::default()));
        let work = NativeWork { job_id: 1 };
        let outcome = runtime.block_on(copy_session::run(request, control, work, |_| true));
        let copied = matches!(outcome.items[..], [ItemOutcome::Succeeded { .. }]);
        assert!(copied, "{:?}", outcome.items);
    };
    let clear = || {
        let _ = fs::remove_dir_all(&into);
        fs::create_dir(&into).unwrap();
    };
    let delete = |path: PathBuf| explorer_platform::files::permanent_delete::delete(&path).unwrap();
    bench.run("copy tree 20k files", 7, clear, |()| copy(&source));
    clear();
    bench.run("copy one 1 GiB file", 7, clear, |()| copy(&big));
    clear();
    let doomed = || tree(&root.join("doomed"), 334);
    bench.run("delete tree 20k files", 7, doomed, delete);
    let flat = || flat(root, 20_000);
    bench.run("delete flat folder 20k files", 7, flat, delete);
    let small = || tree(&root.join("small"), 1);
    bench.run("delete tree 60 files", 31, small, delete);
}

/// `jpeg` with `preview` in an EXIF block, as cameras write it: TIFF header,
/// an empty first directory, then the thumbnail's directory (IFD1).
fn with_exif_preview(jpeg: &[u8], preview: &[u8]) -> Vec<u8> {
    let entry = |tag: u16, value: u32| {
        let mut e = Vec::new();
        e.extend(tag.to_le_bytes());
        e.extend(4u16.to_le_bytes());
        e.extend(1u32.to_le_bytes());
        e.extend(value.to_le_bytes());
        e
    };
    let mut tiff = b"II*\0\x08\0\0\0".to_vec();
    tiff.extend(0u16.to_le_bytes());
    tiff.extend(14u32.to_le_bytes());
    tiff.extend(2u16.to_le_bytes());
    tiff.extend(entry(0x0201, 44));
    tiff.extend(entry(0x0202, preview.len() as u32));
    tiff.extend(0u32.to_le_bytes());
    tiff.extend(preview);
    let mut out = jpeg[..2].to_vec();
    out.extend([0xFF, 0xE1]);
    out.extend((tiff.len() as u16 + 8).to_be_bytes());
    out.extend(b"Exif\0\0");
    out.extend(tiff);
    out.extend(&jpeg[2..]);
    out
}

fn thumbnails(bench: &Bench, root: &Path) {
    let mut seed = 1u32;
    let photo = image::RgbImage::from_fn(6000, 4000, |x, y| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let noise = (seed >> 28) as u8;
        image::Rgb([(x / 24) as u8 ^ noise, (y / 16) as u8, noise * 8])
    });
    let encode = |image: &image::RgbImage| {
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90)
            .encode_image(image)
            .unwrap();
        jpeg
    };
    let preview = encode(&image::imageops::thumbnail(&photo, 160, 107));
    let jpeg = with_exif_preview(&encode(&photo), &preview);
    for size in [96, 320] {
        let mut n = 0;
        bench.run(
            &format!("thumbnail 24 MP photo at {size}"),
            9,
            || {
                n += 1;
                let path = root.join(format!("photo-{size}-{n}.jpg"));
                fs::write(&path, &jpeg).unwrap();
                explorer_core::wire_path::encode_path(&path).into_owned()
            },
            |path| {
                let made =
                    explorer_platform::thumbnails::get_thumbnail_data(path, Some(size), None);
                tokio::runtime::Builder::new_current_thread()
                    .build()
                    .unwrap()
                    .block_on(made)
                    .unwrap()
            },
        );
    }
}

/// A Quick Open keystroke over a listing that is already cached.
fn search(bench: &Bench, root: &Path) {
    use explorer_platform::search::{fuzzy_search_sync, SearchCacheCoverage};
    struct Covered;
    impl SearchCacheCoverage for Covered {
        fn ensure_watched(&self, _: &Path) -> bool {
            true
        }
        fn ensure_watched_cancellable(
            &self,
            _: &Path,
            _: Arc<std::sync::atomic::AtomicBool>,
        ) -> bool {
            true
        }
        fn is_watched(&self, _: &Path) -> bool {
            true
        }
    }
    let dir = tree(&root.join("searched"), 1_500);
    let path = explorer_core::wire_path::encode_path(&dir).into_owned();
    let find = |query: &str| {
        fuzzy_search_sync(query.into(), path.clone(), 50, None, &Covered)
            .unwrap()
            .results
            .len()
    };
    find("f1");
    for query in ["f1", "cjs/f7", "zzzz"] {
        bench.run(
            &format!("search {query:?} in 90k cached files"),
            15,
            || (),
            |()| find(query),
        );
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let parent = args.next().map_or_else(std::env::temp_dir, PathBuf::from);
    let mut bench = Bench {
        filter: args.next().unwrap_or_default(),
    };
    let root = tempfile::Builder::new()
        .prefix("explorer-perf-")
        .tempdir_in(parent)
        .unwrap();
    // The thumbnail cache is written here, never in the user's.
    std::env::set_var("XDG_CACHE_HOME", root.path().join("cache"));
    type Group = fn(&Bench, &Path);
    let groups = [
        ("listing", listing as Group),
        ("operations", operations),
        ("thumbnails", thumbnails),
        ("search", search),
    ];
    match groups.iter().find(|(name, _)| *name == bench.filter) {
        Some((_, group)) => {
            bench.filter.clear();
            group(&bench, root.path());
        }
        None => groups
            .iter()
            .for_each(|(_, group)| group(&bench, root.path())),
    }
}
