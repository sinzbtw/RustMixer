//! Standalone engine process and short-lived control client.
use rustmixer_lab::{
    control::{Control, Request, Server, send},
    engine::{self, Config},
    strip::Edit,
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
rustmixer-engine status PID | mixer PID | clock PID PORT | gain PID PORT PERMILLE | stop PID
rustmixer-engine mute|solo|invert PID PORT on|off
rustmixer-engine bus-gain PID BUS PERMILLE | bus-mute PID BUS on|off
rustmixer-engine bus-send PID SOURCE DEST on|off|show
rustmixer-engine bus-add PID | bus-remove PID BUS
rustmixer-engine balance PID PORT -1000..1000
rustmixer-engine route PID PORT ll|rl|lr|rr on|off
rustmixer-engine tap PID PORT ll|rl|lr|rr pre|post
With --analyze, --analysis-rate HZ selects the internal rate (8000..192000).
Use --sync-clocks to follow input 0 in analysis or the render destination in monitoring.
Repeat --aux at startup for muted internal stereo buses. Bus 0 is main.
Prefix mixer or a strip command with --bus ID to select a destination.
With --monitor-to, --monitor-bus ID selects the sole playback bus (default 0).
Add --recover to opt into reopening the same endpoint IDs for up to 10 seconds after invalidation.
GAIN = integer 0..1000. Port indices start at 0. Only --monitor-to plays the mix.");
        return Ok(());
    }
    let (bus, args) = match args.as_slice() {
        [flag, bus, rest @ ..] if flag == "--bus" && !rest.is_empty() => {
            (Some(bus.parse::<u32>()?), rest)
        }
        _ => (None, args.as_slice()),
    };
    match args[0].as_str() {
        "bus-add" | "bus-remove" | "bus-send" | "bus-gain" | "bus-mute" | "status" | "clock"
        | "gain" | "stop" | "mixer" | "mute" | "solo" | "invert" | "balance" | "route" | "tap" => {
            let switch = |s: &str| -> Result<bool, &'static str> {
                match s {
                    "on" => Ok(true),
                    "off" => Ok(false),
                    _ => Err("Use on or off"),
                }
            };
            let request = match args {
                [a, _] if a == "status" => Request::Status,
                [a, _] if a == "bus-add" => Request::AddBus,
                [a, _, id] if a == "bus-remove" => Request::RemoveBus(id.parse()?),
                [a, _, port] if a == "clock" => Request::Clock(port.parse()?),
                [a, _] if a == "stop" => Request::Stop,
                [a, _, source, dest, state] if a == "bus-send" => {
                    let enabled = if state == "show" {
                        None
                    } else {
                        Some(switch(state)?)
                    };
                    Request::Feed(dest.parse()?, source.parse()?, enabled)
                }
                [a, _, bus, n] if a == "bus-gain" => {
                    Request::Master(bus.parse()?, Edit::Fader(n.parse()?))
                }
                [a, _, bus, n] if a == "bus-mute" => {
                    Request::Master(bus.parse()?, Edit::Mute(switch(n)?))
                }
                [a, _, i, g] if a == "gain" => Request::Level(i.parse()?, g.parse()?),
                [a, _] if a == "mixer" => Request::Mixer,
                [a, _, i, n] if a == "mute" => Request::Edit(i.parse()?, Edit::Mute(switch(n)?)),
                [a, _, i, n] if a == "solo" => Request::Edit(i.parse()?, Edit::Solo(switch(n)?)),
                [a, _, i, n] if a == "invert" => {
                    Request::Edit(i.parse()?, Edit::Invert(switch(n)?))
                }
                [a, _, i, n] if a == "balance" => {
                    let balance = n.parse::<i32>()?;
                    if !(-1000..=1000).contains(&balance) {
                        return Err("Balance must be -1000..1000".into());
                    }
                    Request::Edit(i.parse()?, Edit::Balance(balance))
                }
                [a, _, i, name, n] if a == "route" || a == "tap" => {
                    let edge = match name.as_str() {
                        "ll" => 0,
                        "rl" => 1,
                        "lr" => 2,
                        "rr" => 3,
                        _ => return Err("Use ll, rl, lr or rr".into()),
                    };
                    let edit = match (a.as_str(), n.as_str()) {
                        ("route", _) => Edit::Route(edge, switch(n)?),
                        (_, "pre") => Edit::PreFader(edge, true),
                        (_, "post") => Edit::PreFader(edge, false),
                        _ => return Err("Use pre or post".into()),
                    };
                    Request::Edit(i.parse()?, edit)
                }
                _ => return Err("Use --help for command syntax".into()),
            };
            let request = match (bus, request) {
                (None, request) => request,
                (Some(b), Request::Mixer) => Request::View(b),
                (Some(b), Request::Level(i, gain @ 0..=1000)) => {
                    Request::Send(b, i, Edit::Fader(gain))
                }
                (Some(b), Request::Edit(i, edit)) => Request::Send(b, i, edit),
                _ => return Err("Use --bus with mixer or a valid strip edit".into()),
            };
            println!("{}", send(args[1].parse()?, request)?);
            return Ok(());
        }
        _ => {}
    }
    if bus.is_some() {
        return Err("Use --bus with a mixer command".into());
    }
    let config = Config::parse(args)?;
    let gains: Vec<_> = config.inputs.iter().map(|src| src.gain).collect();
    let control = Arc::new(Control::with_buses(&gains, config.buses)?);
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
