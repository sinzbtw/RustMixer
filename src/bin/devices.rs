use rustmixer_lab::audio::Monitor;
fn main() -> windows::core::Result<()> {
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
            println!("{}", r.id()?);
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
