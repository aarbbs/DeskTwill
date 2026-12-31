//! Opt-in, isolated GPUI benchmark. One test process per photo.
use super::*;
use std::path::PathBuf;
use windows_sys::Win32::System::{
    ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
    Threading::GetCurrentProcess,
};

#[derive(Default)]
struct Trace {
    states: Vec<(Instant, f32, [f32; 2], bool)>,
    error: Option<String>,
}
static SHOT: AtomicU32 = AtomicU32::new(0);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static TRACE: Mutex<Option<Trace>> = Mutex::new(None);

pub(in crate::ui) fn frame(
    w: &gpui::Window,
    zoom: f32,
    pan: [f32; 2],
    shown: bool,
    ready: bool,
    error: Option<&str>,
) {
    if !ACTIVE.load(Ordering::Relaxed) {
        return;
    }
    if let Some(e) = error {
        TRACE.lock().unwrap().as_mut().unwrap().error = Some(e.to_owned());
    }
    if shown {
        w.on_next_frame(move |w, _| {
            let shot = SHOT.load(Ordering::SeqCst);
            if ready && ((shot == 1 && zoom == 1.0) || (shot == 2 && zoom < 1.0)) {
                let sample = PathBuf::from(std::env::var_os("DESKTWILL_VIEWER_SAMPLE").unwrap());
                let stem = sample.file_stem().unwrap().to_string_lossy();
                w.render_to_image()
                    .unwrap()
                    .save(format!(".local/previews/bench-{stem}-{shot}.png"))
                    .unwrap();
                SHOT.store(0, Ordering::SeqCst);
            }
            let mut trace = TRACE.lock().unwrap();
            let states = &mut trace.as_mut().unwrap().states;
            if states
                .last()
                .is_none_or(|s| (s.1, s.2, s.3) != (zoom, pan, ready))
            {
                states.push((Instant::now(), zoom, pan, ready));
            }
        });
    }
}

fn memory() -> (usize, usize) {
    let mut info = PROCESS_MEMORY_COUNTERS_EX::default();
    let n = size_of_val(&info) as u32;
    unsafe {
        assert_ne!(
            K32GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut info).cast(), n),
            0
        );
    }
    (info.PrivateUsage, info.PeakWorkingSetSize)
}

#[track_caller]
fn wait_for(require: impl Fn(f32, bool) -> bool) -> Result<Instant, String> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(40) {
        {
            let guard = TRACE.lock().unwrap();
            let trace = guard.as_ref().unwrap();
            if let Some(e) = &trace.error {
                return Err(e.clone());
            }
            if let Some(&(t, z, _, r)) = trace.states.last()
                && require(z, r)
            {
                return Ok(t);
            }
        }
        pause(1);
    }
    let last = TRACE
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .states
        .last()
        .copied();
    panic!(
        "timed out waiting for viewer, last={last:?}, width={}",
        VIEWER_WIDTH.load(Ordering::SeqCst)
    );
}

fn gesture(h: HWND, pan: bool) {
    let t0 = Instant::now();
    if pan {
        mouse(h, WM_LBUTTONDOWN, 540, 380);
    }
    for i in 0..120_i32 {
        if pan {
            let x = 540 + 7 * (30 - (i % 60 - 30).abs());
            let y = 365 + i;
            unsafe {
                assert_ne!(
                    PostMessageW(h, WM_MOUSEMOVE, 1, (x | (y << 16)) as isize),
                    0
                );
            }
        } else {
            key(
                h,
                if i % 12 < 6 {
                    VK_OEM_MINUS
                } else {
                    VK_OEM_PLUS
                },
            );
        }
        let due = t0 + Duration::from_nanos((i + 1) as u64 * 1_000_000_000 / 120);
        thread::sleep(due.saturating_duration_since(Instant::now()));
    }
    if pan {
        mouse(h, WM_LBUTTONUP, 547, 484);
    }
    pause(180);
    let guard = TRACE.lock().unwrap();
    let mut last = None;
    let mut time = t0;
    let mut gaps = Vec::new();
    for &(t, z, p, _) in &guard.as_ref().unwrap().states {
        if t >= t0 && last != Some((z, p)) {
            gaps.push((t - time).as_micros());
            time = t;
        }
        last = Some((z, p));
    }
    gaps.sort_unstable();
    let n = gaps.len();
    assert!(n > 4, "missing gesture pan={pan}, states={n}");
    println!(
        "GESTURE pan={pan} frames={n} p50_us={} p95_us={} max_us={}",
        gaps[n / 2],
        gaps[n * 95 / 100],
        gaps[n - 1]
    );
}

fn run(h: HWND, path: PathBuf) {
    resize_launcher(h, 96, 1280, 864);
    pause(450);
    let (initial, base_peak) = memory();
    *TRACE.lock().unwrap() = Some(Trace::default());
    ACTIVE.store(true, Ordering::Relaxed);
    let t = Instant::now();
    assert!(desktop::send_image(h, &path));
    let Ok(first) = wait_for(|_, _| true) else {
        let error = TRACE.lock().unwrap().as_ref().unwrap().error.clone();
        println!(
            "VIEWER-REJECTED file={:?} error={error:?}",
            path.file_name().unwrap()
        );
        panic!("Benchmark image could not be opened");
    };
    eprintln!("Viewer first frame {:?}", first - t);
    let fit = wait_for(|_, ready| ready).unwrap();
    eprintln!("Viewer fit {:?}", fit - t);
    let open_mem = memory();
    let zoom = Instant::now();
    key(h, VK_1);
    let detail = wait_for(|z, r| z == 1.0 && r).unwrap();
    println!(
        "VIEWER-OPEN file={:?} first_us={} fit_us={} detail_us={} initial={initial} initial_peak={base_peak} fit_private={} fit_peak={}",
        path.file_name().unwrap(),
        (first - t).as_micros(),
        (fit - t).as_micros(),
        (detail - zoom).as_micros(),
        open_mem.0,
        open_mem.1
    );
    gesture(h, true);
    gesture(h, false);
    key(h, VK_1);
    pause(80);
    wait_for(|z, r| z == 1.0 && r).unwrap();
    let (private, peak) = memory();
    println!("VIEWER-MEM private={private} peak_working_set={peak}");
    // Capture only these test frames, after completing the measurements.
    for (id, keycode) in [(2, VK_0), (1, VK_1)] {
        SHOT.store(id, Ordering::SeqCst);
        key(h, keycode);
        for _ in 0..500 {
            if SHOT.load(Ordering::SeqCst) == 0 {
                break;
            }
            pause(10);
        }
        assert_eq!(SHOT.load(Ordering::SeqCst), 0, "no frame for {id}");
    }
    if path.file_name().is_some_and(|n| n == "earth.jpg") {
        crate::viewer::edit::check_large_export(&path).unwrap();
        println!("EXPORT peak_working_set={}", memory().1);
    }
}

#[test]
#[ignore = "build.ps1 -ViewerBenchmark, isolated desktop only"]
fn large_files() {
    let file = PathBuf::from(std::env::var_os("DESKTWILL_VIEWER_SAMPLE").unwrap());
    let settings = tempfile::tempdir().unwrap();
    let db = crate::store::Store::open(settings.path()).unwrap();
    options::Options {
        onboarded: true,
        viewer_defaults_seen: true,
        plugins: [(String::from("viewer"), true)].into(),
        closing: options::Closing::Exit,
        manual_only: true,
        ..Default::default()
    }
    .save(&db)
    .unwrap();
    drop(db);
    let driver = thread::spawn(move || {
        let h = wait(desktop::pictures::TITLE);
        let result = std::panic::catch_unwind(|| run(h, file));
        unsafe {
            PostMessageW(h, WM_CLOSE, 0, 0);
        }
        result
    });
    launch(
        Services {
            capture: synthetic,
            recover,
            publish: sink,
            on_window: |_, _, _| Box::new(()),
        },
        Some(settings.path().to_owned()),
    );
    driver.join().unwrap().unwrap();
}
