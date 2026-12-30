// SPDX-License-Identifier: GPL-3.0-only
//! Slint control surface for an already-running process. The UI never opens WASAPI here.
use rustmixer_lab::control::{RemovalGuard, Request, Snapshot, send};
use rustmixer_lab::strip::Edit;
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

    export struct Channel {
        gain: int, balance: int, muted: bool, solo: bool, inverted: bool,
        pre-ll: bool, pre-rl: bool, pre-lr: bool, pre-rr: bool,
        ll: bool, rl: bool, lr: bool, rr: bool, suppressed: bool,
    }

    component Meter inherits Rectangle {
        in property <int> db: -60;
        height: 6px; border-radius: 3px; clip: true;
        background: #344150;
        Rectangle {
            width: parent.width * clamp(root.db + 60, 0, 60) / 60;
            background: root.db >= 0 ? #ff875f : (root.db >= -6 ? #ffc069 : #45d5b2);
        }
    }

    component Switch inherits Rectangle {
        in property <string> label;
        in property <string> spoken-label: root.label;
        in property <bool> active;
        in property <bool> enabled;
        in property <color> accent: #3fd8b5;
        callback switch-now();
        forward-focus: keys;
        height: 34px;
        border-radius: 5px;
        background: !root.enabled ? #262e39 : root.active ? root.accent : hit.has-hover ? #394859 : #273341;
        border-width: keys.has-focus ? 2px : 1px;
        border-color: keys.has-focus ? #eff6ff : root.active ? root.accent : #405266;
        accessible-role: button;
        accessible-label: root.spoken-label;
        accessible-checkable: true;
        accessible-checked: root.active;
        accessible-enabled: root.enabled;
        accessible-action-default => { if (root.enabled) {root.switch-now();} }
        Text {
            text: root.label; horizontal-alignment: center; vertical-alignment: center;
            color: !root.enabled ? #8997a4 : root.active ? #101923 : #e5eef8;
            font-weight: 700; font-size: 13px; overflow: elide;
        }
        keys := FocusScope {
            enabled: root.enabled;
            key-pressed(e) => {
                if (e.text == Key.Return || e.text == " ") {
                    root.switch-now();
                    return accept;
                }
                return reject;
            }
        }
        hit := TouchArea {
            enabled: root.enabled;
            clicked => {keys.focus(); root.switch-now();}
        }
    }

    component RouteCell inherits VerticalLayout {
        in property <string> path;
        in property <string> direction;
        in property <bool> enabled;
        in property <bool> routed;
        in property <bool> pre;
        callback toggle-route();
        callback toggle-tap();

        spacing: 4px;
        Switch {
            label: root.direction;
            spoken-label: root.path;
            active: root.routed; enabled: root.enabled;
            switch-now => {root.toggle-route();}
        }
        Switch {
            label: root.pre ? @tr("Pre-fader") : @tr("Post-fader");
            spoken-label: @tr("{}, {}", root.path, self.label);
            active: root.pre; enabled: root.enabled && root.routed; accent: #ffca67;
            switch-now => {root.toggle-tap();}
        }
    }

    export component EngineWindow inherits Window {
        title: @tr("RustMixer  /  Engine");
        preferred-width: 790px;
        preferred-height: 666px;
        min-width: 590px;
        min-height: 460px;
        background: #10141b;
        in property <string> state;
        in property <string> totals;
        in property <string> progress;
        in property <int> db: -60;
        in property <bool> connected;
        in property <int> bus;
        private property <string> bus-name: root.bus == 0 ? @tr("Main") : @tr("Aux {}", root.bus);
        in property <int> buses: 1;
        in property <int> previous-bus: -1;
        in property <int> next-bus: -1;
        in property <int> previous-source: -1;
        in property <int> next-source: -1;
        callback select-bus(int);
        callback resize-buses(bool);
        in-out property <int> confirm-removal: -1;
        in property <bool> monitored;
        in property <bool> patched;
        private property <bool> armed: root.confirm-removal == root.bus && root.bus > 0;
        in property <int> sender-id: -1;
        in property <bool> send-active;
        in property <bool> send-ready;
        in property <string> send-error;
        callback move-source(int);
        callback change-send();
        in property <int> master-gain: 1000;
        in property <bool> master-muted;
        callback master-edit(int,int);
        in property <[Channel]> channels;
        in property <[int]> peaks;
        private property <bool> matrix;
        callback commit(int,int,int);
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
                background: #1c222c; border-radius: 10px; height: root.channels.length == 0 ? 92px : 138px;
                VerticalLayout {
                    padding: 16px; spacing: 9px;
                    HorizontalLayout {
                        if root.buses > 1: Button {
                            text: "‹"; accessible-label: @tr("Previous bus");
                            enabled: root.connected && root.previous-bus >= 0;
                            clicked => {root.select-bus(root.previous-bus);}
                        }
                        Text {
                            text: root.bus == 0 ? @tr("Main   ·   Peak") : @tr("Aux {}   ·   Peak", root.bus);
                            color: #dce8f7; vertical-alignment: center; horizontal-alignment: center;
                        }
                        if root.buses > 1: Button {
                            text: "›"; accessible-label: @tr("Next bus");
                            enabled: root.connected && root.next-bus >= 0;
                            clicked => {root.select-bus(root.next-bus);}
                        }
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
                    if root.channels.length > 0: HorizontalLayout {
                        height: 36px; spacing: 9px;
                        Text {width: 82px; text: @tr("Bus gain"); color: #b6c9df; vertical-alignment: center;}
                        master := Slider {
                            minimum: 0; maximum: 1000; value: root.master-gain;
                            enabled: root.connected; accessible-label: @tr("{} output level", root.bus-name);
                            released(n) => {root.master-edit(4,round(n));}
                        }
                        Text {width: 68px; text: round(master.value) / 10 + " %"; color: #dfe9f8; vertical-alignment: center; horizontal-alignment: right;}
                        Switch {
                            width: 86px; label: root.master-muted ? @tr("Unmute") : @tr("Mute");
                            spoken-label: @tr("{} output, {}", root.bus-name, self.label);
                            enabled: root.connected; active: root.master-muted; accent: #ff947c;
                            switch-now => { root.master-edit(5,root.master-muted ? 0 : 1); }
                        }
                    }
                }
            }
            HorizontalLayout {
                height: 36px;
                spacing: 6px;
                Button { text: @tr("+ Aux"); accessible-label: @tr("Add muted bus");
                    enabled: root.connected && root.channels.length > 0;
                    clicked => {root.confirm-removal = -1; root.resize-buses(true);}
                }
                if root.bus > 0: Button {
                    text: root.monitored ? @tr("Monitor") : root.patched ? @tr("Linked") :
                          root.armed ? @tr("Confirm") : @tr("Remove");
                    accessible-label: root.monitored ? @tr("Aux {} is the playback bus", root.bus) :
                        root.patched ? @tr("Disconnect bus sends to remove Aux {}", root.bus) :
                        root.armed ? @tr("Confirm removal of Aux {}", root.bus) : @tr("Remove Aux {}", root.bus);
                    enabled: root.connected && !root.monitored && !root.patched;
                    clicked => {
                        if root.confirm-removal == root.bus {
                            root.confirm-removal = -1;
                            root.resize-buses(false);
                        } else {
                            root.confirm-removal = root.bus;
                        }
                    }
                }
                if root.armed: Button {
                    text: @tr("Cancel");
                    accessible-label: @tr("Cancel removal of Aux {}", root.bus);
                    enabled: root.connected;
                    clicked => {root.confirm-removal = -1;}
                }
                Text { text: root.matrix ? @tr("Routing matrix") : @tr("Input strips"); color: #e4edf6; font-weight: 700; font-size: 17px; vertical-alignment: center; }
                Switch {width: 94px; label: @tr("Mixer"); active: !root.matrix; enabled: true; switch-now => {root.confirm-removal = -1; root.matrix = false;} }
                Switch {width: 94px; label: @tr("Matrix"); active: root.matrix; enabled: true; switch-now => {root.confirm-removal = -1; root.matrix = true;} }
            }
            if root.buses > 1: HorizontalLayout {
                height: 34px; spacing: 7px;
                Text { text: @tr("Bus send"); color: #b6c9df; vertical-alignment: center; }
                Button { text: "‹"; accessible-label: @tr("Previous source bus");
                    enabled: root.connected && root.send-ready && root.previous-source >= 0;
                    clicked => {root.move-source(-1);}
                }
                Text {
                    text: root.sender-id < 0 ? @tr("Reading…") : root.sender-id == 0 ? @tr("Main") : @tr("Aux {}", root.sender-id);
                    color: #dce8f7; vertical-alignment: center; horizontal-alignment: center;
                }
                Button { text: "›"; accessible-label: @tr("Next source bus");
                    enabled: root.connected && root.send-ready && root.next-source >= 0;
                    clicked => {root.move-source(1);}
                }
                Text { text: root.bus == 0 ? @tr("→ Main") : @tr("→ Aux {}", root.bus); color: #b6c9df; vertical-alignment: center; }
                Button { enabled: root.connected && root.send-ready;
                    text: !root.send-ready ? @tr("Pending…") : root.send-active ? @tr("Disconnect") : @tr("Connect");
                    clicked => {root.change-send();}
                }
            }
            if root.send-error != "": Text {
                text: root.send-error; color: #ffa971; height: 22px; wrap: word-wrap;
            }
            if root.channels.length == 0: Text {
                text: root.connected ? @tr("No capture ports") : @tr("Waiting for engine");
                color: #b5c8da; horizontal-alignment: center;
            }
            if root.channels.length > 0: ListView {
                content-width: self.visible-width;
                for row[i] in root.channels: Rectangle {
                    height: root.matrix ? 145px : 148px;
                    VerticalLayout {
                        padding-top: 8px; padding-bottom: 12px; padding-right: 16px; spacing: 7px;
                        HorizontalLayout {
                            height: 22px; spacing: 14px;
                            Text {width: 100px; text: @tr("Input {}", i + 1); color: #e6edf6; font-size: 15px; font-weight: 700; vertical-alignment: center;}
                            Meter { db: root.connected ? root.peaks[i] : -60; }
                            Text {width: 98px; text: !root.connected ? "—" : root.peaks[i] <= -60 ? @tr("≤ −60 dBFS") : root.peaks[i] + " dBFS";
                                horizontal-alignment: right; vertical-alignment: center; color: #a2bbd3; }
                        }
                        if !root.matrix: HorizontalLayout {
                            spacing: 9px;
                            Text {width: 46px; text: @tr("Gain"); color: #b6c9df; vertical-alignment: center;}
                            fader := Slider {
                                minimum: 0; maximum: 1000; value: row.gain;
                                enabled: root.connected; accessible-label: @tr("Input {} to {}, gain", i + 1, root.bus-name);
                                released(n) => {root.commit(i,4,round(n));}
                            }
                            Text {width: 68px; text: round(fader.value) / 10 + " %"; color: #dfe9f8; vertical-alignment: center; horizontal-alignment: right;}
                            Switch {
                                width: 86px; label: row.muted ? @tr("Unmute") : @tr("Mute");
                                spoken-label: @tr("Input {} to {}, {}", i + 1, root.bus-name, self.label);
                                enabled: root.connected; active: row.muted; accent: #ff947c;
                                switch-now => { root.commit(i,5,row.muted ? 0 : 1); }
                            }
                            Switch {
                                width: 64px; label: @tr("Solo"); active: row.solo; accent: #ffca67; enabled: root.connected;
                                spoken-label: @tr("Input {} to {}, {}", i + 1, root.bus-name, self.label);
                                switch-now => {root.commit(i,6,row.solo ? 0 : 1);}
                            }
                        }
                        if !root.matrix: HorizontalLayout {
                            spacing: 9px;
                            Text {width: 72px; text: @tr("Balance"); color: #b6c9df; vertical-alignment: center;}
                            pan := Slider {
                                minimum: -1000; maximum: 1000; value: row.balance;
                                enabled: root.connected; accessible-label: @tr("Input {} to {}, balance", i + 1, root.bus-name);
                                released(n) => {root.commit(i,12,1000 + round(n));}
                            }
                            Text {
                                width: 65px; color: #dfe9f8; horizontal-alignment: right; vertical-alignment: center;
                                text: round(pan.value) == 0 ? @tr("C") : pan.value < 0 ? @tr("L {}",round(-pan.value/10)) : @tr("R {}",round(pan.value/10));
                            }
                            Button {text: @tr("Center"); accessible-label: @tr("Input {} to {}, center balance", i + 1, root.bus-name); enabled: root.connected && row.balance != 0; clicked => {root.commit(i,12,1000);} }
                            Switch {
                                width: 75px; label: @tr("Invert"); active: row.inverted; enabled: root.connected;
                                spoken-label: @tr("Input {} to {}, {}", i + 1, root.bus-name, self.label);
                                switch-now => {root.commit(i,7,row.inverted ? 0 : 1);}
                            }
                        }
                        if root.matrix: HorizontalLayout {
                            spacing: 7px;
                            RouteCell {
                                path: @tr("Input {} to {}, {}", i + 1, root.bus-name, @tr("Left to left"));
                                direction: @tr("L → L");
                                enabled: root.connected; routed: row.ll; pre: row.pre-ll;
                                toggle-route => {root.commit(i,8,row.ll ? 0 : 1);}
                                toggle-tap => {root.commit(i,13,row.pre-ll ? 0 : 1);}
                            }
                            RouteCell {
                                path: @tr("Input {} to {}, {}", i + 1, root.bus-name, @tr("Right to left"));
                                direction: @tr("R → L");
                                enabled: root.connected; routed: row.rl; pre: row.pre-rl;
                                toggle-route => {root.commit(i,9,row.rl ? 0 : 1);}
                                toggle-tap => {root.commit(i,14,row.pre-rl ? 0 : 1);}
                            }
                            RouteCell {
                                path: @tr("Input {} to {}, {}", i + 1, root.bus-name, @tr("Left to right"));
                                direction: @tr("L → R");
                                enabled: root.connected; routed: row.lr; pre: row.pre-lr;
                                toggle-route => {root.commit(i,10,row.lr ? 0 : 1);}
                                toggle-tap => {root.commit(i,15,row.pre-lr ? 0 : 1);}
                            }
                            RouteCell {
                                path: @tr("Input {} to {}, {}", i + 1, root.bus-name, @tr("Right to right"));
                                direction: @tr("R → R");
                                enabled: root.connected; routed: row.rr; pre: row.pre-rr;
                                toggle-route => {root.commit(i,11,row.rr ? 0 : 1);}
                                toggle-tap => {root.commit(i,16,row.pre-rr ? 0 : 1);}
                            }
                        }
                        Text {
                            height: 16px; font-size: 12px; color: row.suppressed ? #ffbf8e : #96b1c9;
                            text: row.muted ? @tr("Muted") : row.suppressed ? @tr("Excluded by solo") : !row.ll && !row.rl && !row.lr && !row.rr ? @tr("No active sends") : (row.ll && row.pre-ll) || (row.rl && row.pre-rl) || (row.lr && row.pre-lr) || (row.rr && row.pre-rr) ? @tr("Pre-fader sends bypass input gain") : @tr("To stereo bus");
                        }
                        Rectangle { height: 1px; background: #2b3644; }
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
    Poll(u32, i32),
    Resize(u32, bool),
    Feed(u32, u32, bool),
    Set(u32, u32, Edit),
    Master(u32, Edit),
}

pub fn open(
    pid: u32,
    seconds: Option<u64>,
    initial_bus: u32,
) -> Result<(), Box<dyn std::error::Error>> {
    let ui = EngineWindow::new()?;
    let selected = Rc::new(Cell::new(initial_bus));
    let ports = Rc::new(VecModel::<Channel>::default());
    let peaks = Rc::new(VecModel::<i32>::default());
    ui.set_channels(ports.clone().into());
    ui.set_peaks(peaks.clone().into());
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
                let polling = matches!(action, Signal::Poll(..));
                let resizing = matches!(action, Signal::Resize(..));
                let (bus, request) = match action {
                    Signal::Resize(bus, true) => (bus, Request::AddBus),
                    Signal::Resize(bus, false) => (bus, Request::RemoveBus(bus)),
                    Signal::Set(0, i, edit) => (0, Request::Edit(i, edit)),
                    Signal::Poll(bus, src) if src >= 0 && src as u32 != bus => {
                        (bus, Request::Feed(bus, src as u32, None))
                    }
                    Signal::Feed(bus, src, on) => (bus, Request::Feed(bus, src, Some(on))),
                    Signal::Poll(0, _) => (0, Request::Mixer),
                    Signal::Set(bus, i, edit) => (bus, Request::Send(bus, i, edit)),
                    Signal::Master(bus, edit) => (bus, Request::Master(bus, edit)),
                    Signal::Poll(bus, _) => (bus, Request::View(bus)),
                };
                let mut feed_source = match request {
                    Request::Feed(_, src, _) => Some(src),
                    _ => None,
                };
                let reply = send(pid, request)
                    .or_else(|err| {
                        // A different client may have removed the source. Retry a read only.
                        if polling
                            && feed_source.is_some()
                            && err.kind() == std::io::ErrorKind::InvalidInput
                        {
                            feed_source = None;
                            send(pid, Request::View(bus))
                        } else {
                            Err(err)
                        }
                    })
                    .and_then(|s| Snapshot::parse(&s))
                    .and_then(|snapshot| {
                        if snapshot.feed.map(|(src, _)| src) != feed_source
                            || match request {
                                Request::AddBus => snapshot.bus == 0,
                                Request::RemoveBus(_) => snapshot.bus != 0,
                                _ => snapshot.bus != bus,
                            }
                            || snapshot.strips.len() != snapshot.gains.len()
                        {
                            return Err(std::io::ErrorKind::InvalidData.into());
                        }
                        Ok(snapshot)
                    });
                // The single-slot reply channel also bounds pending wakeups.
                if events
                    .send((reply, polling, started, bus, feed_source, resizing))
                    .is_err()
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
    let queue_edit = move |port: Option<u32>, op: i32, value: i32| {
        let view = manual.unwrap();
        let Some(edit) = Edit::decode(op as u32, value as u32) else {
            return;
        };
        if !view.get_connected() {
            return;
        }
        let bus = view.get_bus() as u32;
        let action = match port {
            Some(i) => Signal::Set(bus, i, edit),
            None => Signal::Master(bus, edit),
        };
        if let Err(e) = submit.try_send(action) {
            view.set_progress(
                match e {
                    TrySendError::Full(_) => "Queue full. Retry the adjustment.",
                    TrySendError::Disconnected(_) => "Control worker offline.",
                }
                .into(),
            );
        }
    };
    let queue_edit = Rc::new(queue_edit);
    let channel_edit = queue_edit.clone();
    ui.on_commit(move |i, op, value| {
        if let Ok(port) = u32::try_from(i) {
            channel_edit(Some(port), op, value);
        }
    });
    ui.on_master_edit(move |op, value| queue_edit(None, op, value));
    // Every queued edit carries the bus shown at gesture time. Freeze edits
    // during a switch and ignore old replies until the new row arrives.
    let switcher = tx.clone();
    let switch_view = ui.as_weak();
    let target = selected.clone();
    let nav = ui.as_weak();
    ui.on_move_source(move |step| {
        let view = nav.unwrap();
        if !view.get_connected() || !matches!(step, -1 | 1) {
            return;
        }
        let index = if step < 0 {
            view.get_previous_source()
        } else {
            view.get_next_source()
        };
        if view.get_send_ready() && index >= 0 {
            view.set_sender_id(index);
            view.set_send_ready(false);
            view.set_send_error("".into());
        }
    });
    let wire = tx.clone();
    let patch_view = ui.as_weak();
    ui.on_change_send(move || {
        let view = patch_view.unwrap();
        if !view.get_connected() || !view.get_send_ready() {
            return;
        }
        let dest = view.get_bus();
        let src = view.get_sender_id();
        if src < 0 || src == dest {
            return;
        }
        if wire
            .try_send(Signal::Feed(
                dest as u32,
                src as u32,
                !view.get_send_active(),
            ))
            .is_ok()
        {
            view.set_send_ready(false);
            view.set_send_error("".into());
        } else {
            view.set_send_error("Queue full. Retry the bus send.".into());
        }
    });
    let resizing = Rc::new(Cell::new(false));
    let pending_resize = resizing.clone();
    let resize = tx.clone();
    let layout = ui.as_weak();
    ui.on_resize_buses(move |add| {
        let view = layout.unwrap();
        if !view.get_connected()
            || (!add && (view.get_bus() == 0 || view.get_monitored() || view.get_patched()))
        {
            return;
        }
        if resize
            .try_send(Signal::Resize(view.get_bus() as u32, add))
            .is_ok()
        {
            pending_resize.set(true);
            view.set_connected(false);
            view.set_send_ready(false);
            view.set_send_error("".into());
            view.set_state("Updating buses".into());
        } else {
            view.set_progress("Queue busy. Retry the layout edit.".into());
        }
    });
    ui.on_select_bus(move |index| {
        let view = switch_view.unwrap();
        if !view.get_connected()
            || index < 0
            || (index != view.get_next_bus() && index != view.get_previous_bus())
        {
            return;
        }
        if switcher.try_send(Signal::Poll(index as u32, -1)).is_ok() {
            view.set_send_ready(false);
            view.set_send_error("".into());
            view.set_confirm_removal(-1);
            target.set(index as u32);
            view.set_connected(false);
            view.set_state("Switching bus".into());
        } else {
            view.set_progress("Queue busy. Retry the bus selection.".into());
        }
    });
    let online = connected.clone();
    let pending = waiting.clone();
    let poller = tx.clone();
    let retry = selected.clone();
    let refresh_view = ui.as_weak();
    ui.on_refresh(move || {
        if !pending.get()
            && poller
                .try_send(Signal::Poll(
                    retry.get(),
                    refresh_view.unwrap().get_sender_id(),
                ))
                .is_ok()
        {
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
    let requested = selected.clone();
    ui.on_reply_ready(move || {
        let Some(view) = weak.upgrade() else {
            return;
        };
        if let Ok((reply, polling, started, bus, feed_source, resized)) = responses.try_recv() {
            if polling {
                waiting.set(false);
            }
            // A poll already in flight cannot unlock the controls during an edit.
            if resized {
                resizing.set(false);
            } else if resizing.get() {
                return;
            }
            if bus != requested.get() {
                return;
            }
            match reply {
                Ok(snapshot) => {
                    let bus = snapshot.bus;
                    let [prev, next, back, ahead, first_source] = snapshot.navigation;
                    view.set_monitored(snapshot.removal_guard == Some(RemovalGuard::Monitor));
                    view.set_patched(snapshot.removal_guard == Some(RemovalGuard::Send));
                    if snapshot.removal_guard.is_some()
                        || view.get_bus() != bus as i32
                        || view.get_buses() != snapshot.buses as i32
                    {
                        view.set_confirm_removal(-1);
                    }
                    view.set_previous_bus(prev);
                    view.set_next_bus(next);
                    if resized {
                        requested.set(bus);
                        view.set_sender_id(-1);
                    }
                    if view.get_bus() != snapshot.bus as i32
                        || view.get_buses() != snapshot.buses as i32
                    {
                        view.set_bus(snapshot.bus as i32);
                        view.set_buses(snapshot.buses as i32);
                        last = None;
                    }
                    if snapshot.buses == 1 || (polling && snapshot.feed.is_none()) {
                        view.set_sender_id(first_source);
                        view.set_send_ready(false);
                    }
                    if let Some((src, on)) = snapshot
                        .feed
                        .filter(|(src, _)| *src as i32 == view.get_sender_id())
                    {
                        view.set_previous_source(back);
                        view.set_next_source(ahead);
                        view.set_send_active(on);
                        view.set_send_ready(true);
                        if trace {
                            println!(
                                "link={src}>{bus} on={} applied={}",
                                u8::from(on),
                                snapshot.applied
                            );
                        }
                    }
                    if !connected.replace(true) || !view.get_connected() {
                        view.set_connected(true);
                        view.set_state(format!("Connected  ·  PID {pid}").into());
                    }
                    let any_solo = snapshot.strips.iter().any(|s| s.solo());
                    let rows = snapshot.strips.iter().map(|s| {
                        let routes = s.routes();
                        let pre = s.pre_fader();
                        Channel {
                            gain: s.gain() as i32,
                            balance: s.balance(),
                            muted: s.muted(),
                            solo: s.solo(),
                            inverted: s.inverted(),
                            pre_ll: pre & 1 != 0,
                            pre_rl: pre & 2 != 0,
                            pre_lr: pre & 4 != 0,
                            pre_rr: pre & 8 != 0,
                            ll: routes & 1 != 0,
                            rl: routes & 2 != 0,
                            lr: routes & 4 != 0,
                            rr: routes & 8 != 0,
                            suppressed: any_solo && !s.solo(),
                        }
                    });
                    let readings = snapshot
                        .inputs
                        .iter()
                        .map(|&v| rustmixer_lab::audio::level(v).unwrap_or(-60));
                    if ports.row_count() != snapshot.strips.len() {
                        peaks.set_vec(readings.collect::<Vec<_>>());
                        ports.set_vec(rows.collect::<Vec<_>>());
                    } else {
                        for (i, (channel, level)) in rows.zip(readings).enumerate() {
                            if ports.row_data(i) != Some(channel.clone()) {
                                ports.set_row_data(i, channel);
                            }
                            if peaks.row_data(i) != Some(level) {
                                peaks.set_row_data(i, level);
                            }
                        }
                    }
                    let peak = rustmixer_lab::audio::level(snapshot.peak).unwrap_or(-60);
                    if view.get_master_gain() != snapshot.master.gain() as i32 {
                        view.set_master_gain(snapshot.master.gain() as i32);
                    }
                    if view.get_master_muted() != snapshot.master.muted() {
                        view.set_master_muted(snapshot.master.muted());
                    }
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
                                "{}engine_frames={} applied={} master={} ipc_us={}",
                                if bus == 0 {
                                    String::new()
                                } else {
                                    format!("bus={bus} ")
                                },
                                snapshot.frames,
                                snapshot.applied,
                                snapshot.master.word(),
                                started.elapsed().as_micros()
                            );
                        }
                        last = Some(stats);
                    }
                }
                Err(err) if resized => {
                    view.set_state(format!("Connected  ·  PID {pid}").into());
                    view.set_connected(true);
                    let message = match err.kind() {
                        std::io::ErrorKind::WouldBlock => "Routing is changing. Retry shortly.",
                        std::io::ErrorKind::InvalidInput => {
                            "Check the playback bus and disconnect all sends before removing a bus."
                        }
                        _ => "Check the current buses before retrying.",
                    };
                    view.set_send_error(message.into());
                }
                Err(err)
                    if polling
                        && bus != 0
                        && err.kind() == std::io::ErrorKind::InvalidInput
                        && connected.get() =>
                {
                    requested.set(0);
                    view.set_sender_id(-1);
                    view.set_connected(false);
                    view.set_state("Bus removed. Returning to Main".into());
                }
                Err(err)
                    if feed_source.is_some()
                        && !polling
                        && matches!(
                            err.kind(),
                            std::io::ErrorKind::InvalidInput | std::io::ErrorKind::WouldBlock
                        ) =>
                {
                    view.set_send_error(err.to_string().into());
                }
                Err(_) => {
                    connected.set(false);
                    view.set_confirm_removal(-1);
                    view.set_connected(false);
                    view.set_db(-60);
                    view.set_state(format!("Bus {bus} unavailable").into());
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
            && tx
                .try_send(Signal::Poll(selected.get(), view.get_sender_id()))
                .is_ok()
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
