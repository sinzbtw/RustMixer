//! Instrument only the test executable. No allocator hooks in normal builds.
use rustmixer_lab::mix::{ClockMode, Mixer};
use rustmixer_lab::strip::{Edit, Strip};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    hint::black_box,
};

thread_local! {
    // Const TLS and Copy state keep this hook independent of the allocator.
    static OPERATIONS: Cell<Option<usize>> = const { Cell::new(None) };
}

struct CountHeap;

fn observe() {
    let _ = OPERATIONS.try_with(|slot| {
        if let Some(n) = slot.get() {
            slot.set(Some(n.saturating_add(1)));
        }
    });
}

// SAFETY: Each method forwards the original pointer, alignment and size once
// to System. Accounting never accesses the allocation or changes its lifetime.
unsafe impl GlobalAlloc for CountHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        observe();
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        observe();
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        observe();
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        observe();
        unsafe { System.realloc(ptr, layout, size) }
    }
}

#[global_allocator]
static HEAP: CountHeap = CountHeap;

#[test]
fn prepared_converters_run_without_heap_traffic() {
    let mut m = Mixer::with_clocks(
        &[256; 3],
        2,
        &[44100, 47999, 48000],
        48000,
        ClockMode::FirstInput,
    )
    .unwrap();
    let mut out = [0.; 640];
    let mut previous = 0;
    OPERATIONS.with(|slot| {
        slot.set(Some(0));
        for i in 0..1000 {
            m.apply_strips(&[250, 250, 250, 0, 400, i], 240).unwrap();
            m.enqueue(0, Some(&[0.25; 147]), 1, 147).unwrap();
            let n = ((i as usize + 1) * 47999).div_ceil(300);
            let frames = n - previous;
            m.enqueue(1, Some(&[0.125; 320][..frames * 2]), 2, frames)
                .unwrap();
            previous = n;
            m.enqueue(2, None, 2, 160).unwrap();
            assert_eq!(m.ready_frames(), 160);
            m.render_all(&mut out).unwrap();
            black_box(&out);
        }
        assert_eq!(slot.take(), Some(0));
    });
    assert_eq!(m.stats.missed + m.stats.discarded, 0);
}

#[test]
fn prepared_path_keeps_heap_quiet_across_wraps_and_xruns() {
    let mut mixer = Mixer::with_buses(&[513, 513], 3).unwrap();
    let mono = [0.25; 480];
    let stereo = [0.125; 960];
    let mut out = [0.; 960];

    OPERATIONS.with(|slot| {
        slot.set(Some(0));
        drop(black_box(Box::new(1u32)));
        assert_eq!(slot.replace(Some(0)), Some(2));

        for n in 0..4096 {
            let frames = [1, 127, 128, 129, 480][n % 5];
            let a = Strip::new((n % 1001) as u32)
                .unwrap()
                .edit(Edit::Solo(n % 11 == 0))
                .unwrap()
                .edit(Edit::Balance((n % 2001) as i32 - 1000))
                .unwrap();
            let b = Strip::new(500)
                .unwrap()
                .edit(Edit::Mute(n % 3 == 0))
                .unwrap()
                .edit(Edit::PreFader((n % 4) as u32, n % 3 == 0))
                .unwrap()
                .edit(Edit::Route(2, n % 7 == 0))
                .unwrap();
            mixer
                .apply_mix(
                    &[
                        a.word(),
                        b.word(),
                        b.word(),
                        a.word(),
                        0,
                        a.word(),
                        1000,
                        1024 + 500,
                        (n % 1001) as u32,
                    ],
                    240,
                )
                .unwrap();
            mixer.enqueue(0, Some(&mono[..frames]), 1, frames).unwrap();
            let packet = (n % 7 != 0).then_some(&stereo[..frames * 2]);
            mixer.enqueue(1, packet, 2, frames).unwrap();
            if n % 11 == 0 {
                mixer.enqueue(0, None, 1, 513).unwrap();
            }
            if n % 13 != 0 {
                assert!(mixer.ready_frames() >= frames);
                mixer.render(&mut out[..frames * 2]).unwrap();
                black_box(&out);
            }
        }
        mixer.render(&mut out).unwrap();
        mixer.render(&mut out).unwrap();
        assert_eq!(slot.take(), Some(0));
    });
    assert!(mixer.stats.discarded > 0 && mixer.stats.missed > 0);
}

#[test]
#[ignore = "Requires explicitly selected local loopback endpoints"]
fn local_wasapi_service_memory() {
    check_service_memory(1, None, false, 0, false);
}

#[test]
#[ignore = "Two selected WASAPI loopbacks with two muted auxiliary sends per input"]
fn local_aux_service_memory() {
    check_service_memory(3, None, false, 0, false);
}

#[test]
#[ignore = "Two explicitly selected 48 kHz loopbacks analyzed at 44.1 kHz"]
fn local_converted_service_memory() {
    check_service_memory(3, Some(44100), false, 0, false);
}

#[test]
#[ignore = "Two explicitly selected 48 kHz loopbacks with input 0 as reference"]
fn local_follow_service_memory() {
    check_service_memory(3, Some(44100), true, 0, false);
}

#[test]
#[ignore = "Two explicit 48 kHz loopbacks and exclusive access to this test PID's IPC server"]
fn local_live_bus_patches() {
    check_service_memory(3, None, false, 1000, false);
}

#[test]
#[ignore = "Two explicit 48 kHz loopbacks and exclusive access to this test PID's IPC server"]
fn local_live_bus_resize() {
    check_service_memory(3, None, false, 1000, true);
}

fn exercise_routing(control: &rustmixer_lab::control::Control, edits: u32, resize: bool) {
    use rustmixer_lab::control::{Request, Snapshot, send};
    use std::{
        process,
        sync::atomic::Ordering::{Acquire, Release},
        thread::sleep,
        time::{Duration, Instant},
    };
    let deadline = Instant::now() + Duration::from_secs(85);
    let wait = || {
        assert!(
            !control.stop.load(Acquire) && Instant::now() < deadline,
            "Service stopped or timed out before the requested revision"
        );
        sleep(Duration::from_millis(2));
    };
    while control.frames.load(Acquire) == 0 {
        wait();
    }
    let initial = control.frames.load(Acquire);
    let mut busy = 0;
    for i in 1..=edits {
        let enabled = i % 2 == 1;
        let id = 3 + (i - 1) / 2;
        let request = match (resize, enabled) {
            (true, true) => Request::AddBus,
            (true, false) => Request::RemoveBus(id),
            _ => Request::Feed(2, 0, Some(enabled)),
        };
        let reply = loop {
            match send(process::id(), request) {
                Ok(raw) => break Snapshot::parse(&raw).unwrap(),
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    busy += 1;
                    wait();
                }
                Err(err) => panic!("Routing IPC failed on edit {i}: {err}"),
            }
        };
        assert_eq!(reply.revision, i);
        if resize {
            assert_eq!(reply.buses, 3 + u32::from(enabled));
            assert_eq!(reply.bus, if enabled { id } else { 0 });
            if enabled {
                assert!(reply.strips.iter().all(|s| s.muted()));
            }
        } else {
            assert_eq!((reply.bus, reply.feed), (2, Some((0, enabled))));
        }
        while control.applied.load(Acquire) != i {
            wait();
        }
    }
    // Applied means first block. Observe more than one ramp of subsequent audio.
    let end = control.frames.load(Acquire);
    while control.frames.load(Acquire) < end + 480 {
        wait();
    }
    println!(
        "edits={edits} retries_during_fade={busy} graph_frames={}",
        control.frames.load(Acquire) - initial
    );
    control.stop.store(true, Release);
}

fn check_service_memory(
    buses: usize,
    analysis: Option<u32>,
    sync_clocks: bool,
    edits: u32,
    resize: bool,
) {
    use rustmixer_lab::{
        control::Control,
        engine::{self, Config},
    };
    let mut args = vec![
        "--seconds".to_string(),
        if edits > 0 { "90" } else { "30" }.to_string(),
        "--analyze".to_string(),
    ];
    if let Some(hz) = analysis {
        args.extend(["--analysis-rate".to_string(), hz.to_string()]);
    }
    for _ in 1..buses {
        args.push("--aux".to_string());
    }
    if sync_clocks {
        args.push("--sync-clocks".to_string());
    }
    for var in ["RUSTMIXER_TEST_LOOPBACK_A", "RUSTMIXER_TEST_LOOPBACK_B"] {
        let key =
            std::env::var(var).expect("Choose an explicit playback device for local analysis");
        args.extend(["--loopback".to_owned(), key, "500".to_owned()]);
    }
    let config = Config::parse(&args).unwrap();
    let control = Control::with_buses(&[500, 500], buses).unwrap();
    struct Block<'a>(&'a Cell<Option<usize>>);
    impl Drop for Block<'_> {
        fn drop(&mut self) {
            self.0.set(OPERATIONS.with(Cell::take));
        }
    }
    let operations = Cell::new(None);
    let run = || {
        engine::run_instrumented(&config, &control, || {
            OPERATIONS.with(|slot| slot.set(Some(0)));
            Ok(Block(&operations))
        })
        .unwrap()
    };
    let stats = if edits == 0 {
        run()
    } else {
        let pipe = rustmixer_lab::control::Server::bind().unwrap();
        std::thread::scope(|scope| {
            let server = scope.spawn(|| pipe.serve(&control));
            let client = scope.spawn(|| exercise_routing(&control, edits, resize));
            let result = run();
            control
                .stop
                .store(true, std::sync::atomic::Ordering::Release);
            client.join().unwrap();
            server.join().unwrap().unwrap();
            result
        })
    };
    let operations = operations.get();
    println!("heap_operations={operations:?} {stats:?}");
    assert_eq!(operations, Some(0));
    if let Some(hz) = analysis {
        assert_eq!(stats.rate, hz);
        assert_eq!(stats.converter_delay_frames, 31);
        if sync_clocks {
            let reference = control.input_clock(0).unwrap();
            let follower = control.input_clock(1).unwrap();
            println!("{reference}\n{follower}");
            assert!(reference.contains("sync=master") && reference.contains("trim_ppb=0 "));
            assert!(follower.contains("sync=tracking") && !follower.contains("pairs=0 "));
        }
        // Two synchronous sources at 48 kHz. Account for the unmatched packet
        // at shutdown. Check the actual output count rather than the requested rate.
        let expected = stats.captured_frames * u64::from(hz) / 96000;
        assert!(stats.produced_frames.abs_diff(expected) <= u64::from(stats.buffer));
    }
    assert!(stats.produced_frames > 0 && stats.work_events > 0);
    assert_eq!(
        stats.timeouts + stats.gaps + stats.dropped + stats.missed + stats.service_over_period,
        0
    );
}

/// Test-only fault. Real MMDevices remain active throughout.
#[test]
#[ignore = "Local WASAPI loopback with one injected group-start failure"]
fn local_reopen_after_invalidation() {
    use rustmixer_lab::{
        control::Control,
        engine::{self, Config},
    };
    use windows::{Win32::Media::Audio::AUDCLNT_E_DEVICE_INVALIDATED, core::Error};
    let endpoint =
        std::env::var("RUSTMIXER_TEST_LOOPBACK_A").expect("Choose one explicit playback device");
    let args = [
        "--seconds",
        "5",
        "--analyze",
        "--loopback",
        &endpoint,
        "500",
        "--recover",
    ]
    .map(str::to_owned);
    let mut config = Config::parse(&args).unwrap();
    for recover in [false, true] {
        config.recover = recover;
        let calls = Cell::new(0);
        let control = Control::new(&[500]);
        let result = engine::run_instrumented(&config, &control, || {
            calls.set(calls.get() + 1);
            if calls.get() == 1 {
                return Err(Error::from_hresult(AUDCLNT_E_DEVICE_INVALIDATED));
            }
            Ok(())
        });
        if recover {
            let stats = result.unwrap();
            println!("recovery={stats:?}");
            assert_eq!(calls.get(), 2);
            assert_eq!(stats.reopen_attempts, 1);
            assert_eq!(stats.gaps, 1);
            assert!(stats.produced_frames > 0);
            assert_eq!(stats.missed + stats.dropped + stats.timeouts, 0);
        } else {
            assert_eq!(result.unwrap_err().code(), AUDCLNT_E_DEVICE_INVALIDATED);
            assert_eq!(calls.get(), 1);
        }
    }
}
