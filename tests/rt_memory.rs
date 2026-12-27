//! Instrument only the test executable. No allocator hooks in normal builds.
use rustmixer_lab::mix::Mixer;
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
fn prepared_path_keeps_heap_quiet_across_wraps_and_xruns() {
    let mut mixer = Mixer::prepare(&[513, 513]).unwrap();
    let mono = [0.25; 480];
    let stereo = [0.125; 960];
    let mut out = [0.; 960];

    OPERATIONS.with(|slot| {
        slot.set(Some(0));
        drop(black_box(Box::new(1u32)));
        assert_eq!(slot.replace(Some(0)), Some(2));

        for n in 0..4096 {
            let frames = [1, 127, 128, 129, 480][n % 5];
            mixer.set_gain(0, (n % 2) as f32, 240).unwrap();
            mixer.set_gain(1, 0.5, 240).unwrap();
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
    use rustmixer_lab::{
        control::Control,
        engine::{self, Config},
    };
    let mut args = vec![
        "--seconds".to_string(),
        "30".to_string(),
        "--analyze".to_string(),
    ];
    for var in ["RUSTMIXER_TEST_LOOPBACK_A", "RUSTMIXER_TEST_LOOPBACK_B"] {
        let key =
            std::env::var(var).expect("Choose an explicit playback device for local analysis");
        args.extend(["--loopback".to_owned(), key, "500".to_owned()]);
    }
    let config = Config::parse(&args).unwrap();
    let control = Control::new(&[500, 500]);
    struct Block<'a>(&'a mut Option<usize>);
    impl Drop for Block<'_> {
        fn drop(&mut self) {
            *self.0 = OPERATIONS.with(Cell::take);
        }
    }
    let mut operations = None;
    let stats = engine::run_instrumented(&config, &control, || {
        OPERATIONS.with(|slot| slot.set(Some(0)));
        Block(&mut operations)
    })
    .unwrap();
    println!("heap_operations={operations:?} {stats:?}");
    assert_eq!(operations, Some(0));
    assert!(stats.produced_frames > 0 && stats.work_events > 0);
    assert_eq!(
        stats.timeouts + stats.gaps + stats.dropped + stats.missed + stats.service_over_period,
        0
    );
}
