//! A dotLottie's state machines (its `s/` files) as Zuri state machines, in the artboard
//! of the animation they play: after the dotLottie 2.0 specification
//! (<https://dotlottie.io/spec/2.0/>, its State Machines).

use super::free;
use serde_json::{json, Value as J};
use std::collections::BTreeSet;

/// `machine`, called `called`, into `artboard`: the one `lottie::lottie` made of `lottie`,
/// the animation of the archive whose id is `id`. What of it is not taken goes to `notes`.
pub fn state_machine(artboard: &mut J, lottie: &J, id: &str, called: &str, machine: &J, notes: &mut BTreeSet<&'static str>) {
    let Some(children) = artboard["children"].as_array_mut() else { return };
    let list = |key: &str| machine[key].as_array().map_or(&[][..], Vec::as_slice);
    let (inputs, states, interactions) = (list("inputs"), list("states"), list("interactions"));
    // What it has that Zuri takes: the states and inputs that are written, by name. A way, a
    // guard or an action naming anything else is left out (said), and so is a machine whose
    // initial state is not one of them.
    let kept: BTreeSet<&str> =
        states.iter().filter(|s| matches!(s["type"].as_str(), Some("PlaybackState" | "GlobalState"))).filter_map(|s| s["name"].as_str()).collect();
    if states.iter().any(|s| s["name"].is_string() && !kept.contains(s["name"].as_str().unwrap_or(""))) {
        notes.insert("a state machine's states other than playback and global ones");
    }
    let initial = machine["initial"].as_str().unwrap_or("");
    if !kept.contains(initial) {
        notes.insert("a state machine whose initial state it does not have");
        return;
    }
    let mut properties = Vec::new();
    for input in inputs {
        let Some(name) = input["name"].as_str() else { continue };
        let (kind, value) = match input["type"].as_str() {
            Some("Event") => ("trigger", J::Null),
            Some("Boolean") => ("bool", json!(input["value"] == true)),
            Some("Numeric") => ("number", json!(input["value"].as_f64().unwrap_or(0.0))),
            Some("String") => ("string", json!(input["value"].as_str().unwrap_or(""))),
            _ => {
                notes.insert("a state machine's inputs other than events, booleans, numbers and strings");
                continue;
            }
        };
        let mut p = json!({ "type": "Property", "name": name, "valueType": kind });
        if !value.is_null() {
            p["value"] = value;
        }
        properties.push(p);
    }
    let has: BTreeSet<String> = properties.iter().filter_map(|p| p["name"].as_str().map(String::from)).collect();
    let mut events: Vec<J> = Vec::new();
    let act = |actions: &J, events: &mut Vec<J>, notes: &mut BTreeSet<&'static str>| act(actions, inputs, &has, events, notes);

    // Its states, each playing a stretch of the timeline of its own (by its segment, a
    // marker; the whole without one, as the specification falls back to), as it says to; and
    // their ways out, guarded ones first, then those with none (the specification's
    // fallbacks), each with the actions of the state it leaves and of the one it comes to.
    // ponytail: a state's Animation is the timeline's Tracks again (the Keys about its
    // stretch), one for each state: two states of one segment have it twice. One for each
    // (segment, loop, cues) where that matters.
    let timeline = children.iter().find(|c| c["type"] == "Animation").cloned().unwrap_or_else(|| {
        let fps = lottie["fr"].as_f64().filter(|fps| *fps > 0.0).unwrap_or(60.0);
        json!({ "fps": fps, "duration": (lottie["op"].as_f64().unwrap_or(0.0) - lottie["ip"].as_f64().unwrap_or(0.0)).max(1.0) })
    });
    let start = lottie["ip"].as_f64().unwrap_or(0.0);
    let marker = |name: &str| {
        let m = lottie["markers"].as_array()?.iter().find(|m| m["cm"] == name)?;
        Some((m["tm"].as_f64()? - start, m["dr"].as_f64()?))
    };
    let taken = |children: &[J], kind: &str, name: &str| children.iter().any(|c| c["type"] == kind && c["name"] == name);
    let (fps, whole) = (timeline["fps"].clone(), timeline["duration"].as_f64().unwrap_or(0.0));
    let tracks = timeline["children"].as_array().map_or(&[][..], Vec::as_slice).iter().filter(|t| t["type"] == "Track");
    let entry_of = |name: &str| states.iter().find(|s| s["name"] == name).map_or(J::Null, |s| s["entryActions"].clone());
    let entry = free("entry".into(), |n| kept.contains(n));
    let into = json!({ "type": "Transition", "to": initial, "children": act(&entry_of(initial), &mut events, notes) });
    let mut layer = vec![json!({ "type": "State", "name": entry, "kind": "entry", "children": [into] })];
    let (mut made, mut lengths) = (Vec::<J>::new(), std::collections::HashMap::new());
    for state in states.iter().filter(|s| s["name"].as_str().is_some_and(|n| kept.contains(n))) {
        let name = state["name"].as_str().unwrap_or("");
        let mut o = json!({ "type": "State", "name": name });
        if state["type"] == "GlobalState" {
            o["kind"] = json!("any");
            // (A state's exit actions are on its own ways out, not on a global state's.)
            if state["transitions"].as_array().is_some_and(|t| !t.is_empty())
                && states.iter().any(|s| s["exitActions"].as_array().is_some_and(|a| !a.is_empty()))
            {
                notes.insert("a state's exit actions where a global state's way leaves it");
            }
        } else {
            if state["animation"].as_str().is_some_and(|a| a != id) {
                notes.insert("a state machine's states that play another animation of the archive (they play this one)");
            }
            let (from, length) = state["segment"].as_str().and_then(marker).unwrap_or((0.0, whole));
            let (mode, looped) = (state["mode"].as_str().unwrap_or("Forward"), state["loop"] == true);
            let bounce = mode.ends_with("Bounce");
            let looping = if !looped {
                "oneshot"
            } else if bounce {
                "pingpong"
            } else {
                "loop"
            };
            if bounce && !looped {
                notes.insert("a state that bounces once (it plays one way)");
            }
            if !state["loopCount"].is_null() && looped {
                notes.insert("a state's count of loops (it loops on)");
            }
            // (One that does not play when it is entered stands at its start.)
            let speed =
                if state["autoplay"] == false { 0.0 } else { state["speed"].as_f64().unwrap_or(1.0) * if mode.starts_with("Reverse") { -1.0 } else { 1.0 } };
            let animation = free(format!("{called} {name}"), |n| taken(children, "Animation", n) || made.iter().any(|m| m["name"] == n));
            made.push(json!({ "type": "Animation", "name": animation, "fps": fps, "duration": length, "loop": looping,
                "children": tracks.clone().map(|t| stretch(t, from, length)).collect::<Vec<J>>() }));
            lengths.insert(name, (animation.clone(), length, looping, speed < 0.0));
            o["animation"] = json!(animation);
            if speed != 1.0 {
                o["speed"] = json!(speed);
            }
        }
        let mut ways: Vec<&J> = state["transitions"].as_array().into_iter().flatten().filter(|_| state["final"] != true).collect();
        ways.sort_by_key(|t| t["guards"].as_array().is_none_or(Vec::is_empty));
        let mut out = Vec::new();
        for t in ways {
            let Some(to) = t["toState"].as_str().filter(|to| kept.contains(to)) else {
                notes.insert("a state machine's ways to a state it does not have");
                continue;
            };
            let mut way = json!({ "type": "Transition", "to": to });
            if t["type"] == "Tweened" {
                way["blend"] = json!(t["duration"].as_f64().unwrap_or(0.0));
                if let Some([x1, y1, x2, y2]) = t["easing"].as_array().map(Vec::as_slice) {
                    for (key, v) in [("easeX1", x1), ("easeY1", y1), ("easeX2", x2), ("easeY2", y2)] {
                        way[key] = v.clone();
                    }
                    way["interp"] = json!("cubic");
                }
            }
            let mut inside: Vec<J> = t["guards"].as_array().into_iter().flatten().filter_map(|g| condition(g, &has, notes)).collect();
            inside.extend(act(&state["exitActions"], &mut events, notes));
            inside.extend(act(&entry_of(to), &mut events, notes));
            way["children"] = json!(inside);
            out.push(way);
        }
        o["children"] = json!(out);
        layer.push(o);
    }

    // Its interactions: the pointer's as Listeners on the whole artboard; a state's end, or
    // each of its laps, as an Event its Animation's last frame reports, that a Listener hears.
    let mut listeners = Vec::new();
    for i in interactions {
        let event = match i["type"].as_str() {
            Some("Click") => "click",
            Some("PointerDown") => "down",
            Some("PointerUp") => "up",
            Some("PointerEnter") => "enter",
            Some("PointerExit") => "exit",
            Some("PointerMove") => "move",
            Some(kind @ ("OnComplete" | "OnLoopComplete")) => {
                let Some((animation, length, looping, backwards)) = i["stateName"].as_str().and_then(|s| lengths.get(s)).cloned() else { continue };
                // (A loop does not complete; a bounce's lap ends where it began; a cue is not
                // passed by time that runs backwards.)
                if kind == "OnLoopComplete" && looping == "pingpong" || backwards {
                    notes.insert("the end, or the laps, of a state that bounces or plays backwards");
                    continue;
                }
                if kind == "OnComplete" && looping != "oneshot" {
                    continue;
                }
                let heard = format!("{animation} ends");
                if !events.iter().any(|e| e["name"] == heard.as_str()) {
                    events.push(json!({ "type": "Event", "name": heard }));
                    if let Some(a) = made.iter_mut().find(|m| m["name"] == animation.as_str()) {
                        let cues = a["children"].as_array_mut().expect("an Animation has children");
                        cues.push(json!({ "type": "Cue", "frame": length, "emit": heard }));
                    }
                }
                listeners.push(json!({ "type": "Listener", "event": "event", "hears": heard, "children": act(&i["actions"], &mut events, notes) }));
                continue;
            }
            _ => {
                notes.insert("a state machine's interactions other than the pointer's and a state's end");
                continue;
            }
        };
        if i["layerName"].is_string() {
            notes.insert("pointer interactions on one layer (they are on the whole animation)");
        }
        listeners.push(json!({ "type": "Listener", "event": event, "children": act(&i["actions"], &mut events, notes) }));
    }

    let name = free(machine["name"].as_str().unwrap_or(called).to_string(), |n| taken(children, "StateMachine", n));
    let mut inside = vec![json!({ "type": "Layer", "name": "states", "children": layer })];
    inside.extend(listeners);
    // (The view model the artboard has, or one of its own.)
    match children.iter_mut().find(|c| c["type"] == "ViewModel") {
        Some(vm) => {
            let have = vm["children"].as_array_mut().expect("a ViewModel has children");
            for p in properties {
                match have.iter().find(|h| h["name"] == p["name"]) {
                    Some(h) if h["valueType"] != p["valueType"] => drop(notes.insert("inputs of state machines of one name and two kinds (the first is kept)")),
                    Some(_) => {}
                    None => have.push(p),
                }
            }
        }
        None => children.insert(0, json!({ "type": "ViewModel", "name": "inputs", "children": properties })),
    }
    for e in events {
        if !taken(children, "Event", e["name"].as_str().unwrap_or("")) {
            children.push(e);
        }
    }
    children.extend(made);
    children.push(json!({ "type": "StateMachine", "name": name, "children": inside }));
}

/// A guard as a Condition: an event's trigger, or its input compared with a value or with
/// another input (`$name`).
fn condition(guard: &J, has: &BTreeSet<String>, notes: &mut BTreeSet<&'static str>) -> Option<J> {
    let other = guard["compareTo"].as_str().and_then(|c| c.strip_prefix('$'));
    let Some(input) = guard["inputName"].as_str().filter(|i| has.contains(*i) && other.is_none_or(|o| has.contains(o))) else {
        notes.insert("a state machine's guards and actions on inputs it does not have");
        return None;
    };
    if guard["type"] == "Event" {
        return Some(json!({ "type": "Condition", "input": input }));
    }
    let op = match guard["conditionType"].as_str().map(str::to_ascii_lowercase).as_deref() {
        Some("equal" | "equals") => "eq",
        Some("notequal") => "ne",
        Some("greaterthan") => "gt",
        Some("greaterthanorequal") => "ge",
        Some("lessthan") => "lt",
        Some("lessthanorequal") => "le",
        _ => {
            notes.insert("a state machine's guards of a kind of comparison it does not name");
            return None;
        }
    };
    let mut o = json!({ "type": "Condition", "input": input, "op": op });
    match &guard["compareTo"] {
        _ if other.is_some() => o["with"] = json!(other),
        J::Bool(b) => o["value"] = json!(i32::from(*b)),
        value => o["value"] = value.clone(),
    }
    Some(o)
}

/// A Track of the timeline for an Animation of its `length` frames from frame `from`: its
/// Keys moved back by `from`, those far outside it left out (the one before it and the one
/// after it stay, so what is between them is as it was).
fn stretch(track: &J, from: f64, length: f64) -> J {
    let keys = track["children"].as_array().map_or(&[][..], Vec::as_slice);
    let at = |k: &J| k["frame"].as_f64().unwrap_or(0.0) - from;
    let first = keys.iter().rposition(|k| at(k) <= 0.0).unwrap_or(0);
    let last = keys.iter().position(|k| at(k) >= length).unwrap_or(keys.len().saturating_sub(1));
    let mut t = track.clone();
    t["children"] = keys
        .get(first..=last.max(first))
        .unwrap_or(&[])
        .iter()
        .map(|k| {
            let mut k = k.clone();
            k["frame"] = crate::lottie::num(at(&k));
            k
        })
        .collect();
    t
}

/// Actions as Action children of a Transition or Listener, and Emits of the Events they
/// report (in `events`, once each).
fn act(actions: &J, inputs: &[J], has: &BTreeSet<String>, events: &mut Vec<J>, notes: &mut BTreeSet<&'static str>) -> Vec<J> {
    let mut out = Vec::new();
    for a in actions.as_array().into_iter().flatten() {
        let input = a["inputName"].as_str().unwrap_or("");
        if !a["inputName"].is_null() && !has.contains(input) {
            notes.insert("a state machine's guards and actions on inputs it does not have");
            continue;
        }
        if a["value"].as_str().is_some_and(|v| v.starts_with('$')) && a["type"] != "SetString" {
            notes.insert("a state machine's actions whose value is another input's");
            continue;
        }
        let action = |action: &str, value: Option<J>| {
            let mut o = json!({ "type": "Action", "input": input, "action": action });
            if let Some(value) = value {
                o["value"] = value;
            }
            o
        };
        let mut emit = |event: J| {
            let name = event["name"].clone();
            events.push(event);
            json!({ "type": "Emit", "emit": name })
        };
        out.push(match a["type"].as_str() {
            Some("Fire") => action("fire", None),
            Some("SetNumeric") => action("set", Some(json!(a["value"].as_f64().unwrap_or(0.0)))),
            Some("SetBoolean") => action("set", Some(json!(i32::from(a["value"] != false)))),
            Some("SetString") => action("set", Some(json!(a["value"].as_str().unwrap_or("")))),
            Some("Toggle") => action("toggle", None),
            Some("Increment") => action("add", Some(json!(a["value"].as_f64().unwrap_or(1.0)))),
            Some("Decrement") => action("add", Some(json!(-a["value"].as_f64().unwrap_or(1.0)))),
            // (Back to where it began; an event has nothing to go back to.)
            Some("Reset") => match inputs.iter().find(|i| i["name"] == input).map(|i| &i["value"]) {
                Some(J::Bool(b)) => action("set", Some(json!(i32::from(*b)))),
                Some(value) if !value.is_null() => action("set", Some(value.clone())),
                _ => continue,
            },
            Some("OpenUrl") => {
                let url = a["url"].as_str().unwrap_or("");
                let target = match a["target"].as_str() {
                    Some("_self") => "self",
                    Some("_parent") => "parent",
                    Some("_top" | "_unfencedTop") => "top",
                    _ => "blank",
                };
                emit(json!({ "type": "Event", "name": format!("open {url}"), "url": url, "urlTarget": target }))
            }
            Some("FireCustomEvent") => emit(json!({ "type": "Event", "name": a["value"].as_str().unwrap_or("custom") })),
            _ => {
                notes.insert("a state machine's actions that set the frame, the progress or the theme");
                continue;
            }
        });
    }
    out
}
