use rustmixer_lab::audio::Monitor;
fn main() -> windows::core::Result<()> {
    if let Some(limit) =
        std::env::args().find_map(|arg| arg.strip_prefix("--watch=").map(str::to_owned))
    {
        let seconds = limit
            .parse::<u64>()
            .ok()
            .filter(|n| (1..=3600).contains(n))
            .ok_or_else(|| {
                windows::core::Error::new(
                    windows::Win32::Foundation::E_INVALIDARG,
                    "Expected --watch=1..3600",
                )
            })?;
        let observer = rustmixer_lab::endpoints::Watch::subscribe()?;
        let mut monitor = Monitor::open()?;
        let before: Vec<_> = monitor
            .rows
            .iter()
            .map(|r| (r.input, r.id().to_owned()))
            .collect();
        for (index, row) in monitor.rows.iter_mut().enumerate() {
            row.threshold = -(index as i32 % 61);
        }
        monitor.refresh()?;
        let mut retained = 0;
        for row in &monitor.rows {
            if let Some(index) = before
                .iter()
                .position(|(input, id)| *input == row.input && id == row.id())
            {
                if row.threshold != -(index as i32 % 61) {
                    return Err(windows::core::Error::from_hresult(
                        windows::Win32::Foundation::E_UNEXPECTED,
                    ));
                }
                retained += 1;
            }
        }
        println!("retained={retained}");
        let start = std::time::Instant::now();
        println!("subscribed=true endpoints={}", monitor.rows.len());
        let mut count = 0;
        while start.elapsed().as_secs() < seconds {
            use windows_sys::Win32::UI::WindowsAndMessaging::*;
            let mut msg = MSG::default();
            unsafe {
                while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            let changes = observer.take();
            if changes.any() {
                count += 1;
                if changes.refresh_rows() {
                    monitor.refresh()?;
                }
                println!(
                    "topology={} roles={} format={} label={} endpoints={}",
                    changes.topology(),
                    changes.roles(),
                    changes.format(),
                    changes.label(),
                    monitor.rows.len()
                );
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        drop(observer);
        println!("detached=true change_batches={count}");
        return Ok(());
    }
    if std::env::args().any(|s| s == "--snapshot") {
        println!("flow\tid\tstate\tconsole\tmultimedia\tcommunications");
        for row in rustmixer_lab::audio::inventory()? {
            println!("{row}");
        }
        return Ok(());
    }
    let mut monitor = Monitor::open()?;
    let ids = std::env::args().any(|s| s == "--ids");
    monitor.sample();
    println!("{}", monitor.summary());
    for r in &monitor.rows {
        if ids {
            println!("{}", r.id());
        }
        let format = r
            .shared_format()
            .map(|(hz, ch, bits, frames)| {
                format!("{hz} Hz / {ch} ch / {bits} bit / {frames} frames")
            })
            .unwrap_or_else(|| "format unavailable".to_string());
        println!(
            "{}   {}   {format}   {}",
            if r.input { "IN " } else { "OUT" },
            if r.db.is_some() { "OK" } else { "--" },
            r.name
        );
    }
    Ok(())
}
