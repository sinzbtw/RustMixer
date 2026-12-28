// SPDX-License-Identifier: GPL-3.0-only
//! Slint control surface for an already-running process. The UI never opens WASAPI here.
use rustmixer_lab::control::{Request, Snapshot, send};
use slint::{ComponentHandle, Model, Timer, TimerMode, VecModel};
use std::{
    cell::Cell,
    rc::Rc,
    sync::mpsc::{self, TrySendError},
    thread,
    time::Duration,
};

slint::slint! {
    #[edition = "1.19"]
    import { Slider, ListView, Button } from "std-widgets.slint";

    export component EngineWindow inherits Window {
        title: @tr("RustMixer  /  Engine");
        preferred-width: 610px;
        preferred-height: 510px;
        min-width: 465px;
        min-height: 340px;
        background: #10141b;
        in property <string> state;
        in property <string> totals;
        in property <string> progress;
        in property <int> db: -60;
        in property <bool> connected;
        in property <[int]> gains;
        callback commit(int,int);
        callback refresh();
        callback reply-ready();
        VerticalLayout {
            padding: 22px; spacing: 14px;
            HorizontalLayout {
                height: 32px;
                Text { text: "RustMixer"; font-size: 22px; font-weight: 800; color: #f1f6ff; }
                Text { text: root.state; vertical-alignment: center; color: root.connected ? #55ddc4 : #ffa971; }
            }
            Rectangle {
                background: #1c222c; border-radius: 10px; height: 92px;
                VerticalLayout {
                    padding: 16px; spacing: 9px;
                    HorizontalLayout {
                        Text { text: @tr("Stereo bus   ·   Peak"); color: #dce8f7; }
                        Text { text: root.db <= -60 ? @tr("≤ −60 dBFS") : root.db + " dBFS";
                            horizontal-alignment: right; color: #99b0c8; }
                    }
                    Rectangle {
                        height: 9px; background: #344051; clip: true;
                        Rectangle {
                            width: parent.width * clamp(root.db + 60,0,60) / 60;
                            background: root.db >= 0 ? #ffab67 : #23c3ac;
                        }
                    }
                }
            }
            Text { text: @tr("Input gain"); color: #dfe9f8; font-weight: 700; font-size: 17px; height: 26px; }
            if root.gains.length == 0: Text {
                text: root.connected ? @tr("No capture ports") : @tr("Waiting for engine");
                color: #b5c8da; horizontal-alignment: center;
            }
            if root.gains.length > 0: ListView {
                content-width: self.visible-width;
                for gain[i] in root.gains: Rectangle {
                    height: 70px;
                    HorizontalLayout {
                        padding-right: 16px;
                        spacing: 14px;
                        Text {width: 76px; text: @tr("In {}", i + 1); color: #dfe9f8; }
                        fader := Slider {
                            minimum: 0; maximum: 1000; value: gain;
                            enabled: root.connected;
                            released(n) => { root.commit(i,round(n)); }
                        }
                        Text {width: 70px; text: round(fader.value) / 10 + " %"; color: #dfe9f8; horizontal-alignment: right; }
                        Button {text: @tr("Mute"); enabled: root.connected && gain > 0; clicked => {root.commit(i,0);} }
                    }
                }
            }
            Text {text: root.totals; color: #acbdd2; overflow: elide; height: 22px;}
            HorizontalLayout {
                Text {text: root.progress; color: #91a9c1; overflow: elide; vertical-alignment: center; }
                Button {text: @tr("Reconnect"); clicked => {root.refresh();}}
            }
        }
    }
}

enum Signal {
    Poll,
    Set(u32, u32),
}

pub fn open(pid: u32, seconds: Option<u64>) -> Result<(), Box<dyn std::error::Error>> {
    let ui = EngineWindow::new()?;
    let ports = Rc::new(VecModel::<i32>::default());
    ui.set_gains(ports.clone().into());
    ui.set_state(format!("PID {pid} · Connecting").into());
    let (tx, rx) = mpsc::sync_channel(8);
    let (events, responses) = mpsc::sync_channel(1);
    let wake = ui.as_weak();
    // One in-flight request plus bounded UI commands. Slow/failed servers cannot block
    // the event loop. Only this worker performs named-pipe calls.
    thread::Builder::new()
        .name("mixer-client".to_string())
        .spawn(move || {
            for action in rx {
                let started = std::time::Instant::now();
                let polling = matches!(action, Signal::Poll);
                let request = match action {
                    Signal::Set(i, value) => Request::Level(i, value),
                    Signal::Poll => Request::Status,
                };
                let reply = send(pid, request).and_then(|s| Snapshot::parse(&s));
                // The single-slot reply channel also bounds pending wakeups.
                if events.send((reply, polling, started)).is_err()
                    || wake
                        .upgrade_in_event_loop(|ui| ui.invoke_reply_ready())
                        .is_err()
                {
                    return;
                }
            }
        })?;
    let waiting = Rc::new(Cell::new(false));
    let connected = Rc::new(Cell::new(false));
    let submit = tx.clone();
    let manual = ui.as_weak();
    ui.on_commit(move |i, value| {
        let view = manual.unwrap();
        if i < 0 || !(0..=1000).contains(&value) {
            return;
        }
        if let Err(e) = submit.try_send(Signal::Set(i as u32, value as u32)) {
            view.set_progress(
                match e {
                    TrySendError::Full(_) => "Queue full. Retry the adjustment.",
                    TrySendError::Disconnected(_) => "Control worker offline.",
                }
                .into(),
            );
        }
    });
    let online = connected.clone();
    let pending = waiting.clone();
    let poller = tx.clone();
    ui.on_refresh(move || {
        if !pending.get() && poller.try_send(Signal::Poll).is_ok() {
            pending.set(true);
        }
        online.set(true);
    });
    let timer = Timer::default();
    let weak = ui.as_weak();
    let mut last = None;
    let first = Cell::new(true);
    let poll_active = connected.clone();
    let outstanding = waiting.clone();
    let meter = ui.as_weak();
    let trace = std::env::args().any(|s| s == "--trace-ipc");
    ui.on_reply_ready(move || {
        let Some(view) = weak.upgrade() else {
            return;
        };
        if let Ok((reply, polling, started)) = responses.try_recv() {
            if polling {
                waiting.set(false);
            }
            match reply {
                Ok(snapshot) => {
                    if !connected.replace(true) || !view.get_connected() {
                        view.set_connected(true);
                        view.set_state(format!("Connected  ·  PID {pid}").into());
                    }
                    if ports.row_count() != snapshot.gains.len() {
                        ports.set_vec(snapshot.gains.iter().map(|&n| n as i32).collect::<Vec<_>>());
                    } else {
                        for (i, &v) in snapshot.gains.iter().enumerate() {
                            if ports.row_data(i) != Some(v as i32) {
                                ports.set_row_data(i, v as i32);
                            }
                        }
                    }
                    let peak = rustmixer_lab::audio::level(snapshot.peak).unwrap_or(-60);
                    if peak != view.get_db() {
                        view.set_db(peak);
                    }
                    let stats = (
                        snapshot.frames,
                        snapshot.xruns,
                        snapshot.gaps,
                        snapshot.revision,
                        snapshot.applied,
                    );
                    if last != Some(stats) {
                        view.set_totals(
                            format!(
                                "{} frames    •    xruns {}    •    gaps {}",
                                snapshot.frames, snapshot.xruns, snapshot.gaps
                            )
                            .into(),
                        );
                        if last.is_none_or(|s: (u64, u64, u64, u32, u32)| {
                            s.3 != snapshot.revision || s.4 != snapshot.applied
                        }) {
                            view.set_progress(
                                format!(
                                    "Revision {}   /   Applied {}",
                                    snapshot.revision, snapshot.applied
                                )
                                .into(),
                            );
                        }
                        if trace {
                            println!(
                                "engine_frames={} applied={} ipc_us={}",
                                snapshot.frames,
                                snapshot.applied,
                                started.elapsed().as_micros()
                            );
                        }
                        last = Some(stats);
                    }
                }
                Err(_) => {
                    connected.set(false);
                    view.set_connected(false);
                    view.set_db(-60);
                    view.set_state("Disconnected".into());
                    view.set_progress("Inspect the engine PID and access rights.".into());
                    last = None;
                }
            }
        }
    });
    timer.start(TimerMode::Repeated, Duration::from_millis(80), move || {
        let Some(view) = meter.upgrade() else {
            return;
        };
        if (first.get() || poll_active.get())
            && !view.window().is_minimized()
            && view.window().is_visible()
            && !outstanding.get()
            && tx.try_send(Signal::Poll).is_ok()
        {
            outstanding.set(true);
            first.set(false);
        }
    });
    ui.show()?;
    if let Some(seconds) = seconds {
        Timer::single_shot(Duration::from_secs(seconds), || {
            let _ = slint::quit_event_loop();
        });
    }
    slint::run_event_loop()?;
    Ok(())
}
