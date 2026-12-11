//! Scripts made at random from what most often breaks a sandbox (huge allocations,
//! metatables, errors in loops, patterns that backtrack, values a property cannot hold),
//! run as converters: none may panic the runtime or run past its time limit (and a little
//! more), and each leaves the text a value. (docs/dev/scripting.md, "Fuzzing".)
#![cfg(all(scripts, feature = "json"))]

use std::time::{Duration, Instant};
use zuri_core::{format, json, File, Instance};

/// What a statement may try, each with `N` a number and `S` a string to fill in.
const TRIES: &[&str] = &[
    "string.rep('x', N)",
    "table.create(N, S)",
    "buffer.create(N)",
    "setmetatable({}, { __index = function(t, k) return t[k] end })[S]",
    "setmetatable({}, { __tostring = function() error(S) end })",
    "string.find(string.rep('a', N % 30000), '.-.-.-b')",
    "string.gsub(S, '(.)', '%1%1')",
    "string.format('%d %s %q', N, S, S)",
    "utf8.char(N % 1114112)",
    "bit32.lshift(N, N % 40)",
    "rawset(self, S, N)",
    "tostring(newproxy(true))",
    "select('#', unpack({ N, S, N }))",
    "error(S)",
    "N // 0",
    "0 / 0",
    "string.byte(S, N % 4)",
    "(function() local i = 0 while i < N % 100000 do i += 1 end return i end)()",
    "(function(f) return f(f, N % 200) end)(function(f, k) if k > 0 then return f(f, k - 1) end return k end)",
    "table.concat({ S, S, S }, S)",
    "collectgarbage(S)",
    "self.k",
    "#tostring(n)",
    "math.huge",
    "n",
    "{}",
    "nil",
    "true",
];

/// xorshift64*.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn pick<'a>(&mut self, of: &[&'a str]) -> &'a str {
        of[(self.next() % of.len() as u64) as usize]
    }
}

fn script(rng: &mut Rng) -> String {
    let mut body = String::from("local out = n ");
    for _ in 0..1 + rng.next() % 6 {
        let number = [0, 1, 7, 1_000, 1_000_000, 1_000_000_000, u32::MAX as u64][(rng.next() % 7) as usize].to_string();
        let text = rng.pick(&["'x'", "''", "'%d'", "'count'", "'collect'", "string.rep('y', 64)"]).to_string();
        let tried = rng.pick(TRIES).replace('N', &number).replace('S', &text);
        // Most in `pcall`, some not: an error then ends the call, which passes its value on.
        body += &match rng.next() % 4 {
            0 => format!("out = {tried} "),
            _ => format!("local ok, v = pcall(function() return {tried} end) if ok then out = v end "),
        };
    }
    body += if rng.next().is_multiple_of(3) { "while true do end " } else { "" };
    format!("return function(context) return {{ convert = function(self, n) {body} return out end }} end")
}

#[test]
fn random_scripts_stay_inside_their_bounds() {
    let count = std::env::var("ZURI_FUZZ").ok().and_then(|n| n.parse().ok()).unwrap_or(40);
    let mut rng = Rng(0x5eed);
    for i in 0..count {
        let code = script(&mut rng);
        let src = format!(
            r#"{{ "zuri": 1, "children": [ {{ "type": "ScriptAsset", "name": "f", "code": {} }},
              {{ "type": "Artboard", "width": 10, "height": 10, "children": [
                {{ "type": "ViewModel", "children": [ {{ "type": "Property", "name": "n", "valueType": "number", "value": 3 }},
                  {{ "type": "Property", "name": "out", "valueType": "string" }} ] }},
                {{ "type": "Text", "name": "t", "children": [ {{ "type": "Bind", "source": "n", "property": "text", "script": "f" }},
                  {{ "type": "Bind", "source": "out", "property": "text", "direction": "toSource" }} ] }} ] }} ] }}"#,
            serde_json::to_string(&code).unwrap()
        );
        let file = File::load(&format::write(&json::compile(&src, &|_| unreachable!()).unwrap(), 0).unwrap()).unwrap();
        let mut inst = Instance::new(&file, 0).unwrap();
        inst.autoplay();
        // Each frame calls the converter at most once (the time limit is 200 ms; a frame of
        // the test is allowed five seconds: on a busy CI runner the limit's watcher wakes late,
        // and one took 1.16 s on 2026-12-11; one with no limit would run on for ever), and a
        // change calls it again.
        for frame in 0..3 {
            let at = Instant::now();
            inst.set_number("n", frame as f32);
            inst.advance(1.0 / 60.0);
            assert!(at.elapsed() < Duration::from_secs(5), "script {i}, frame {frame}: {:?}\n{code}", at.elapsed());
        }
        assert!(inst.string("out").is_some(), "script {i}: the text has a value");
    }
}
