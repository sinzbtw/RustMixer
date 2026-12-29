// SPDX-License-Identifier: GPL-3.0-only
#[path = "ui/remote.rs"]
mod remote;
use rustmixer_lab::lab::Lab;
use slint::{ComponentHandle, Model, Timer, TimerMode, VecModel};
use std::{
    rc::Rc,
    time::{Duration, Instant},
};

slint::slint! {
    #[edition = "1.19"]
    import { Button, ListView, Slider } from "std-widgets.slint";
    struct Channel { label: string, level: int, threshold: int }
    component Panel inherits Rectangle {
        in property <[Channel]> channels;
        out property <int> first: max(0, floor(-list.content-y / 80px));
        out property <int> last: ceil((list.visible-height - list.content-y) / 80px);
        in property <bool> input;
        in property <bool> light;
        callback adjust(int,int);
        background: light ? #ffffff : #1c222c;
        border-radius: 10px;
        VerticalLayout {
            padding: 16px;
            spacing: 12px;
            Text {
                text: input ? @tr("Capture") : @tr("Playback");
                color: light ? #15212d : #f1f6ff;
                font-weight: 700;
                font-size: 18px;
                height: 32px;
            }
            list := ListView {
                content-width: self.visible-width;
                    for row[i] in root.channels: Rectangle {
                        height: 80px;
                        clip: true;
                        VerticalLayout {
                            spacing: 4px;
                            padding-right: 12px;
                            Text {
                                text: row.label;
                                color: root.light ? #162134 : #dee7f6;
                                overflow: elide;
                                font-size: 14px;
                            }
                            Rectangle {
                                height: 6px;
                                background: root.light ? #d7e0e9 : #353e4c;
                                Rectangle {
                                    width: parent.width * max(0,row.level + 60) / 60;
                                    background: row.level >= row.threshold ? #f19b54 : #19be9e;
                                }
                            }
                            HorizontalLayout {
                                spacing: 10px;
                                Slider {
                                    minimum: -60; maximum: 0;
                                    value: row.threshold;
                                    changed(value) => { root.adjust(i, round(value)); }
                                }
                                Text {
                                    width: 62px;
                                    horizontal-alignment: right;
                                    text: row.level < -60 ? @tr("N/A") : row.threshold + " dB";
                                    color: root.light ? #38556a : #b6c8da;
                                }
                            }
                        }
                    }
            }
        }
    }
    export component Mixer inherits Window {
        title: @tr("RustMixer   /   Slint");
        preferred-width: 940px; preferred-height: 700px;
        min-width: 640px; min-height: 360px;
        in property <[Channel]> sources;
        in property <[Channel]> sinks;
        out property <int> first-in: left.first;
        out property <int> last-in: left.last;
        out property <int> first-out: right.first;
        out property <int> last-out: right.last;
        callback resume();
        in-out property <bool> light;
        in-out property <bool> reverse;
        in-out property <float> split: 0.5;
        in property <string> summary;
        callback adjust(bool,int,int);
        callback detach();
        callback tray();
        background: light ? #e9eff4 : #10141b;
        VerticalLayout {
            padding: 18px;
            spacing: 14px;
            HorizontalLayout {
                spacing: 8px;
                height: 36px;
                Text { text: "RustMixer"; font-weight: 800; font-size: 22px; color: root.light ? #162134 : #ffffff; }
                Button { text: @tr("Swap"); clicked => { root.reverse = !root.reverse; } }
                Button { text: @tr("Theme"); clicked => { root.light = !root.light; } }
                Button { text: @tr("Inspect"); clicked => { root.detach(); } }
                Button { text: @tr("Tray"); clicked => { root.tray(); } }
            }
            body := Rectangle {
                left := Panel {
                    width: (parent.width - 14px) * root.split;
                    input: !root.reverse; light: root.light; channels: self.input ? root.sources : root.sinks;
                    adjust(i,v) => {root.adjust(self.input,i,v);}
                }
                TouchArea {
                    x: (parent.width - 14px) * root.split;
                    width: 14px;
                    mouse-cursor: col-resize;
                    moved => {
                        if self.pressed { root.split = clamp((self.x + self.mouse-x) / body.width,0.32,0.68); }
                    }
                }
                right := Panel {
                    x: (parent.width - 14px) * root.split + 14px;
                    width: parent.width - self.x;
                    input: root.reverse; light: root.light; channels: self.input ? root.sources : root.sinks;
                    adjust(i,v) => {root.adjust(self.input,i,v);}
                }
            }
            Text { height: 24px; text: root.summary; color: root.light ? #36475b : #9fb2c9; }
        }
    }
    export component Inspector inherits Window {
        title: @tr("RustMixer   /   Inspector");
        preferred-width: 515px; preferred-height: 110px;
        in property <string> summary;
        background: #1c222c;
        Text {text: root.summary; horizontal-alignment: center; color: #56e0c0; }
    }
}

use rustmixer_lab::audio::Monitor;
use std::cell::{Cell, RefCell};

struct Bank {
    endpoints: Vec<usize>,
    channels: Rc<VecModel<Channel>>,
    levels: Vec<i32>,
}

impl Bank {
    fn new(monitor: &Monitor, input: bool) -> Self {
        let endpoints: Vec<_> = monitor
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.input == input)
            .map(|(i, _)| i)
            .collect();
        let channels = Rc::new(VecModel::from(
            endpoints
                .iter()
                .map(|&i| {
                    let r = &monitor.rows[i];
                    Channel {
                        label: r.name.as_str().into(),
                        level: -61,
                        threshold: r.threshold,
                    }
                })
                .collect::<Vec<_>>(),
        ));
        Self {
            levels: vec![-61; endpoints.len()],
            channels,
            endpoints,
        }
    }

    fn refresh(&mut self, monitor: &Monitor, first: i32, last: i32) {
        let end = (last.max(0) as usize).min(self.endpoints.len());
        for i in first.max(0) as usize..end {
            let db = monitor.rows[self.endpoints[i]].db.unwrap_or(-61);
            if self.levels[i] != db
                && let Some(mut row) = self.channels.row_data(i)
            {
                row.level = db;
                self.levels[i] = db;
                self.channels.set_row_data(i, row);
            }
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let start = Instant::now();
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some("--engine") {
        let pid = args.next().ok_or("Expected engine PID")?.parse::<u32>()?;
        let mut seconds = None;
        let mut bus = None;
        for arg in args {
            if arg == "--trace-ipc" {
                continue;
            }
            if let Some(index) = arg.strip_prefix("--bus=") {
                if bus.is_some() {
                    return Err("Repeated bus index".into());
                }
                bus = Some(index.parse::<u32>()?);
                continue;
            }
            if seconds.is_some() {
                return Err("Repeated time limit".into());
            }
            seconds = Some(
                arg.strip_prefix("--seconds=")
                    .ok_or("Expected --seconds=N")?
                    .parse::<u64>()?
                    .clamp(1, 86400),
            );
        }
        return remote::open(pid, seconds, bus.unwrap_or(0));
    }
    let topology = rustmixer_lab::endpoints::Watch::subscribe()?;
    let mut lab = Lab::open(start)?;
    let window = Mixer::new()?;
    let mut sources = Bank::new(&lab.monitor, true);
    let mut sinks = Bank::new(&lab.monitor, false);
    window.set_sources(sources.channels.clone().into());
    window.set_sinks(sinks.channels.clone().into());
    let levels = Rc::new(RefCell::new(Vec::new()));
    let changes = levels.clone();
    window.on_adjust(move |input, i, threshold| {
        changes
            .borrow_mut()
            .push((input, i as usize, threshold.clamp(-60, 0)));
    });

    let detail = Rc::new(RefCell::new(None::<Inspector>));
    let show = detail.clone();
    let main = window.as_weak();
    window.on_detach(move || {
        if show.borrow().is_none() {
            match Inspector::new() {
                Ok(inspector) => *show.borrow_mut() = Some(inspector),
                Err(err) => {
                    eprintln!("{err}");
                    return;
                }
            }
        }
        let view = show.borrow();
        let summary = view.as_ref().unwrap();
        summary.set_summary(main.unwrap().get_summary());
        if let Err(e) = summary.show() {
            eprintln!("{e}");
        }
    });
    window.window().on_close_requested(|| {
        let _ = slint::quit_event_loop();
        slint::CloseRequestResponse::HideWindow
    });
    let hide = Rc::new(Cell::new(std::env::args().any(|arg| arg == "--tray")));
    window.on_tray({
        let hide = hide.clone();
        move || hide.set(true)
    });
    window.show()?;
    if std::env::args().any(|arg| arg == "--inspector") {
        window.invoke_detach();
    }
    let timer = Rc::new(Timer::default());
    let weak = window.as_weak();
    lab.on_restore(move || {
        let _ = weak.upgrade_in_event_loop(|ui| ui.invoke_resume());
    });
    let weak = window.as_weak();
    let next = Rc::downgrade(&timer);
    let mut first = true;
    let mut idle = 0;
    let mut cadence = 30;
    let mut last_summary = None;
    let mut rescan = None;
    let poll = Rc::new(RefCell::new(move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let Some(timer) = next.upgrade() else {
            return;
        };
        if lab.restore() {
            let _ = ui.show();
        }
        let inspector = detail.borrow();
        let visible = !ui.window().is_minimized() && ui.window().is_visible();
        let inspecting = inspector
            .as_ref()
            .is_some_and(|d| d.window().is_visible() && !d.window().is_minimized());
        if !visible && !inspecting {
            if cadence != 250 {
                cadence = 250;
                timer.set_interval(Duration::from_millis(cadence));
            }
            return;
        }
        let mut adjusted = false;
        for (input, i, threshold) in levels.borrow_mut().drain(..) {
            let bank = if input { &sources } else { &sinks };
            if let (Some(&idx), Some(mut row)) = (bank.endpoints.get(i), bank.channels.row_data(i))
            {
                lab.monitor.rows[idx].threshold = threshold;
                row.threshold = threshold;
                bank.channels.set_row_data(i, row);
                adjusted = true;
            }
        }
        if topology.take().refresh_rows() && rescan.is_none() {
            rescan = Some(Instant::now() + Duration::from_millis(175));
        }
        let mut unavailable = false;
        if rescan.is_some_and(|at| Instant::now() >= at) {
            match lab.monitor.refresh() {
                Ok(()) => {
                    sources = Bank::new(&lab.monitor, true);
                    sinks = Bank::new(&lab.monitor, false);
                    ui.set_sources(sources.channels.clone().into());
                    ui.set_sinks(sinks.channels.clone().into());
                    last_summary = None;
                    rescan = None;
                }
                Err(_) => {
                    unavailable = true;
                    last_summary = None;
                    rescan = Some(Instant::now() + Duration::from_secs(2));
                }
            }
        }
        if !lab.tick() {
            let _ = slint::quit_event_loop();
            return;
        }
        let mut ready = 0;
        let mut above = 0;
        let mut live = false;
        for endpoint in &lab.monitor.rows {
            ready += usize::from(endpoint.db.is_some());
            above += usize::from(endpoint.exceeds());
            live |= endpoint.db.is_some_and(|db| db > -60);
        }
        if visible {
            let a = (ui.get_first_in(), ui.get_last_in());
            let b = (ui.get_first_out(), ui.get_last_out());
            let (input, output) = if ui.get_reverse() { (b, a) } else { (a, b) };
            sources.refresh(&lab.monitor, input.0, input.1);
            sinks.refresh(&lab.monitor, output.0, output.1);
        }
        if unavailable || (rescan.is_none() && last_summary != Some((ready, above))) {
            let text = if unavailable {
                slint::SharedString::from("Audio devices unavailable. Retrying…")
            } else {
                slint::SharedString::from(lab.monitor.summary())
            };
            ui.set_summary(text.clone());
            if inspecting {
                inspector.as_ref().unwrap().set_summary(text);
            }
            last_summary = Some((ready, above));
        }
        if first {
            lab.ready();
            first = false;
        }
        if hide.replace(false) && lab.hide() {
            if let Some(i) = inspector.as_ref() {
                let _ = i.hide();
            }
            let _ = ui.hide();
            timer.stop();
            return;
        }
        idle = if live || adjusted || lab.changed {
            0
        } else {
            (idle + 1).min(20)
        };
        let interval = if idle == 20 { 90 } else { 30 };
        if cadence != interval {
            cadence = interval;
            timer.set_interval(Duration::from_millis(interval));
        }
    }));
    let run = Rc::new(move || (poll.borrow_mut())());
    let reset = Rc::new(move || {
        let job = run.clone();
        timer.start(TimerMode::Repeated, Duration::from_millis(30), move || {
            job()
        });
    });
    window.on_resume({
        let reset = reset.clone();
        move || reset()
    });
    reset();
    if let Some(duration) =
        std::env::args().find_map(|s| s.strip_prefix("--seconds=")?.parse::<u64>().ok())
    {
        Timer::single_shot(
            Duration::from_secs(duration).saturating_sub(start.elapsed()),
            || {
                let _ = slint::quit_event_loop();
            },
        );
    }
    slint::run_event_loop_until_quit()?;
    Ok(())
}
