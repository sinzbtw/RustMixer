//! Standalone engine process and short-lived control client.
use rustmixer_lab::{
    control::{Control, Request, Server, send},
    engine::{self, Config},
};
use std::{
    sync::{Arc, atomic::Ordering},
    thread,
    time::Instant,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help") {
        println!("rustmixer-engine --seconds N (--capture ID GAIN | --loopback ID GAIN)... (--analyze | --monitor-to ID)
rustmixer-engine --seconds N --silence-to ID
rustmixer-engine status PID | gain PID PORT PERMILLE | stop PID
Add --recover to opt into reopening the same endpoint IDs for up to 10 seconds after invalidation.
GAIN = integer 0..1000. Port indices start at 0. Only --monitor-to plays the mix.");
        return Ok(());
    }
    match args[0].as_str() {
        "status" | "gain" | "stop" => {
            let request = match args.as_slice() {
                [a, _] if a == "status" => Request::Status,
                [a, _] if a == "stop" => Request::Stop,
                [a, _, i, g] if a == "gain" => Request::Level(i.parse()?, g.parse()?),
                _ => return Err("Use --help for command syntax".into()),
            };
            println!("{}", send(args[1].parse()?, request)?);
            return Ok(());
        }
        _ => {}
    }
    let config = Config::parse(&args)?;
    let gains: Vec<_> = config.inputs.iter().map(|src| src.gain).collect();
    let control = Arc::new(Control::new(&gains));
    let controller = control.clone();
    let pipe = Server::bind()?;
    let start = Instant::now();
    let worker = thread::Builder::new()
        .name("wasapi".into())
        .spawn(move || {
            let result = engine::run(&config, &controller);
            controller.stop.store(true, Ordering::Release);
            result
        })?;
    let served = pipe.serve(&control);
    control.stop.store(true, Ordering::Release);
    let stats = worker.join().map_err(|_| "Worker panicked")??;
    served?;
    println!(
        "elapsed_ms={} {}\n{stats:?}",
        start.elapsed().as_millis(),
        control.report()
    );
    Ok(())
}
