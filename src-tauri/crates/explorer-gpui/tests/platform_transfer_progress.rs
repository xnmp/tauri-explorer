//! A folder copy through the shell's transfer path moves the jobs panel's
//! progress while the folder copies (#2086/#2106): the platform's copy
//! session reports the folder's tree size, and `Jobs::apply` turns each
//! event into the percentage the panel draws.

use std::fs;
use std::sync::{Arc, Mutex};

use explorer_gpui::domain::wire;
use explorer_gpui::model::jobs::{JobKind, Jobs};
use explorer_gpui::model::mutations::{self, Control, Event, Mutations, Transfer, TransferMode};
use explorer_platform::lifetime::Owner;
use futures::executor::block_on;

const CLIENT: u64 = 1;

#[test]
fn a_folder_copy_advances_the_job_before_it_completes() {
    let dir = tempfile::tempdir().unwrap();
    let root = explorer_gpui::domain::wire::canonicalize(dir.path()).unwrap();
    let source = root.join("folder");
    let destination = root.join("destination");
    fs::create_dir_all(source.join("nested")).unwrap();
    fs::create_dir(&destination).unwrap();
    // Long enough that the size, counted while it copies, lands well before
    // the end: a 5 MB copy could finish first.
    fs::write(source.join("a.bin"), vec![1; 128 << 20]).unwrap();
    fs::write(source.join("nested/b.bin"), vec![2; 2 * 1_024 * 1_024]).unwrap();

    let runtime = mutations::runtime(root.join(".recovery"), false, Arc::new(|_| {}));
    let mutations = Mutations::new(runtime);
    mutations.register(CLIENT);
    let seen: Arc<Mutex<Vec<Event>>> = Arc::default();
    let log = seen.clone();
    let work = mutations.transfer(
        CLIENT,
        Transfer {
            mode: TransferMode::Copy,
            sources: vec![wire::to_wire(&source)],
            destination: wire::to_wire(&destination),
            shared: false,
        },
        Arc::new(Control::new(Owner::default())),
        move |event| {
            log.lock().unwrap().push(event);
            true
        },
    );
    block_on(work).result.expect("the copy ran");
    assert_eq!(
        fs::metadata(destination.join("folder/a.bin"))
            .unwrap()
            .len(),
        128 << 20
    );

    // Replay the session's events into a job as the shell's handler does,
    // reading the percentage the panel would draw after each one.
    let mut jobs = Jobs::default();
    let id = jobs.start(JobKind::Copy, "folder".into(), None, 0);
    let mut percents = vec![];
    for event in seen.lock().unwrap().iter() {
        jobs.apply(id, 1, event);
        percents.push((
            matches!(event, Event::Completed { .. }),
            jobs.all()[0].percent,
        ));
    }
    let before_done: Vec<f32> = percents
        .iter()
        .take_while(|(completed, _)| !completed)
        .filter_map(|(_, p)| *p)
        .collect();
    assert!(
        before_done.iter().any(|p| *p > 0. && *p < 100.),
        "progress moved before the folder completed: {before_done:?}"
    );
    assert_eq!(percents.last().unwrap().1, Some(100.));
}
