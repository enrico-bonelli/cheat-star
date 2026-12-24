//! Live scanner contract. Each test owns a fresh child and waits for acknowledgements.
#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]
use cheat_star::{
    Address, Table,
    scan::{Filter, Kind, MemoryImage, Process, Progress, ScanOptions, Session, Snapshot, Watch},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdout, Command, Stdio},
};

struct Target {
    child: Child,
    output: BufReader<ChildStdout>,
    fields: BTreeMap<String, u64>,
}

impl Target {
    fn start() -> Self {
        Self::with_args(&[])
    }

    fn with_args(args: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_cheat-star-fixture"))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let mut target = Self {
            child,
            output,
            fields: BTreeMap::new(),
        };
        let hello: Value = serde_json::from_str(&target.line()).unwrap();
        assert_eq!(hello["pid"], target.child.id());
        assert_eq!(hello["pointer_size"], size_of::<usize>());
        for (field, raw) in hello["fields"].as_object().unwrap() {
            let addr =
                u64::from_str_radix(raw.as_str().unwrap().strip_prefix("0x").unwrap(), 16).unwrap();
            assert_ne!(addr, 0);
            target.fields.insert(field.clone(), addr);
        }
        target
    }

    fn session(&self) -> Session {
        Process::list()
            .unwrap()
            .into_iter()
            .find(|p| p.pid == self.child.id())
            .expect("fixture missing from /proc")
            .attach()
            .expect("Linux must permit this test to read its own child's memory")
    }

    fn line(&mut self) -> String {
        let mut line = String::new();
        assert_ne!(
            self.output.read_line(&mut line).unwrap(),
            0,
            "unexpected EOF"
        );
        line.trim_end().into()
    }
    fn send(&mut self, request: &str) -> String {
        writeln!(self.child.stdin.as_mut().unwrap(), "{request}").unwrap();
        self.line()
    }
    fn ok(&mut self, request: &str) {
        assert_eq!(self.send(request), "OK", "{request}");
    }
    fn quit(mut self) {
        self.ok("QUIT");
        assert!(self.child.wait().unwrap().success());
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        // Closing the pipe also releases the child on assertion failure.
        drop(self.child.stdin.take());
        let _ = self.child.wait();
    }
}

fn row(snapshot: &Snapshot, at: u64) -> usize {
    snapshot
        .hits()
        .iter()
        .position(|hit| hit.address == at)
        .unwrap_or_else(|| panic!("missing hit at {at:#x}"))
}
fn exact(kind: Kind, value: &str) -> Filter {
    Filter::exact(kind, value).unwrap()
}
fn watch(address: &str) -> Watch {
    Table::parse(format!("<CheatTable><CheatEntries><CheatEntry><ID>41</ID><VariableType>4 Bytes</VariableType><Address>{address}</Address></CheatEntry></CheatEntries></CheatTable>")).unwrap().watch(0).unwrap()
}

fn image(parts: &[(u64, Vec<u8>)]) -> MemoryImage {
    let segments: Vec<_> = parts
        .iter()
        .map(|(at, data)| {
            let bytes: String = data.iter().map(|b| format!("{b:02X}")).collect();
            json!({"address":format!("{at:X}"),"bytes":bytes})
        })
        .collect();
    MemoryImage::parse(
        &serde_json::to_vec(&json!({"pointer_size":size_of::<usize>(),"segments":segments}))
            .unwrap(),
    )
    .unwrap()
}

#[test]
fn protocol_is_checked_and_synchronous() {
    let mut t = Target::start();
    assert_eq!(t.fields["score"], t.fields["i32"]);
    assert_eq!(t.send("READ i32"), "713942875");
    t.ok("SET score 40");
    t.ok("INC");
    t.ok("TOUCH");
    assert_eq!(t.send("READ score"), "42");
    t.ok("DEC");
    for request in [
        "READ bogus",
        "SET 0x1234 9",
        "INC u8 50",
        "SET score 5 6",
        "SET f32 NaN",
        "DEC u16 60000",
        "SET i32 2147483648",
    ] {
        assert_eq!(t.send(request), "ERR", "{request}");
    }
    assert_eq!(t.send("READ u8"), "229");
    assert_eq!(t.send("READ score"), "41");
    t.quit();
}

#[test]
fn exact_to_table_to_watch_refresh_and_exit() {
    let mut t = Target::start();
    let session = t.session();
    let addr = t.fields["score"];
    let before = session
        .run(None, exact(Kind::I32, "713942875"), &Progress::default())
        .unwrap();
    row(&before, addr);
    let fixed = session
        .run(
            None,
            exact(Kind::Fixed32x100000, "7139.42875"),
            &Progress::default(),
        )
        .unwrap();
    let mut table = Table::empty();
    table
        .append(vec![
            fixed.record(row(&fixed, addr), "Score".into()).unwrap(),
        ])
        .unwrap();
    let xml = table.to_xml().unwrap();
    assert!(xml.contains("<VariableType>Fixed point 32 (x100000)</VariableType>"));
    let plan = Table::parse(xml).unwrap().watch(0).unwrap();
    let observed = || {
        session
            .observe(&[&plan], &Default::default())
            .unwrap()
            .remove(0)
            .unwrap()
            .value
    };
    assert_eq!(observed(), "7139.42875");
    let page = session.memory_page(addr).unwrap();
    assert_eq!(
        page.preview(addr, Kind::Fixed32x100000).unwrap().0,
        "7139.42875"
    );
    let valid = Address::parse(&format!("{addr:X}"), Kind::I32, 1).unwrap();
    let invalid = Address::parse("1", Kind::I32, 1).unwrap();
    assert_eq!(
        session.sample(&[invalid, valid]).unwrap(),
        [None, Some("713942875".into())]
    );
    t.ok("SET score 714000000");
    assert_eq!(observed(), "7140");
    let refreshed = session.memory_page(addr).unwrap();
    assert!(refreshed.changed_since(&page, addr));
    assert_eq!(refreshed.preview(addr, Kind::I32).unwrap().0, "714000000");
    assert_eq!(page.preview(addr, Kind::I32).unwrap().0, "713942875");
    assert_eq!(
        session.sample(&[valid]).unwrap(),
        [Some("714000000".into())]
    );
    let after = session
        .run(Some(&before), Filter::Increased, &Progress::default())
        .unwrap();
    assert_eq!(
        after.display(row(&after, addr)),
        ("713942875".into(), "714000000".into())
    );
    t.quit();
    assert!(session.sample(&[valid]).is_err());
    assert!(session.observe(&[&plan], &Default::default()).is_err());
    assert!(session.memory_page(addr).is_err());
    assert!(
        session
            .run(Some(&after), Filter::Changed, &Progress::default())
            .is_err()
    );
}

#[test]
fn unknown_refinements_survive_cancellation() {
    let mut t = Target::start();
    let s = t.session();
    let score = t.fields["score"];
    let initial = s
        .run(None, Filter::Unknown(Kind::I32), &Progress::default())
        .unwrap();
    t.ok("INC score 5");
    let cancelled = Progress::default();
    cancelled.cancel();
    assert!(
        s.run(Some(&initial), Filter::Increased, &cancelled)
            .is_err()
    );
    let refine = |filter| s.run(Some(&initial), filter, &Progress::default()).unwrap();
    for filter in [
        Filter::Increased,
        Filter::Changed,
        exact(Kind::I32, "713942880"),
        Filter::between(Kind::I32, "713942880", "713942881").unwrap(),
    ] {
        let updated = refine(filter);
        assert_eq!(
            updated.display(row(&updated, score)),
            ("713942875".into(), "713942880".into())
        );
    }
    let unchanged = refine(Filter::Unchanged);
    row(&unchanged, t.fields["reserve"]);
    assert!(unchanged.hits().iter().all(|h| h.address != score));
    t.ok("DEC score 6");
    row(&refine(Filter::Decreased), score);
    t.quit();
}

#[test]
fn repoint_matches_sparse_image_and_isolates_bad_watch() {
    let mut t = Target::start();
    let s = t.session();
    let root = t.fields["root"];
    let middle = t.fields["middle"];
    let chain = watch(&format!("[[{root:X}]]"));
    let invalid = watch("1");
    for (field, expected) in [
        ("score", 713942875i32),
        ("reserve", 612345678),
        ("score", 713942875),
    ] {
        let at = t.fields[field];
        let reference = image(&[
            (root, (middle as usize).to_le_bytes().to_vec()),
            (middle, (at as usize).to_le_bytes().to_vec()),
            (at, expected.to_le_bytes().to_vec()),
        ]);
        let watches = [&invalid, &chain];
        for results in [
            s.observe(&watches, &Default::default()).unwrap(),
            reference.observe(&watches, &Default::default()),
        ] {
            assert!(results[0].is_err());
            let actual = results[1].as_ref().unwrap();
            assert_eq!(actual.location, at);
            assert_eq!(actual.value, expected.to_string());
        }
        t.ok("REPOINT");
    }
    t.quit();
}

#[test]
fn scalar_bytes_and_previews_match_image() {
    let mut t = Target::start();
    let s = t.session();
    let cases = [
        ("i8", Kind::I8, (-101i8).to_le_bytes().to_vec()),
        ("u8", Kind::U8, vec![229]),
        ("i16", Kind::I16, (-23456i16).to_le_bytes().to_vec()),
        ("u16", Kind::U16, 54321u16.to_le_bytes().to_vec()),
        ("i32", Kind::I32, 713942875i32.to_le_bytes().to_vec()),
        ("u32", Kind::U32, 3100000007u32.to_le_bytes().to_vec()),
        (
            "i64",
            Kind::I64,
            (-8_000_000_000_000_003i64).to_le_bytes().to_vec(),
        ),
        (
            "u64",
            Kind::U64,
            18_000_000_000_000_000_003u64.to_le_bytes().to_vec(),
        ),
        ("f32", Kind::F32, 12.3f32.to_le_bytes().to_vec()),
        ("f64", Kind::F64, (-12.3f64).to_le_bytes().to_vec()),
        ("zero32", Kind::F32, (-0.0f32).to_le_bytes().to_vec()),
        ("zero64", Kind::F64, (-0.0f64).to_le_bytes().to_vec()),
    ];
    let reference = image(
        &cases
            .iter()
            .map(|(key, _, bytes)| (t.fields[*key], bytes.clone()))
            .collect::<Vec<_>>(),
    );
    for (field, kind, bytes) in cases {
        let at = t.fields[field];
        let live = s.memory_page(at).unwrap();
        let offline = reference.memory_page(at).unwrap();
        let preview = live.preview(at, kind).unwrap();
        assert_eq!(preview, offline.preview(at, kind).unwrap(), "{field}");
        assert_eq!(preview.0, t.send(&format!("READ {field}")), "{field}");
        for (i, b) in bytes.iter().enumerate() {
            assert_eq!(live.byte(at + i as u64), Some(*b), "{field}");
        }
        if field.starts_with("zero") {
            let found = s.run(None, exact(kind, "0"), &Progress::default()).unwrap();
            row(&found, at);
        }
    }
    t.ok("SET f32 7.25");
    let at = t.fields["f32"];
    assert_eq!(
        s.memory_page(at).unwrap().preview(at, Kind::F32).unwrap().0,
        "7.25"
    );
    t.quit();
}

#[test]
fn unicode_pattern_and_unaligned_number() {
    let t = Target::start();
    let s = t.session();
    for (field, kind, text) in [
        ("utf8", Kind::Utf8, "Caffè-星"),
        ("utf16", Kind::Utf16, "Neve-☃"),
    ] {
        let at = t.fields[field];
        let results = s
            .run(None, exact(kind, text), &Progress::default())
            .unwrap();
        row(&results, at);
        assert_eq!(
            s.memory_page(at).unwrap().preview(at, kind).unwrap().0,
            text
        );
    }
    let at = t.fields["pattern"];
    let pattern = [0xA3, 0x71, 0, 0xC4, 0xF9, 0x1B, 0x38, 0xDA];
    let page = s.memory_page(at).unwrap();
    for (i, byte) in pattern.into_iter().enumerate() {
        assert_eq!(page.byte(at + i as u64), Some(byte));
    }
    let odd = t.fields["odd"];
    assert_eq!(odd % 4, 1);
    for unaligned in [false, true] {
        let scan = s
            .scan(
                None,
                exact(Kind::I32, "305419896"),
                &Progress::default(),
                ScanOptions {
                    limit_mib: 16,
                    unaligned,
                },
            )
            .unwrap();
        assert_eq!(scan.hits().iter().any(|h| h.address == odd), unaligned);
    }
    t.quit();
}

#[test]
fn module_relative_static_and_read_only_page() {
    let t = Target::start();
    let s = t.session();
    let pid = t.child.id();
    let exe = std::fs::read_link(format!("/proc/{pid}/exe")).unwrap();
    let maps = std::fs::read_to_string(format!("/proc/{pid}/maps")).unwrap();
    let readonly = t.fields["readonly"];
    let mut base = None;
    let mut permissions = None;
    for line in maps.lines() {
        let mut words = line.split_ascii_whitespace();
        let (lo, hi) = words.next().unwrap().split_once('-').unwrap();
        let span = u64::from_str_radix(lo, 16).unwrap()..u64::from_str_radix(hi, 16).unwrap();
        let flags = words.next().unwrap();
        if span.contains(&readonly) {
            permissions = Some(flags);
        }
        if words.next() == Some("00000000") && line.ends_with(exe.to_str().unwrap()) {
            base = Some(span.start);
        }
    }
    let name = exe.file_name().unwrap().to_str().unwrap();
    let offset = t.fields["score"] - base.unwrap();
    let plan = watch(&format!("\"{name}\"+{offset:X}"));
    let result = s
        .observe(&[&plan], &Default::default())
        .unwrap()
        .remove(0)
        .unwrap();
    assert_eq!(result.location, t.fields["score"]);
    assert_eq!(result.value, "713942875");
    assert_eq!(permissions, Some("r--p"));
    assert_eq!(s.memory_page(readonly).unwrap().byte(readonly), Some(0x56));
    let ro = watch(&format!("{readonly:X}"));
    assert_eq!(
        s.observe(&[&ro], &Default::default()).unwrap()[0]
            .as_ref()
            .unwrap()
            .value,
        0x56565656u32.to_string()
    );
    let scan = s
        .run(None, exact(Kind::U32, "1448498774"), &Progress::default())
        .unwrap();
    assert!(!scan.hits().iter().any(|h| h.address == readonly));
    t.quit();
}

#[test]
fn sparse_page_preserves_gaps_and_adjacent_region_boundaries() {
    let reference = image(&[
        (0x1000, vec![0, 7]),
        (0x1002, vec![3, 4]),
        (0x1005, vec![9]),
    ]);
    let page = reference.memory_page(0xfff).unwrap();
    assert_eq!(page.byte(0xfff), None);
    assert_eq!(page.byte(0x1000), Some(0));
    assert!(page.preview(0x1000, Kind::U16).is_some());
    assert!(page.preview(0x1001, Kind::U16).is_none());
    assert!(page.preview(0x1003, Kind::U16).is_none());
    assert_eq!(page.byte(0x1004), None);
    assert_eq!(page.byte(0x1005), Some(9));
    assert!(reference.memory_page(u64::MAX).is_err());
}

#[test]
fn numeric_matrix_checks_each_known_address_against_protocol() {
    let mut t = Target::start();
    let s = t.session();
    let a = t.fields["score"];
    let b = t.fields["reserve"];
    t.ok("SET score 40");
    let sample = |n: i32| {
        image(&[
            (a, n.to_le_bytes().to_vec()),
            (b, 612345678i32.to_le_bytes().to_vec()),
        ])
    };
    assert_eq!(t.send("READ score"), "40");
    assert_eq!(t.send("READ reserve"), "612345678");
    let original = sample(40);
    let first = Filter::Unknown(Kind::U32);
    let linux = s.run(None, first.clone(), &Progress::default()).unwrap();
    let offline = original.scan(None, first, &Progress::default(), 1).unwrap();
    t.ok("INC score 2");
    assert_eq!(t.send("READ score"), "42");
    let second = sample(42);
    for (filter, option, score, reserve) in [
        (Filter::Changed, 9, true, false),
        (Filter::Unchanged, 10, false, true),
        (Filter::Increased, 5, true, false),
        (Filter::Decreased, 7, false, false),
        (exact(Kind::U32, "42"), 1, true, false),
        (
            Filter::between(Kind::U32, "42", "43").unwrap(),
            2,
            true,
            false,
        ),
    ] {
        let live = s
            .run(Some(&linux), filter.clone(), &Progress::default())
            .unwrap();
        let other = second
            .scan(Some(&offline), filter, &Progress::default(), 1)
            .unwrap();
        for (addr, expected, old, new) in [
            (a, score, "40", "42"),
            (b, reserve, "612345678", "612345678"),
        ] {
            for results in [&live, &other] {
                assert_eq!(
                    results.hits().iter().any(|h| h.address == addr),
                    expected,
                    "option {option}"
                );
                if expected {
                    assert_eq!(
                        results.display(row(results, addr)),
                        (old.into(), new.into())
                    );
                }
            }
            let mut query = cheat_star::scan::Request {
                vartype: 2,
                range: addr..addr + 4,
                ..Default::default()
            };
            let initial = original
                .query(query.clone(), None, &Progress::default())
                .unwrap();
            assert_eq!(initial.rows[0].value, old);
            query.option = option;
            query.low = "42".into();
            query.high = "43".into();
            let matches = second
                .query(query, Some(&initial), &Progress::default())
                .unwrap();
            assert_eq!(matches.rows.len(), usize::from(expected));
            if expected {
                assert_eq!(matches.rows[0].value, new);
            }
        }
    }
    let live = s
        .run(Some(&linux), Filter::Changed, &Progress::default())
        .unwrap();
    let other = second
        .scan(Some(&offline), Filter::Changed, &Progress::default(), 1)
        .unwrap();
    t.ok("DEC score 3");
    assert_eq!(t.send("READ score"), "39");
    for hit in [
        s.run(Some(&live), Filter::Decreased, &Progress::default())
            .unwrap(),
        sample(39)
            .scan(Some(&other), Filter::Decreased, &Progress::default(), 1)
            .unwrap(),
    ] {
        assert_eq!(hit.display(row(&hit, a)), ("42".into(), "39".into()));
    }
    t.quit();
    assert_eq!(
        s.memory_page(a)
            .err()
            .unwrap()
            .downcast_ref::<cheat_star::scan::AccessError>(),
        Some(&cheat_star::scan::AccessError::Closed)
    );
}

#[test]
fn bounded_queries_find_masks_unicode_rounding_and_bits() {
    use cheat_star::scan::Request;
    let mut t = Target::start();
    let s = t.session();
    for (field, ty, low, n) in [
        ("pattern", 8, "A? 71 ?? C4 F9 ?B 38 DA", 8),
        ("utf8", 6, "Caffè-星", 10),
        ("utf16", 7, "Neve-☃", 12),
        ("pattern", 9, "10100011", 1),
        ("f32", 4, "12.3", 4),
        ("f64", 5, "-12.3", 8),
    ] {
        let a = t.fields[field];
        let q = Request {
            range: a..a + n,
            vartype: ty,
            option: 1,
            low: low.into(),
            case_sensitive: true,
            ..Default::default()
        };
        let found = s.query(q.clone(), None, &Progress::default()).unwrap();
        assert_eq!(found.rows.len(), 1, "{field}");
        assert_eq!(found.rows[0].address, a);
        if ty == 9 {
            assert_eq!(found.rows[0].bit, Some(0));
        }
        let mut shorter = q.clone();
        shorter.range.end -= 1;
        if n > 1 {
            assert!(
                s.query(shorter, None, &Progress::default())
                    .unwrap()
                    .rows
                    .is_empty()
            );
        }
        for option in [9, 10] {
            let next = s
                .query(
                    Request {
                        option,
                        ..q.clone()
                    },
                    Some(&found),
                    &Progress::default(),
                )
                .unwrap();
            assert_eq!(next.rows.len(), usize::from(option == 10));
        }
    }
    let a = t.fields["score"];
    t.ok("SET score 40");
    let q = Request {
        range: a..a + 4,
        vartype: 2,
        ..Default::default()
    };
    let initial = s.query(q.clone(), None, &Progress::default()).unwrap();
    t.ok("INC score 2");
    for (option, low, count) in [(3, "41", 1), (4, "42", 0), (6, "2", 1), (8, "2", 0)] {
        let result = s
            .query(
                Request {
                    option,
                    low: low.into(),
                    ..q.clone()
                },
                Some(&initial),
                &Progress::default(),
            )
            .unwrap();
        assert_eq!(result.rows.len(), count);
    }
    let cancelled = Progress::default();
    cancelled.cancel();
    assert!(s.query(q.clone(), None, &cancelled).is_err());
    t.quit();
    assert!(s.query(q, None, &Progress::default()).is_err());
}

#[test]
fn exact_extremes_and_fixed_scales_use_the_same_raw_data() {
    let mut t = Target::start();
    let s = t.session();
    for (key, kind, input, shown, bytes) in [
        (
            "i32",
            Kind::I32,
            "-2147483648",
            "-2147483648",
            i32::MIN.to_le_bytes().to_vec(),
        ),
        (
            "u64",
            Kind::U64,
            "18446744073709551615",
            "18446744073709551615",
            u64::MAX.to_le_bytes().to_vec(),
        ),
        (
            "score",
            Kind::Fixed32x1000,
            "-123500",
            "-123.5",
            (-123500i32).to_le_bytes().to_vec(),
        ),
        (
            "score",
            Kind::Fixed32x100000,
            "-123500",
            "-1.235",
            (-123500i32).to_le_bytes().to_vec(),
        ),
        (
            "i64",
            Kind::Fixed64x100000,
            "-123500",
            "-1.235",
            (-123500i64).to_le_bytes().to_vec(),
        ),
        (
            "f32",
            Kind::F32,
            "12.3",
            "12.3",
            12.3f32.to_le_bytes().to_vec(),
        ),
        (
            "zero64",
            Kind::F64,
            "-0",
            "-0",
            (-0.0f64).to_le_bytes().to_vec(),
        ),
    ] {
        t.ok(&format!("SET {key} {input}"));
        assert_eq!(t.send(&format!("READ {key}")), input);
        let at = t.fields[key];
        let reference = image(&[(at, bytes)]);
        let f = exact(kind, if shown == "-0" { "0" } else { shown });
        for results in [
            reference
                .scan(None, f.clone(), &Progress::default(), 1)
                .unwrap(),
            s.run(None, f, &Progress::default()).unwrap(),
        ] {
            assert_eq!(
                results.display(row(&results, at)),
                (shown.into(), shown.into())
            );
        }
    }
}

#[test]
#[ignore = "opt-in release measurement"]
fn child_timing() {
    use std::time::Instant;
    let mut samples = [vec![], vec![], vec![], vec![]];
    for _ in 0..11 {
        let start = Instant::now();
        let t = Target::start();
        let s = t.session();
        samples[0].push(start.elapsed().as_micros());
        let start = Instant::now();
        s.process().coverage_mib().unwrap();
        samples[1].push(start.elapsed().as_micros());
        let start = Instant::now();
        let first = s
            .run(None, exact(Kind::I32, "713942875"), &Progress::default())
            .unwrap();
        samples[2].push(start.elapsed().as_micros());
        let start = Instant::now();
        let next = s
            .run(Some(&first), Filter::Unchanged, &Progress::default())
            .unwrap();
        samples[3].push(start.elapsed().as_micros());
        row(&next, t.fields["score"]);
        t.quit();
    }
    for (name, mut values) in ["start+attach", "maps", "first", "refine"]
        .into_iter()
        .zip(samples)
    {
        values.remove(0);
        values.sort_unstable();
        println!(
            "{name} us {} [{}..{}]",
            (values[4] + values[5]) / 2,
            values[0],
            values[9]
        );
    }
}

#[test]
fn cooperative_ticks_commit_only_named_fields_and_follow_repoint() {
    // The test owns the protocol. Lua only sees a fresh private image on each tick.
    let mut t = Target::start();
    let session = t.session();
    let root = t.fields["root"];
    let middle = t.fields["middle"];
    let chain = watch(&format!("[[{root:X}]]"));
    let source = format!(
        r#"<CheatTable><CheatEntries><CheatEntry><ID>8</ID><AssemblerScript>[ENABLE]
{{$lua}}
local t=createTimer(nil,false)
t.Interval=1
t.OnTimer=function() writeInteger('[[{root:X}]]',42) end
t.Enabled=true
{{$asm}}
[DISABLE]
{{$lua}}
assert(readInteger('[[{root:X}]]')==42)
</AssemblerScript></CheatEntry></CheatEntries></CheatTable>"#
    );
    let table = Table::parse(source).unwrap();
    for (field, other) in [("score", "reserve"), ("reserve", "score")] {
        t.ok(&format!("SET {field} 40"));
        let previous = t.send(&format!("READ {other}"));
        for _ in 0..2 {
            let at = t.fields[field];
            let live = session
                .observe(&[&chain], &Default::default())
                .unwrap()
                .remove(0)
                .unwrap();
            assert_eq!(live.location, at);
            assert_eq!(live.value, "40");
            let input = image(&[
                (root, middle.to_le_bytes().to_vec()),
                (middle, at.to_le_bytes().to_vec()),
                (at, 40i32.to_le_bytes().to_vec()),
            ]);
            assert!(table.run_lua_with_image(Some(8), Some(&input)).is_err());
            let (run, output) = table.simulate_image(8.into(), &input, 2).unwrap();
            assert_eq!(run.timers.unwrap().callbacks, 2);
            let value = output
                .observe(&[&chain], &Default::default())
                .remove(0)
                .unwrap()
                .value;
            assert_eq!(value, "42");
            assert_eq!(t.send(&format!("READ {field}")), "40");
            t.ok(&format!("SET {field} {value}"));
            assert_eq!(t.send(&format!("READ {field}")), "42");
            assert_eq!(t.send(&format!("READ {other}")), previous);
            t.ok(&format!("DEC {field} 2"));
        }
        t.ok("REPOINT");
        assert_eq!(t.send(&format!("READ {field}")), "40");
    }
    t.quit();
    assert!(session.observe(&[&chain], &Default::default()).is_err());
}

#[test]
fn stale_identity_and_cross_session_results_are_rejected() {
    let t = Target::start();
    let s = t.session();
    let old = s
        .run(None, exact(Kind::I32, "713942875"), &Progress::default())
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(50));
    let other = Target::start();
    assert!(
        other
            .session()
            .run(Some(&old), Filter::Changed, &Progress::default())
            .is_err()
    );
    let a = t.fields["score"];
    let reference = image(&[(a, 713942875i32.to_le_bytes().to_vec())]);
    assert!(
        reference
            .scan(Some(&old), Filter::Unchanged, &Progress::default(), 1)
            .is_err()
    );
    let mut wrong = s.process().clone();
    wrong.pid = other.child.id();
    {
        assert_eq!(
            wrong
                .check()
                .unwrap_err()
                .downcast_ref::<cheat_star::scan::AccessError>(),
            Some(&cheat_star::scan::AccessError::Replaced)
        );
    }
}

#[test]
fn all_integer_widths_and_float_change_semantics() {
    let mut t = Target::start();
    let session = t.session();
    for (field, kind, ty, width) in [
        ("u8", Kind::U8, 0, 1),
        ("u16", Kind::U16, 1, 2),
        ("u32", Kind::U32, 2, 4),
        ("u64", Kind::U64, 3, 8),
    ] {
        let at = t.fields[field];
        let q = |option| cheat_star::scan::Request {
            vartype: ty,
            option,
            range: at..at + width,
            low: "42".into(),
            high: "43".into(),
            ..Default::default()
        };
        let snapshot = |n: u64| image(&[(at, n.to_le_bytes()[..width as usize].to_vec())]);
        t.ok(&format!("SET {field} 40"));
        assert_eq!(t.send(&format!("READ {field}")), "40");
        let p = Progress::default();
        let base = snapshot(40).query(q(0), None, &p).unwrap();
        let live = session.run(None, exact(kind, "40"), &p).unwrap();
        t.ok(&format!("INC {field} 2"));
        assert_eq!(t.send(&format!("READ {field}")), "42");
        for (option, filter, expected) in [
            (1, exact(kind, "42"), true),
            (2, Filter::between(kind, "42", "43").unwrap(), true),
            (5, Filter::Increased, true),
            (7, Filter::Decreased, false),
            (9, Filter::Changed, true),
            (10, Filter::Unchanged, false),
        ] {
            let hits = session.run(Some(&live), filter, &p).unwrap();
            let rows = snapshot(42).query(q(option), Some(&base), &p).unwrap().rows;
            assert_eq!(hits.hits().iter().any(|h| h.address == at), expected);
            assert_eq!(rows.len(), usize::from(expected));
            if expected {
                assert_eq!(hits.display(row(&hits, at)), ("40".into(), "42".into()));
                assert_eq!(rows[0].value, "42");
            }
        }
    }
    for (field, kind, vartype, width) in [("zero32", Kind::F32, 4, 4), ("zero64", Kind::F64, 5, 8)]
    {
        let at = t.fields[field];
        let q = |option| cheat_star::scan::Request {
            vartype,
            option,
            range: at..at + width,
            low: "0".into(),
            ..Default::default()
        };
        let p = Progress::default();
        let before = session.query(q(1), None, &p).unwrap();
        let raw = session.run(None, exact(kind, "0"), &p).unwrap();
        assert_eq!(before.rows[0].value, "-0");
        t.ok(&format!("SET {field} 0"));
        let changed = session.run(Some(&raw), Filter::Changed, &p).unwrap();
        assert_eq!(
            changed.display(row(&changed, at)),
            ("-0".into(), "0".into())
        );
        assert!(
            session
                .query(q(9), Some(&before), &p)
                .unwrap()
                .rows
                .is_empty()
        );
        assert_eq!(
            session.query(q(10), Some(&before), &p).unwrap().rows[0].value,
            "0"
        );
    }
}

#[test]
fn named_protocol_disables_before_commit_and_restarts_after_exit() {
    use cooperative::{Field, cooperative_tick};
    let table = Table::parse(include_str!("fixtures/cooperative.xml").into()).unwrap();
    for _ in 0..2 {
        let mut t = Target::start();
        let s = t.session();
        let chain = watch(&format!("[[{:X}]]", t.fields["root"]));
        for (field, other) in [("score", "reserve"), ("reserve", "score")] {
            let at = t.fields[field];
            let saved = t.send(&format!("READ {other}"));
            for _ in 0..2 {
                t.ok(&format!("SET {field} 40"));
                let sample = || {
                    s.observe(&[&chain], &Default::default())
                        .unwrap()
                        .remove(0)
                        .unwrap()
                };
                assert_eq!(sample().location, at);
                let before = sample().value.parse().unwrap();
                let which: Field = field.parse().unwrap();
                for (id, ms) in [(8, 0), (9, 2)] {
                    assert!(cooperative_tick(&table, id.into(), which, before, ms).is_err());
                    assert_eq!(t.send(&format!("READ {field}")), "40");
                }
                let tick = cooperative_tick(&table, 8.into(), which, before, 2).unwrap();
                assert_eq!(tick.field, which);
                assert_eq!(tick.run.timers.unwrap().callbacks, 2);
                assert_eq!(tick.before, 40);
                assert_eq!(sample().location, at);
                assert_eq!(tick.after, 42);
                t.ok(&format!("SET {field} {}", tick.after));
                assert_eq!(t.send(&format!("READ {field}")), "42");
                assert_eq!(t.send(&format!("READ {other}")), saved);
                t.ok(&format!("DEC {field} 2"));
                assert_eq!(sample().value, "40");
            }
            t.ok("REPOINT");
        }
        t.quit();
        assert!(s.observe(&[&chain], &Default::default()).is_err());
    }
}

#[path = "fixtures/cooperative.rs"]
mod cooperative;

#[test]
fn executable_range_uses_real_mapping_flags() {
    let t = Target::start();
    let s = t.session();
    let region = s
        .readable_regions()
        .unwrap()
        .into_iter()
        .find(|r| r.permissions == "r-xp" && r.name.ends_with("cheat-star-fixture"))
        .unwrap();
    let start = region.span.start;
    let page = s.memory_page(start).unwrap();
    let pattern = (start..start + 8)
        .map(|p| format!("{:02X}", page.byte(p).unwrap()))
        .collect::<Vec<_>>()
        .join(" ");
    for (flags, n) in [("+X-W", 1), ("-X", 0), ("+W", 0)] {
        let request = cheat_star::scan::Request {
            range: start..start + 8,
            vartype: 8,
            option: 1,
            low: pattern.clone(),
            flags: flags.into(),
            ..Default::default()
        };
        let rows = s.query(request, None, &Progress::default()).unwrap().rows;
        assert_eq!(rows.len(), n);
    }
    t.quit();
}

#[test]
#[ignore = "requires 5 GiB of virtual address space and a readable child pagemap"]
fn sparse_unknown_uses_real_pagemap() {
    for (flag, gib, limit) in [("--sparse-small", 2u64, 512), ("--sparse", 5, 64)] {
        let mut t = Target::with_args(&[flag]);
        let session = t.session();
        assert!(session.process().coverage_mib().unwrap() >= gib * 1024);
        let initial = session
            .scan(
                None,
                Filter::Unknown(Kind::U32),
                &Progress::default(),
                limit,
            )
            .unwrap();
        assert!(initial.skipped_bytes > (gib - 1) * 1024 * 1024 * 1024);
        t.ok("SET score 40");
        let changed = session
            .run(Some(&initial), Filter::Changed, &Progress::default())
            .unwrap();
        assert!(
            changed
                .hits()
                .iter()
                .any(|h| h.address == t.fields["score"])
        );
        t.quit();
    }
}

#[test]
#[ignore = "requires python3 and a readable child pagemap"]
fn sparse_unknown_keeps_unfaulted_private_and_shared_file_pages() {
    use std::os::unix::fs::FileExt;
    // The child maps the same word twice without touching either mapping.
    let mut file = tempfile::NamedTempFile::new().unwrap();
    let value = 0x5a79_3e21_u32;
    file.write_all(&value.to_le_bytes()).unwrap();
    file.as_file().set_len(65536).unwrap();
    let path = file.path().canonicalize().unwrap();
    let mut child = Command::new("python3")
        .args([
            "-I",
            "-S",
            "-c",
            r#"
import mmap, sys
f = open(sys.argv[1], "r+b")
a = mmap.mmap(f.fileno(), 0, flags=mmap.MAP_PRIVATE)
b = mmap.mmap(f.fileno(), 0, flags=mmap.MAP_SHARED)
hole = mmap.mmap(-1, 128 << 20, flags=mmap.MAP_PRIVATE)
print(mmap.PAGESIZE, flush=True)
if sys.stdin.readline().strip() == 'QUIT':
    print('OK')
"#,
        ])
        .arg(&path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut target = Target {
        output: BufReader::new(child.stdout.take().unwrap()),
        child,
        fields: BTreeMap::new(),
    };
    let size = target.line().parse::<u64>().unwrap();
    let session = target.session();
    let regions: Vec<_> = session
        .readable_regions()
        .unwrap()
        .into_iter()
        .filter(|r| r.name == path.to_string_lossy())
        .collect();
    assert_eq!(regions.len(), 2);
    let pagemap = std::fs::File::open(format!("/proc/{}/pagemap", target.child.id())).unwrap();
    for region in &regions {
        let mut flags = [0; 8];
        pagemap
            .read_exact_at(&mut flags, region.span.start / size * 8)
            .unwrap();
        assert_eq!(u64::from_ne_bytes(flags) >> 62, 0);
    }
    let initial = session
        .scan(None, Filter::Unknown(Kind::U32), &Progress::default(), 64)
        .unwrap();
    assert!(initial.skipped_bytes >= 128 << 20);
    let hits = session
        .run(
            Some(&initial),
            exact(Kind::U32, &value.to_string()),
            &Progress::default(),
        )
        .unwrap();
    for region in &regions {
        row(&hits, region.span.start);
    }
    target.quit();
}
