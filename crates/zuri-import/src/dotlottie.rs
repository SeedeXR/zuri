//! A dotLottie's state machines (its `s/` files) as Zuri state machines, in the artboard
//! of the animation they play: after the dotLottie 2.0 specification
//! (<https://dotlottie.io/spec/2.0/>, its State Machines).

use super::free;
use serde_json::{json, Value as J};
use std::collections::BTreeSet;

/// `machine`, called `called`, into `artboard`: the one `lottie::lottie` made of `lottie`,
/// the animation of the archive whose id is `id`. What of it is not taken goes to `notes`.
/// `renamed`: the inputs of the machines before it made their own (by name and kind), which
/// this one's of that name and kind are. `room`: how many keys its states' Animations may yet
/// have (each has the timeline's again).
#[allow(clippy::too_many_arguments)]
pub fn state_machine(
    artboard: &mut J,
    lottie: &J,
    id: &str,
    called: &str,
    machine: &J,
    theming: Option<&Theming>,
    renamed: &mut std::collections::HashMap<(String, &'static str), String>,
    room: &mut usize,
    notes: &mut BTreeSet<&'static str>,
) {
    // (The timeline the importer made is the Animation named as the artboard is.)
    let timeline_name = artboard["name"].clone();
    let Some(children) = artboard["children"].as_array_mut() else { return };
    let list = |key: &str| machine[key].as_array().map_or(&[][..], Vec::as_slice);
    let (inputs, states, interactions) = (list("inputs"), list("states"), list("interactions"));
    // What it has that Zuri takes: the states and inputs that are written, by name. A way, a
    // guard or an action naming anything else is left out (said), and so is a machine whose
    // initial state is not one that plays. Its states' names, where another machine of the
    // artboard has them, are made its own (Zuri finds a State by its name in the artboard).
    let playing = |s: &&J| s["type"] == "PlaybackState";
    let targets: BTreeSet<&str> = states.iter().filter(playing).filter_map(|s| s["name"].as_str()).collect();
    let kept: BTreeSet<&str> = states.iter().filter(|s| playing(s) || s["type"] == "GlobalState").filter_map(|s| s["name"].as_str()).collect();
    if states.iter().any(|s| s["name"].is_string() && !kept.contains(s["name"].as_str().unwrap_or(""))) {
        notes.insert("a state machine's states other than playback and global ones");
    }
    let initial = machine["initial"].as_str().unwrap_or("");
    if !targets.contains(initial) {
        notes.insert("a state machine whose initial state it does not have (or one that plays nothing)");
        return;
    }
    let mut named: BTreeSet<String> = children.iter().filter(|c| c["type"] == "StateMachine").flat_map(state_names).collect();
    let mut zuri: std::collections::HashMap<&str, String> = std::collections::HashMap::new();
    // (Zuri's entry first, apart: a state of the file may be called that too.)
    let entry = claim(&mut named, "entry".into());
    for name in kept.iter().copied() {
        zuri.insert(name, claim(&mut named, name.to_string()));
    }
    let to_zuri = |name: &str| zuri.get(name).cloned().unwrap_or_default();

    // Its inputs: the view model's Properties (one view model for all the machines; a `/`,
    // which parts a host's path, is a `-`).
    // (Into a view model `inputs`, an input of another machine of its name and kind is shared; a
    // name another view model has, the slots' or `theme`, is made the input's own, said.)
    let props = |vm: &J| {
        vm["children"].as_array().into_iter().flatten().filter_map(|p| Some((p["name"].as_str()?.to_string(), p["valueType"].clone()))).collect::<Vec<_>>()
    };
    let shared: Vec<(String, J)> = children.iter().filter(|c| c["type"] == "ViewModel" && c["name"] == "inputs").flat_map(props).collect();
    let others: BTreeSet<String> = children.iter().filter(|c| c["type"] == "ViewModel" && c["name"] != "inputs").flat_map(props).map(|p| p.0).collect();
    let mut has: Inputs = std::collections::HashMap::new();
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
        if name.contains('/') {
            notes.insert("a state machine's inputs whose names have a `/` (it is a `-`)");
        }
        let mut zuri_name = name.replace('/', "-");
        // (A name another machine's input was made into is that input's, not this one's.)
        let clash = |n: &str| {
            others.contains(n) || shared.iter().any(|(s, k)| s == n && k != kind) || has.values().any(|h| h.0 == n) || renamed.values().any(|r| r == n)
        };
        if clash(&zuri_name) {
            notes.insert("a state machine's inputs of a name the animation's view model has (made their own: `-2`)");
            // (Another machine's input made its own the same way, of the same kind, is this one.)
            zuri_name = match renamed.get(&(name.to_string(), kind)) {
                Some(before) => before.clone(),
                None => free(zuri_name, |n| clash(n) || shared.iter().any(|(s, _)| s == n)),
            };
            renamed.insert((name.to_string(), kind), zuri_name.clone());
        }
        let mut p = json!({ "type": "Property", "name": zuri_name, "valueType": kind });
        if !value.is_null() {
            p[text_key(&value)] = value.clone();
        }
        properties.push(p);
        has.insert(name.to_string(), (zuri_name, kind, value));
    }
    let mut events: Vec<J> = Vec::new();

    // Its states, each playing a stretch of the timeline of its own (by its segment, a
    // marker; the whole without one, as the specification falls back to), as it says to; and
    // their ways out, guarded ones first, then those with none (the specification's
    // fallbacks), each with the actions of the state it leaves and of the one it comes to.
    // ponytail: a state's Animation is the timeline's Tracks again (the Keys about its
    // stretch), one for each state: two states of one segment have it twice. One for each
    // (segment, loop, cues) where that matters.
    let timeline = children.iter().find(|c| c["type"] == "Animation" && c["name"] == timeline_name).cloned().unwrap_or_else(|| {
        let fps = lottie["fr"].as_f64().filter(|fps| *fps > 0.0).unwrap_or(60.0);
        json!({ "fps": fps, "duration": (lottie["op"].as_f64().unwrap_or(0.0) - lottie["ip"].as_f64().unwrap_or(0.0)).max(1.0) })
    });
    let start = lottie["ip"].as_f64().unwrap_or(0.0);
    let marker = |name: &str| {
        let m = lottie["markers"].as_array()?.iter().find(|m| m["cm"] == name)?;
        Some((m["tm"].as_f64()? - start, m["dr"].as_f64()?))
    };
    let (fps, whole) = (timeline["fps"].clone(), timeline["duration"].as_f64().unwrap_or(0.0));
    let tracks = timeline["children"].as_array().map_or(&[][..], Vec::as_slice).iter().filter(|t| t["type"] == "Track");
    let entry_of = |name: &str| states.iter().find(|s| s["name"] == name).map_or(J::Null, |s| s["entryActions"].clone());
    let into = json!({ "type": "Transition", "to": to_zuri(initial), "children": act(&entry_of(initial), &has, theming, &mut events, notes) });
    let mut layer = vec![json!({ "type": "State", "name": entry, "kind": "entry", "children": [into] })];
    let (mut made, mut lengths) = (Vec::<J>::new(), std::collections::HashMap::new());
    for state in states.iter().filter(|s| s["name"].as_str().is_some_and(|n| kept.contains(n))) {
        let name = state["name"].as_str().unwrap_or("");
        let mut o = json!({ "type": "State", "name": to_zuri(name) });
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
            let mut stretched = Vec::new();
            for track in tracks.clone() {
                // (None past the room there is: a small archive may have a thousand states of one long timeline.)
                let Some(left) = room.checked_sub(track["children"].as_array().map_or(0, Vec::len) + 1) else {
                    notes.insert("a state machine's states past what an archive may have of its timeline (they stand still)");
                    *room = 0;
                    break;
                };
                stretched.push(stretch(track, from, length));
                *room = left;
            }
            made.push(json!({ "type": "Animation", "name": animation, "fps": fps, "duration": length, "loop": looping, "children": stretched }));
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
            let Some(to) = t["toState"].as_str().filter(|to| targets.contains(to)) else {
                notes.insert("a state machine's ways to a state it does not have (or one that plays nothing)");
                continue;
            };
            // (Each of its guards taken, or the way is not: one without would fire at once.)
            let Some(mut inside) = t["guards"].as_array().into_iter().flatten().map(|g| condition(g, &has, notes)).collect::<Option<Vec<J>>>() else {
                notes.insert("a state machine's ways with a guard it cannot take (left out)");
                continue;
            };
            let mut way = json!({ "type": "Transition", "to": to_zuri(to) });
            if t["type"] == "Tweened" {
                way["blend"] = json!(t["duration"].as_f64().unwrap_or(0.0));
                if let Some([x1, y1, x2, y2]) = t["easing"].as_array().map(Vec::as_slice) {
                    for (key, v) in [("easeX1", x1), ("easeY1", y1), ("easeX2", x2), ("easeY2", y2)] {
                        way[key] = v.clone();
                    }
                    way["interp"] = json!("cubic");
                }
            }
            inside.extend(act(&state["exitActions"], &has, theming, &mut events, notes));
            inside.extend(act(&entry_of(to), &has, theming, &mut events, notes));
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
                listeners
                    .push(json!({ "type": "Listener", "event": "event", "hears": heard, "children": act(&i["actions"], &has, theming, &mut events, notes) }));
                continue;
            }
            _ => {
                notes.insert("a state machine's interactions other than the pointer's and a state's end");
                continue;
            }
        };
        // (On a layer by its name: the Node the importer put about it; or else on the whole.)
        let mut listener = json!({ "type": "Listener", "event": event, "children": act(&i["actions"], &has, theming, &mut events, notes) });
        if let Some(layer) = i["layerName"].as_str() {
            if has_node(children, layer) {
                listener["target"] = json!(layer);
            } else {
                notes.insert("pointer interactions on a layer the animation does not have (they are on the whole animation)");
            }
        }
        listeners.push(listener);
    }

    let name = free(machine["name"].as_str().unwrap_or(called).to_string(), |n| taken(children, "StateMachine", n));
    let mut inside = vec![json!({ "type": "Layer", "name": "states", "children": layer })];
    inside.extend(theming.map(|t| theme_layer(t, &mut named)));
    inside.extend(listeners);
    match children.iter_mut().find(|c| c["type"] == "ViewModel" && c["name"] == "inputs") {
        Some(vm) => {
            let have = vm["children"].as_array_mut().expect("a ViewModel has children");
            have.extend(properties.into_iter().filter(|p| !shared.iter().any(|(s, _)| p["name"] == s.as_str())).collect::<Vec<_>>());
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

/// A machine's inputs by their dotLottie names: the Property's name, its kind, its value at
/// the start.
type Inputs = std::collections::HashMap<String, (String, &'static str, J)>;

/// Whether a Node of that `name` is among `nodes` or in them.
fn has_node(nodes: &[J], name: &str) -> bool {
    nodes.iter().any(|n| n["type"] == "Node" && n["name"] == name || n["children"].as_array().is_some_and(|c| has_node(c, name)))
}

/// Whether `children` has a `kind` of that `name`.
fn taken(children: &[J], kind: &str, name: &str) -> bool {
    children.iter().any(|c| c["type"] == kind && c["name"] == name)
}

/// `name`, or the first free one after it, taken into `named`.
fn claim(named: &mut BTreeSet<String>, name: String) -> String {
    let name = free(name, |n| named.contains(n));
    named.insert(name.clone());
    name
}

/// The names of the States of a StateMachine already written.
fn state_names(machine: &J) -> Vec<String> {
    let layers = machine["children"].as_array().into_iter().flatten().filter(|c| c["type"] == "Layer");
    layers.flat_map(|l| l["children"].as_array().into_iter().flatten()).filter_map(|s| s["name"].as_str().map(String::from)).collect()
}

/// Where a value is written: a string that begins with `#` as `textValue` (it would be read
/// as a color).
fn text_key(value: &J) -> &'static str {
    if value.as_str().is_some_and(|v| v.starts_with('#')) {
        "textValue"
    } else {
        "value"
    }
}

/// A guard as a Condition: an event's trigger, or its input compared with a value or with
/// another input (`$name`). None, said, where it cannot be.
fn condition(guard: &J, has: &Inputs, notes: &mut BTreeSet<&'static str>) -> Option<J> {
    let other = guard["compareTo"].as_str().and_then(|c| c.strip_prefix('$'));
    let found = |name: &str| has.get(name).map(|h| h.0.clone());
    let Some(input) = guard["inputName"].as_str().and_then(found).filter(|_| other.is_none_or(|o| has.contains_key(o))) else {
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
        _ if other.is_some() => o["with"] = json!(other.and_then(found)),
        J::Bool(b) => o["value"] = json!(i32::from(*b)),
        J::Null => {
            notes.insert("a state machine's guards that compare with nothing");
            return None;
        }
        value => o[text_key(value)] = value.clone(),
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
/// report (in `events`).
fn act(actions: &J, has: &Inputs, theming: Option<&Theming>, events: &mut Vec<J>, notes: &mut BTreeSet<&'static str>) -> Vec<J> {
    let mut out = Vec::new();
    for a in actions.as_array().into_iter().flatten() {
        let named = a["inputName"].as_str();
        let input = match named.map(|n| has.get(n)) {
            Some(None) => {
                notes.insert("a state machine's guards and actions on inputs it does not have");
                continue;
            }
            Some(Some(found)) => Some(found),
            None => None,
        };
        if a["value"].as_str().is_some_and(|v| v.starts_with('$')) && a["type"] != "SetString" {
            notes.insert("a state machine's actions whose value is another input's");
            continue;
        }
        let action = |action: &str, value: Option<J>| {
            let mut o = json!({ "type": "Action", "input": input.map_or("", |i| i.0.as_str()), "action": action });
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
            Some("Toggle") => action("toggle", None),
            Some("Increment") => action("add", Some(json!(a["value"].as_f64().unwrap_or(1.0)))),
            Some("Decrement") => action("add", Some(json!(-a["value"].as_f64().unwrap_or(1.0)))),
            // (Back to the value it was given at the start; an event has none to go back to.
            // A string's is not one an Action can set.)
            Some("Reset") => match input {
                Some((_, "bool", J::Bool(b))) => action("set", Some(json!(i32::from(*b)))),
                Some((_, "number", value)) => action("set", Some(value.clone())),
                Some((_, "string", _)) => {
                    notes.insert("a state machine's actions that set a string");
                    continue;
                }
                _ => continue,
            },
            Some("SetString") => {
                notes.insert("a state machine's actions that set a string");
                continue;
            }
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
            // (A theme by its place among the theme input's Options.)
            Some("SetTheme") => match theming.and_then(|t| Some((t, 1 + t.themes.iter().skip(1).position(|(theme, _)| a["value"] == theme.as_str())?))) {
                Some((t, n)) => json!({ "type": "Action", "input": t.input, "action": "set", "value": n }),
                None => {
                    notes.insert("a state machine's actions that set a theme the archive does not have");
                    continue;
                }
            },
            _ => {
                notes.insert("a state machine's actions that set the frame or the progress");
                continue;
            }
        });
    }
    out
}

/// The archive's themes for an artboard: the enum Property that chooses one, and each
/// theme's name and the Animation that sets its values.
pub struct Theming {
    input: String,
    themes: Vec<(String, String)>,
}

/// The archive's themes (`(id, the theme file)`, in the manifest's order) for the animation
/// whose id is `id`: an enum Property (its first Option the slots as they are, then each
/// theme) and an Animation for each that keys the slots' Properties it changes. None where the
/// artboard has no slots, said.
/// `owners`: the slot each of the slots' Properties is of (a rule changes its own slot's alone).
pub fn themes(artboard: &mut J, id: &str, themes: &[(String, J)], owners: &crate::lottie::Owners, notes: &mut BTreeSet<&'static str>) -> Option<Theming> {
    let children = artboard["children"].as_array_mut()?;
    let Some(slots) = children.iter().find(|c| c["type"] == "ViewModel" && c["name"] == "slots").and_then(|vm| vm["children"].as_array()).cloned() else {
        notes.insert("themes of an animation with no slots to change");
        return None;
    };
    // Each theme's values, by the slot's Property: the slots' own first, under a name no theme
    // of the archive has; each theme over them, so that every theme sets every slot.
    let start: std::collections::BTreeMap<String, J> = slots.iter().filter_map(|p| Some((p["name"].as_str()?.to_string(), p["value"].clone()))).collect();
    let own = free("default".into(), |n| themes.iter().any(|(t, _)| t == n));
    let kinds: std::collections::HashMap<String, String> =
        slots.iter().filter_map(|p| Some((p["name"].as_str()?.to_string(), p["valueType"].as_str()?.to_string()))).collect();
    let mut sets = vec![(own, start.clone())];
    for (theme, file) in themes {
        let mut values = start.clone();
        for rule in file["rules"].as_array().into_iter().flatten() {
            let name = rule["id"].as_str().unwrap_or("").replace('/', "-");
            if rule["animations"].as_array().is_some_and(|a| !a.iter().any(|a| a == id)) {
                notes.insert("a theme's rules for another animation of the archive");
                continue;
            }
            // (A keyed rule has no `value`: it is said where its kind is.)
            let plain = rule["expression"].is_null();
            // (A Property of its own slot, of the kind the rule sets.)
            let ours = |key: &str, kind: &str| owners.get(key) == Some(&name) && kinds.get(key).is_some_and(|k| *k == kind);
            match rule["type"].as_str() {
                // (A color of a slot that no color is bound to, as one keyed, changes nothing.)
                Some("Color") => match (ours(&name, "color"), rule["value"].as_array()) {
                    (false, _) => {}
                    (true, Some(c)) if c.len() >= 3 && plain => {
                        values.insert(name.clone(), crate::lottie::hex(&crate::lottie::nums(&rule["value"]), c.get(3).and_then(J::as_f64).unwrap_or(1.0)));
                    }
                    _ => drop(notes.insert("a theme's colors that are keyed or written as expressions")),
                },
                // (A gradient's stops, each its color and place, where it has as many as its slot.)
                Some("Gradient") => {
                    let had = (0..).take_while(|n| ours(&format!("{name} {n}"), "color")).count();
                    if had == 0 {
                        continue;
                    }
                    let stops = rule["value"].as_array().map_or(&[][..], Vec::as_slice);
                    if stops.len() != had || !plain {
                        notes.insert("a theme's gradients of another number of stops than their slot's, keyed, or written as expressions");
                        continue;
                    }
                    for (n, stop) in stops.iter().enumerate() {
                        let color = crate::lottie::nums(&stop["color"]);
                        values.insert(format!("{name} {n}"), crate::lottie::hex(&color, color.get(3).copied().unwrap_or(1.0)));
                        values.insert(format!("{name} {n} at"), crate::lottie::num(stop["offset"].as_f64().unwrap_or(0.0)));
                    }
                }
                // (A number, or each of its numbers, `<slot> <n>`, as `set` names them.)
                Some("Scalar" | "Position" | "Vector") => {
                    let numbers = crate::lottie::nums(&rule["value"]);
                    if !plain || numbers.is_empty() {
                        notes.insert("a theme's rules other than colors, gradients, numbers and places, or keyed or written as expressions");
                        continue;
                    }
                    // (One that sets none of its slot's: its slot not a Property, or of other numbers.)
                    let mut took = false;
                    for (n, v) in numbers.iter().enumerate() {
                        let key = if numbers.len() > 1 { format!("{name} {n}") } else { name.clone() };
                        if ours(&key, "number") {
                            values.insert(key, crate::lottie::num(*v));
                            took = true;
                        }
                    }
                    if !took {
                        notes.insert("a theme's numbers and places for slots that are not Properties (or of other numbers)");
                    }
                }
                _ => drop(notes.insert("a theme's rules other than colors, gradients, numbers and places, or keyed or written as expressions")),
            }
        }
        sets.push((theme.clone(), values));
    }
    let options: Vec<J> = sets.iter().map(|(name, _)| json!({ "type": "Option", "name": name })).collect();
    let vm = children.iter_mut().find(|c| c["type"] == "ViewModel" && c["name"] == "slots")?;
    let input = free("theme".into(), |n| vm["children"].as_array().is_some_and(|c| c.iter().any(|p| p["name"] == n)));
    vm["children"].as_array_mut()?.push(json!({ "type": "Property", "name": input, "valueType": "enum", "value": 0, "children": options }));
    // Each theme an Animation that sets its values and holds them.
    let mut made = Vec::new();
    for (name, values) in sets {
        let animation = free(format!("theme {name}"), |a| taken(children, "Animation", a));
        let tracks: Vec<J> = values
            .iter()
            .map(|(target, value)| json!({ "type": "Track", "target": target, "property": "value", "children": [{ "type": "Key", "frame": 0, "value": value, "interp": "hold" }] }))
            .collect();
        children.push(json!({ "type": "Animation", "name": animation, "duration": 1, "loop": "oneshot", "children": tracks }));
        made.push((name, animation));
    }
    Some(Theming { input, themes: made })
}

/// A Layer that plays the theme `theming`'s input says, its States named apart from `named`
/// (which takes their names).
pub fn theme_layer(theming: &Theming, named: &mut BTreeSet<String>) -> J {
    let mut name = |n: String| claim(named, n);
    let entry = name("theme entry".into());
    let states: Vec<String> = theming.themes.iter().map(|(theme, _)| name(format!("theme {theme}"))).collect();
    let mut layer = vec![json!({ "type": "State", "name": entry, "kind": "entry", "children": [{ "type": "Transition", "to": states[0] }] })];
    for (state, (_, animation)) in states.iter().zip(&theming.themes) {
        let ways: Vec<J> = states
            .iter()
            .enumerate()
            .filter(|(_, other)| *other != state)
            .map(|(n, to)| json!({ "type": "Transition", "to": to, "children": [{ "type": "Condition", "input": theming.input, "op": "eq", "value": n }] }))
            .collect();
        layer.push(json!({ "type": "State", "name": state, "animation": animation, "children": ways }));
    }
    json!({ "type": "Layer", "name": "theme", "children": layer })
}
