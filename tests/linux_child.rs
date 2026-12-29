//! Live scanner contract. Each test owns a fresh child and waits for acknowledgements.
#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]
use cheat_star::{
    Address, Table,
    scan::{
        AccessError, AccessMode, Filter, Freezer, Kind, Launched, MAX_WRITE, MemoryImage,
        ModuleFormat, PointerScanOptions, Process, Progress, Request, ScanOptions, Session,
        Snapshot, Watch, WritePolicy, enable_subreaper, is_subreaper, reap_adopted,
    },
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

#[test]
fn launched_default_attach_is_read_only_and_exiting_child_fails_fast() {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star-fixture"));
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut launched = Launched::spawn(&mut cmd).unwrap();
    let mut output = BufReader::new(launched.child_mut().stdout.take().unwrap());
    let mut hello = String::new();
    output.read_line(&mut hello).unwrap();
    let info: Value = serde_json::from_str(&hello).unwrap();
    let score = u64::from_str_radix(
        info["fields"]["score"]
            .as_str()
            .unwrap()
            .strip_prefix("0x")
            .unwrap(),
        16,
    )
    .unwrap();
    assert_eq!(launched.pid(), launched.process().pid);
    assert_eq!(launched.pid(), info["pid"].as_u64().unwrap() as u32);
    assert!(launched.try_wait().unwrap().is_none());

    let session = launched.attach().unwrap();
    assert_eq!(session.mode(), AccessMode::ReadOnly);
    assert!(!session.is_writable());
    assert_eq!(
        session
            .write_bytes(score, &999i32.to_le_bytes())
            .unwrap_err()
            .downcast_ref::<AccessError>(),
        Some(&AccessError::ReadOnly)
    );
    assert_eq!(
        session
            .write_value(score, Kind::I32, "999")
            .unwrap_err()
            .downcast_ref::<AccessError>(),
        Some(&AccessError::ReadOnly)
    );
    let plan = watch(&format!("{score:X}"));
    assert_eq!(
        session
            .write_watch(&plan, &Default::default(), "999")
            .unwrap_err()
            .downcast_ref::<AccessError>(),
        Some(&AccessError::ReadOnly)
    );

    launched.stop().unwrap();
    assert!(launched.try_wait().unwrap().is_some());

    let mut missing = Command::new("/nonexistent/cheat-star-missing-binary");
    let started = std::time::Instant::now();
    assert!(Launched::spawn(&mut missing).is_err());
    assert!(started.elapsed() < std::time::Duration::from_millis(400));

    let mut short_lived = Command::new("sh");
    short_lived
        .args(["-c", "exit 0"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let started = std::time::Instant::now();
    match Launched::spawn(&mut short_lived) {
        Err(_) => assert!(started.elapsed() < std::time::Duration::from_millis(400)),
        Ok(mut short) => {
            assert!(short.child_mut().wait().unwrap().success());
            assert_eq!(
                short.attach().err().unwrap().downcast_ref::<AccessError>(),
                Some(&AccessError::Closed)
            );
        }
    }
}

#[test]
fn writable_session_modifies_live_scalars_text_and_pointer_chain() {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star-fixture"));
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut launched = Launched::spawn(&mut cmd).unwrap();
    let mut output = BufReader::new(launched.child_mut().stdout.take().unwrap());
    let mut read_line = || {
        let mut line = String::new();
        assert_ne!(output.read_line(&mut line).unwrap(), 0, "unexpected EOF");
        line.trim_end().to_owned()
    };
    let hello: Value = serde_json::from_str(&read_line()).unwrap();
    let mut fields = BTreeMap::new();
    for (name, raw) in hello["fields"].as_object().unwrap() {
        let addr =
            u64::from_str_radix(raw.as_str().unwrap().strip_prefix("0x").unwrap(), 16).unwrap();
        fields.insert(name.clone(), addr);
    }
    let session = launched.attach_writable().unwrap();
    assert_eq!(session.mode(), AccessMode::ReadWrite);
    assert!(session.is_writable());
    let mut stdin = launched.child_mut().stdin.take().unwrap();
    let mut send = |req: &str| {
        writeln!(stdin, "{req}").unwrap();
        read_line()
    };

    // Scalar integer write (no stdin SET): child observes written value directly.
    let written = session
        .write_value(fields["score"], Kind::I32, "987654")
        .unwrap();
    assert_eq!(written, 987_654i32.to_le_bytes());
    assert_eq!(send("READ score"), "987654");
    assert_eq!(send("INC"), "OK");
    assert_eq!(send("READ score"), "987655");

    // Float and double writes.
    session
        .write_value(fields["f32"], Kind::F32, "42.5")
        .unwrap();
    session
        .write_value(fields["f64"], Kind::F64, "-99.25")
        .unwrap();
    assert_eq!(send("READ f32"), "42.5");
    assert_eq!(send("READ f64"), "-99.25");

    // UTF-8 and UTF-16LE text writes (NUL-terminated within existing buffers).
    session
        .write_value(fields["utf8"], Kind::Utf8, "Star-7\0")
        .unwrap();
    session
        .write_value(fields["utf16"], Kind::Utf16, "Hi-★\0")
        .unwrap();
    assert_eq!(send("READ utf8"), "Star-7");
    assert_eq!(send("READ utf16"), "Hi-★");

    // write_watch rejects text whose encoded length exceeds watch.bytes.
    let short_utf8 = Table::parse(format!(
        "<CheatTable><CheatEntries><CheatEntry><ID>42</ID><VariableType>String</VariableType><Length>4</Length><Address>{:X}</Address></CheatEntry></CheatEntries></CheatTable>",
        fields["utf8"]
    ))
    .unwrap()
    .watch(0)
    .unwrap();
    assert!(
        session
            .write_watch(&short_utf8, &Default::default(), "12345")
            .is_err()
    );
    assert_eq!(send("READ utf8"), "Star-7");

    // Pointer-chain writes via write_watch across REPOINT (signed 4-byte watch).
    let chain = Table::parse(format!(
        "<CheatTable><CheatEntries><CheatEntry><ID>41</ID><VariableType>4 Bytes</VariableType><ShowAsSigned>1</ShowAsSigned><Address>[[{:X}]]</Address></CheatEntry></CheatEntries></CheatTable>",
        fields["root"]
    ))
    .unwrap()
    .watch(0)
    .unwrap();
    let (at_score, bytes_score) = session
        .write_watch(&chain, &Default::default(), "-54321")
        .unwrap();
    assert_eq!(at_score, fields["score"]);
    assert_eq!(bytes_score, (-54_321i32).to_le_bytes());
    assert_eq!(send("READ score"), "-54321");

    assert_eq!(send("REPOINT"), "OK");
    let (at_reserve, bytes_reserve) = session
        .write_watch(&chain, &Default::default(), "24680")
        .unwrap();
    assert_eq!(at_reserve, fields["reserve"]);
    assert_eq!(bytes_reserve, 24_680i32.to_le_bytes());
    assert_eq!(send("READ reserve"), "24680");
    assert_eq!(send("READ score"), "-54321");

    // Boundary and permission checks.
    assert!(session.write_bytes(fields["score"], &[]).is_err());
    assert!(
        session
            .write_bytes(fields["score"], &vec![0u8; MAX_WRITE + 1])
            .is_err()
    );
    assert!(session.write_bytes(u64::MAX, &[1]).is_err());
    assert_eq!(
        session
            .write_bytes(0x1000, &[1, 2, 3, 4])
            .unwrap_err()
            .downcast_ref::<AccessError>(),
        Some(&AccessError::Missing(0x1000))
    );
    assert_eq!(
        session
            .write_bytes(fields["readonly"], &[0x99, 0x99, 0x99, 0x99])
            .unwrap_err()
            .downcast_ref::<AccessError>(),
        Some(&AccessError::Missing(fields["readonly"]))
    );
    assert_eq!(
        session
            .memory_page(fields["readonly"])
            .unwrap()
            .byte(fields["readonly"]),
        Some(0x56)
    );

    // Writing into an executable r-xp mapping fails with AccessError::Missing.
    let regions = session.readable_regions().unwrap();
    let code_region = regions
        .iter()
        .find(|r| r.permissions == "r-xp" && r.name.ends_with("cheat-star-fixture"))
        .unwrap();
    assert_eq!(
        session
            .write_bytes(code_region.span.start, &[0x90, 0x90, 0x90, 0x90])
            .unwrap_err()
            .downcast_ref::<AccessError>(),
        Some(&AccessError::Missing(code_region.span.start))
    );

    // Writing across the end boundary of a writable mapping fails with AccessError::Missing.
    let rw_region = regions
        .iter()
        .find(|r| r.permissions.starts_with("rw") && r.span.contains(&fields["score"]))
        .unwrap();
    let boundary = rw_region.span.end - 2;
    assert_eq!(
        session
            .write_bytes(boundary, &[1, 2, 3, 4])
            .unwrap_err()
            .downcast_ref::<AccessError>(),
        Some(&AccessError::Missing(boundary))
    );

    // Writing after child exit fails with AccessError::Closed.
    assert_eq!(send("QUIT"), "OK");
    assert!(launched.child_mut().wait().unwrap().success());
    assert_eq!(
        session
            .write_value(fields["score"], Kind::I32, "1")
            .unwrap_err()
            .downcast_ref::<AccessError>(),
        Some(&AccessError::Closed)
    );
}

#[test]
fn freezer_requires_writable_session_and_tracks_moving_chain_under_decay() {
    use std::{sync::Arc, time::Duration};

    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star-fixture"));
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut launched = Launched::spawn(&mut cmd).unwrap();
    let mut output = BufReader::new(launched.child_mut().stdout.take().unwrap());
    let mut read_line = || {
        let mut line = String::new();
        assert_ne!(output.read_line(&mut line).unwrap(), 0, "unexpected EOF");
        line.trim_end().to_owned()
    };
    let hello: Value = serde_json::from_str(&read_line()).unwrap();
    let mut fields = BTreeMap::new();
    for (name, raw) in hello["fields"].as_object().unwrap() {
        let addr =
            u64::from_str_radix(raw.as_str().unwrap().strip_prefix("0x").unwrap(), 16).unwrap();
        fields.insert(name.clone(), addr);
    }

    // Read-only sessions must reject Freezer::new with AccessError::ReadOnly.
    let ro = Arc::new(launched.attach().unwrap());
    assert_eq!(
        Freezer::new(ro, Duration::from_millis(15))
            .err()
            .unwrap()
            .downcast_ref::<AccessError>(),
        Some(&AccessError::ReadOnly)
    );

    let rw = Arc::new(launched.attach_writable().unwrap());
    let freezer = Freezer::new(rw, Duration::from_millis(15)).unwrap();
    assert!(freezer.is_empty());

    let mut stdin = launched.child_mut().stdin.take().unwrap();
    let mut send = |req: &str| {
        writeln!(stdin, "{req}").unwrap();
        read_line()
    };

    let chain = Table::parse(format!(
        "<CheatTable><CheatEntries><CheatEntry><ID>41</ID><VariableType>4 Bytes</VariableType><ShowAsSigned>1</ShowAsSigned><Address>[[{:X}]]</Address></CheatEntry></CheatEntries></CheatTable>",
        fields["root"]
    ))
    .unwrap()
    .watch(0)
    .unwrap();

    // Invalid value fails synchronously without inserting a frozen entry.
    assert!(
        freezer
            .set(1, chain.clone(), "not-a-number".into())
            .is_err()
    );
    assert!(freezer.is_empty());

    // Freeze [[root]] at 777 under active DECAY (~5 ms decrement).
    freezer.set(1, chain.clone(), "777".into()).unwrap();
    assert!(freezer.contains(1));
    assert_eq!(freezer.value(1).as_deref(), Some("777"));
    assert_eq!(freezer.len(), 1);
    assert_eq!(send("DECAY"), "OK");
    std::thread::sleep(Duration::from_millis(120));

    // Mid-decay REPOINT switches [[root]] from score to reserve.
    assert_eq!(send("REPOINT"), "OK");
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(send("STOP_DECAY"), "OK");
    // Allow at least two freeze ticks after decay stops so the frozen target settles cleanly.
    std::thread::sleep(Duration::from_millis(45));
    assert_eq!(send("READ reserve"), "777");

    // REPOINT back to score and confirm freezer immediately restores score to 777.
    assert_eq!(send("REPOINT"), "OK");
    std::thread::sleep(Duration::from_millis(45));
    assert_eq!(send("READ score"), "777");
    let status = freezer.status();
    assert_eq!(status.active, 1);
    assert!(
        status.writes > 2,
        "expected multiple freeze writes: {status:?}"
    );
    assert!(status.fatal.is_none());

    // Unfreezing allows DECAY to drop score below 777.
    assert!(freezer.remove(1));
    assert!(!freezer.contains(1));
    assert!(freezer.is_empty());
    assert_eq!(send("DECAY"), "OK");
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(send("STOP_DECAY"), "OK");
    let after_decay: i32 = send("READ score").parse().unwrap();
    assert!(
        after_decay < 777,
        "expected score to drop after unfreeze, got {after_decay}"
    );

    // Transient per-entry error (unbound symbol) does not halt other frozen entries,
    // and recovers automatically once symbols are restored.
    let sym_watch = Table::parse(
        "<CheatTable><CheatEntries><CheatEntry><ID>42</ID><VariableType>4 Bytes</VariableType><ShowAsSigned>1</ShowAsSigned><Address>my_reserve</Address></CheatEntry></CheatEntries></CheatTable>"
            .into(),
    )
    .unwrap()
    .watch(0)
    .unwrap();
    freezer.set_symbols(BTreeMap::from([("my_reserve".into(), fields["reserve"])]));
    freezer.set(1, chain.clone(), "777".into()).unwrap();
    freezer.set(2, sym_watch, "888".into()).unwrap();
    assert_eq!(freezer.len(), 2);
    assert_eq!(send("READ reserve"), "888");
    // Unbind symbol so entry 2 encounters a transient unresolved-symbol error while entry 1 stays active.
    freezer.set_symbols(BTreeMap::new());
    let err_deadline = std::time::Instant::now() + Duration::from_secs(1);
    loop {
        let st = freezer.status();
        if st.errors.contains_key(&2) {
            assert!(st.fatal.is_none());
            assert_eq!(st.active, 2);
            break;
        }
        assert!(
            std::time::Instant::now() < err_deadline,
            "expected transient error on entry 2: {st:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    // Entry 1 is still actively frozen despite entry 2's transient error.
    assert_eq!(send("SET score 100"), "OK");
    std::thread::sleep(Duration::from_millis(45));
    assert_eq!(send("READ score"), "777");
    // Re-binding the symbol clears the transient error on the next tick.
    freezer.set_symbols(BTreeMap::from([("my_reserve".into(), fields["reserve"])]));
    let ok_deadline = std::time::Instant::now() + Duration::from_secs(1);
    loop {
        let st = freezer.status();
        if !st.errors.contains_key(&2) {
            break;
        }
        assert!(
            std::time::Instant::now() < ok_deadline,
            "expected transient error on entry 2 to clear: {st:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    freezer.retain(|id, _| id == 1);
    assert_eq!(freezer.len(), 1);
    assert!(freezer.contains(1) && !freezer.contains(2));

    // Send QUIT while frozen: worker must halt cleanly with fatal Closed status.
    assert_eq!(send("QUIT"), "OK");
    assert!(launched.child_mut().wait().unwrap().success());

    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    let fatal_status = loop {
        let st = freezer.status();
        if st.fatal.is_some() {
            break st;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "freezer did not report fatal status after child exit: {st:?}"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(fatal_status.active, 0);
    assert!(
        fatal_status
            .fatal
            .as_deref()
            .is_some_and(|msg| msg.contains("no longer available")),
        "{fatal_status:?}"
    );
    freezer.stop();
}

#[test]
fn write_watch_respects_hex_whole_and_text_zero_padding_live() {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star-fixture"));
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut launched = Launched::spawn(&mut cmd).unwrap();
    let mut output = BufReader::new(launched.child_mut().stdout.take().unwrap());
    let mut read_line = || {
        let mut line = String::new();
        assert_ne!(output.read_line(&mut line).unwrap(), 0, "unexpected EOF");
        line.trim_end().to_owned()
    };
    let hello: Value = serde_json::from_str(&read_line()).unwrap();
    let mut fields = BTreeMap::new();
    for (name, raw) in hello["fields"].as_object().unwrap() {
        let addr =
            u64::from_str_radix(raw.as_str().unwrap().strip_prefix("0x").unwrap(), 16).unwrap();
        fields.insert(name.clone(), addr);
    }
    let session = launched.attach_writable().unwrap();
    let mut stdin = launched.child_mut().stdin.take().unwrap();
    let mut send = |req: &str| {
        writeln!(stdin, "{req}").unwrap();
        read_line()
    };

    // 1. Hex integer watch: 40 -> "00000028" -> 40, "10" -> 16, "FF" -> 255, I8 "FF" -> -1.
    let hex_u32 = Table::parse(format!(
        "<CheatTable><CheatEntries><CheatEntry><ID>1</ID><VariableType>4 Bytes</VariableType><ShowAsHex>1</ShowAsHex><Address>{:X}</Address></CheatEntry></CheatEntries></CheatTable>",
        fields["score"]
    ))
    .unwrap()
    .watch(0)
    .unwrap();
    session
        .write_watch(&hex_u32, &Default::default(), "28")
        .unwrap();
    assert_eq!(send("READ score"), "40");
    let r = session
        .observe(&[&hex_u32], &Default::default())
        .unwrap()
        .remove(0)
        .unwrap();
    assert_eq!(r.value, "00000028");
    assert_eq!(r.editable, "00000028");
    session
        .write_watch(&hex_u32, &Default::default(), &r.editable)
        .unwrap();
    assert_eq!(send("READ score"), "40");

    session
        .write_watch(&hex_u32, &Default::default(), "10")
        .unwrap();
    assert_eq!(send("READ score"), "16");
    session
        .write_watch(&hex_u32, &Default::default(), "FF")
        .unwrap();
    assert_eq!(send("READ score"), "255");

    let hex_i8 = Table::parse(format!(
        "<CheatTable><CheatEntries><CheatEntry><ID>2</ID><VariableType>Byte</VariableType><ShowAsSigned>1</ShowAsSigned><ShowAsHex>1</ShowAsHex><Address>{:X}</Address></CheatEntry></CheatEntries></CheatTable>",
        fields["i8"]
    ))
    .unwrap()
    .watch(0)
    .unwrap();
    session
        .write_watch(&hex_i8, &Default::default(), "FF")
        .unwrap();
    assert_eq!(send("READ i8"), "-1");
    let r_i8 = session
        .observe(&[&hex_i8], &Default::default())
        .unwrap()
        .remove(0)
        .unwrap();
    assert_eq!(r_i8.value, "FF");
    assert_eq!(r_i8.editable, "FF");

    // 2. DisplayMode::Whole fixed-point preserves fractional digits via editable and write_watch.
    let whole_fp = Table::parse(format!(
        "<CheatTable><CheatEntries><CheatEntry><ID>3</ID><VariableType>Custom</VariableType><CustomType>CK3 Whole Number</CustomType><Address>{:X}</Address></CheatEntry></CheatEntries></CheatTable>",
        fields["i64"]
    ))
    .unwrap()
    .watch(0)
    .unwrap();
    session
        .write_watch(&whole_fp, &Default::default(), "12.34567")
        .unwrap();
    assert_eq!(send("READ i64"), "1234567");
    let r_fp = session
        .observe(&[&whole_fp], &Default::default())
        .unwrap()
        .remove(0)
        .unwrap();
    assert_eq!(r_fp.value, "12");
    assert_eq!(r_fp.editable, "12.34567");
    // Re-writing from editable preserves fractional digits instead of truncating to 12.00000.
    session
        .write_watch(&whole_fp, &Default::default(), &r_fp.editable)
        .unwrap();
    assert_eq!(send("READ i64"), "1234567");

    // 3. Shorter string write zero-pads full fixed slot (no stale tail characters).
    let utf8_slot = Table::parse(format!(
        "<CheatTable><CheatEntries><CheatEntry><ID>4</ID><VariableType>String</VariableType><Length>5</Length><Address>{:X}</Address></CheatEntry></CheatEntries></CheatTable>",
        fields["utf8"]
    ))
    .unwrap()
    .watch(0)
    .unwrap();
    session
        .write_watch(&utf8_slot, &Default::default(), "HELLO")
        .unwrap();
    let (_, padded) = session
        .write_watch(&utf8_slot, &Default::default(), "HI")
        .unwrap();
    assert_eq!(padded, b"HI\0\0\0");
    let page = session.memory_page(fields["utf8"]).unwrap();
    let raw: Vec<u8> = (0..5)
        .map(|i| page.byte(fields["utf8"] + i).unwrap())
        .collect();
    assert_eq!(raw, b"HI\0\0\0");
    assert_eq!(send("READ utf8"), "HI");
    let r_str = session
        .observe(&[&utf8_slot], &Default::default())
        .unwrap()
        .remove(0)
        .unwrap();
    assert_eq!(r_str.editable, "HI");
    assert!(
        session
            .write_watch(&utf8_slot, &Default::default(), "A\0B")
            .is_err()
    );

    // UTF-16LE fixed slot zero-padding.
    let utf16_slot = Table::parse(format!(
        "<CheatTable><CheatEntries><CheatEntry><ID>5</ID><VariableType>String</VariableType><Length>4</Length><Unicode>1</Unicode><Address>{:X}</Address></CheatEntry></CheatEntries></CheatTable>",
        fields["utf16"]
    ))
    .unwrap()
    .watch(0)
    .unwrap();
    session
        .write_watch(&utf16_slot, &Default::default(), "ABCD")
        .unwrap();
    let (_, padded16) = session
        .write_watch(&utf16_slot, &Default::default(), "XY")
        .unwrap();
    assert_eq!(padded16, vec![b'X', 0, b'Y', 0, 0, 0, 0, 0]);
    assert_eq!(send("READ utf16"), "XY");

    assert_eq!(send("QUIT"), "OK");
    assert!(launched.child_mut().wait().unwrap().success());
}

#[test]
fn write_policy_rejects_shared_and_rwx_by_default_and_allows_opt_in() {
    // Spawn a tiny Python child with an rw-s (MAP_SHARED) mapping and an rwxp mapping.
    let mut file = tempfile::NamedTempFile::new().unwrap();
    file.write_all(&[0x11u8; 4096]).unwrap();
    file.flush().unwrap();
    let path = file.path().canonicalize().unwrap();
    let mut cmd = Command::new("python3");
    cmd.args([
        "-I",
        "-S",
        "-c",
        r#"
import mmap, sys
f = open(sys.argv[1], "r+b")
shared = mmap.mmap(f.fileno(), 4096, flags=mmap.MAP_SHARED, prot=mmap.PROT_READ | mmap.PROT_WRITE)
rwx = mmap.mmap(-1, 4096, flags=mmap.MAP_PRIVATE | mmap.MAP_ANONYMOUS, prot=mmap.PROT_READ | mmap.PROT_WRITE | mmap.PROT_EXEC)
rwx[0:4] = b"\x22\x22\x22\x22"
print("READY", flush=True)
if sys.stdin.readline().strip() == "QUIT":
    print("OK", flush=True)
"#,
    ])
    .arg(&path)
    .stdin(Stdio::piped())
    .stdout(Stdio::piped());
    let mut launched = Launched::spawn(&mut cmd).unwrap();
    let mut output = BufReader::new(launched.child_mut().stdout.take().unwrap());
    let mut ready = String::new();
    output.read_line(&mut ready).unwrap();
    assert_eq!(ready.trim(), "READY");

    let default_session = launched.attach_writable().unwrap();
    assert_eq!(default_session.write_policy(), WritePolicy::PrivateData);
    let regions = default_session.readable_regions().unwrap();
    let shared_addr = regions
        .iter()
        .find(|r| r.permissions == "rw-s" && r.name == path.to_string_lossy())
        .expect("missing rw-s region")
        .span
        .start;
    let rwx_addr = regions
        .iter()
        .find(|r| r.permissions == "rwxp")
        .expect("missing rwxp region")
        .span
        .start;

    // Default PrivateData policy rejects both rw-s and rwxp writes with Missing.
    assert_eq!(
        default_session
            .write_bytes(shared_addr, &[0xAA, 0xBB])
            .unwrap_err()
            .downcast_ref::<AccessError>(),
        Some(&AccessError::Missing(shared_addr))
    );
    assert_eq!(
        default_session
            .write_bytes(rwx_addr, &[0xCC, 0xDD])
            .unwrap_err()
            .downcast_ref::<AccessError>(),
        Some(&AccessError::Missing(rwx_addr))
    );

    // Explicit opt-in via write_bytes_with_policy or attach_writable_with_policy permits them.
    default_session
        .write_bytes_with_policy(shared_addr, &[0xAA, 0xBB], WritePolicy::AllWritable)
        .unwrap();
    assert_eq!(
        default_session
            .memory_page(shared_addr)
            .unwrap()
            .byte(shared_addr),
        Some(0xAA)
    );

    let all_session = launched
        .attach_writable_with_policy(WritePolicy::AllWritable)
        .unwrap();
    assert_eq!(all_session.write_policy(), WritePolicy::AllWritable);
    all_session.write_bytes(rwx_addr, &[0xCC, 0xDD]).unwrap();
    assert_eq!(
        all_session.memory_page(rwx_addr).unwrap().byte(rwx_addr),
        Some(0xCC)
    );

    let mut stdin = launched.child_mut().stdin.take().unwrap();
    writeln!(stdin, "QUIT").unwrap();
    let mut ok = String::new();
    output.read_line(&mut ok).unwrap();
    assert_eq!(ok.trim(), "OK");
    assert!(launched.child_mut().wait().unwrap().success());
}

#[test]
fn elf_module_discovery_and_aob_scan_module() {
    let t = Target::start();
    let s = t.session();

    let modules = s.modules().unwrap();
    let fixture = modules
        .iter()
        .find(|m| m.name == "cheat-star-fixture")
        .expect("cheat-star-fixture missing from Session::modules()");
    assert_eq!(fixture.format, ModuleFormat::Elf);
    assert_eq!(fixture.pointer_width, Some(size_of::<usize>()));
    assert!(fixture.size >= 0x1000);
    let mod_end = fixture.base + fixture.size;
    assert!(
        (fixture.base..mod_end).contains(&t.fields["score"]),
        "score not within ELF module span"
    );
    assert!(
        (fixture.base..mod_end).contains(&t.fields["readonly"]),
        "readonly not within ELF module span"
    );
    assert!(
        (fixture.base..mod_end).contains(&t.fields["marker"]),
        "marker not within ELF module span"
    );

    // Case-insensitive single-module lookup matches Session::modules().
    assert_eq!(s.module("CHEAT-STAR-FIXTURE").unwrap(), *fixture);
    assert!(s.module("nonexistent-module.so").is_err());

    // Module-wide AOB scan finds the static marker in .rodata.
    let marker_hits = s
        .aob_scan_module(
            "cheat-star-fixture",
            "DE AD 42 ?? 7E C3 55 A8 11 9F 6B 04 E2 3C 8D 77",
            "",
            &Progress::default(),
        )
        .unwrap();
    assert!(
        marker_hits
            .rows
            .iter()
            .any(|row| row.address == t.fields["marker"]),
        "expected marker hit at {:#x}, got {:?}",
        t.fields["marker"],
        marker_hits.rows
    );

    // Executable-only (+X) module scan finds live code bytes in r-xp and rejects +W.
    let exec_region = s
        .readable_regions()
        .unwrap()
        .into_iter()
        .find(|r| r.permissions == "r-xp" && r.name.ends_with("cheat-star-fixture"))
        .expect("missing r-xp region for fixture");
    let code_at = exec_region.span.start;
    let page = s.memory_page(code_at).unwrap();
    let code_pattern = (code_at..code_at + 16)
        .map(|p| format!("{:02X}", page.byte(p).unwrap()))
        .collect::<Vec<_>>()
        .join(" ");
    let exec_hits = s
        .aob_scan_module(
            "cheat-star-fixture",
            &code_pattern,
            "+X",
            &Progress::default(),
        )
        .unwrap();
    assert!(
        exec_hits.rows.iter().any(|row| row.address == code_at),
        "expected +X hit at {code_at:#x}"
    );
    let writable_hits = s
        .aob_scan_module(
            "cheat-star-fixture",
            &code_pattern,
            "+W",
            &Progress::default(),
        )
        .unwrap();
    assert!(
        writable_hits.rows.iter().all(|row| row.address != code_at),
        "+W scan must not match r-xp code"
    );

    t.quit();
}

#[test]
fn streaming_query_crosses_4mib_boundary_disjoint_regions_and_refines() {
    let mut t = Target::start();
    let s = t.session();

    let info: Value = serde_json::from_str(&t.send("BIGBUF")).unwrap();
    let hex_field = |key: &str| {
        u64::from_str_radix(info[key].as_str().unwrap().strip_prefix("0x").unwrap(), 16).unwrap()
    };
    let base = hex_field("base");
    let len = info["len"].as_u64().unwrap();
    let boundary_hit = hex_field("boundary_hit");
    let val_a = hex_field("val_a");
    let val_b = hex_field("val_b");
    let second_base = hex_field("second_base");
    let second_len = info["second_len"].as_u64().unwrap();
    let second_hit = hex_field("second_hit");

    // 1. Streaming AOB across the 6 MiB buffer finds the 4 MiB boundary-straddling pattern once.
    let progress = Progress::default();
    let boundary_hits = s
        .aob_scan("5E A? ?? 37 D4 82 ?F B6", base..base + len, "", &progress)
        .unwrap();
    assert_eq!(boundary_hits.rows.len(), 1);
    assert_eq!(boundary_hits.rows[0].address, boundary_hit);
    assert_eq!(progress.fraction(), 1.0);

    // 2. Check the actual mappings, not just that the allocations are distinct.
    let regions = s.readable_regions().unwrap();
    let mapping = |at| regions.iter().find(|r| r.span.contains(&at)).unwrap();
    assert_ne!(mapping(boundary_hit).span, mapping(second_hit).span);
    assert_ne!(mapping(base).span, mapping(second_base).span);
    let span_start = base.min(second_base);
    let span_end = (base + len).max(second_base + second_len);
    let multi_hits = s
        .aob_scan(
            "6F B2 4E ?? C8 05 7A 3D",
            span_start..span_end,
            "",
            &Progress::default(),
        )
        .unwrap();
    assert_eq!(
        multi_hits
            .rows
            .iter()
            .map(|r| r.address)
            .collect::<Vec<_>>(),
        vec![second_hit]
    );

    // 3. Multi-chunk (>4 MiB) query refinement tracks changed vs unchanged values accurately.
    let base_req = Request {
        option: 1,
        vartype: 2, // U32
        low: 0x1357_2468u32.to_string(),
        range: base..base + len,
        ..Default::default()
    };
    let initial = s
        .query(base_req.clone(), None, &Progress::default())
        .unwrap();
    assert_eq!(
        initial.rows.iter().map(|r| r.address).collect::<Vec<_>>(),
        vec![val_a, val_b]
    );

    t.ok("BUMP_BIGBUF");

    let increased = s
        .query(
            Request {
                option: 5,
                ..base_req.clone()
            },
            Some(&initial),
            &Progress::default(),
        )
        .unwrap();
    assert_eq!(increased.rows.len(), 1);
    assert_eq!(increased.rows[0].address, val_a);
    assert_eq!(increased.rows[0].value, 0x1357_2469u32.to_string());

    let unchanged = s
        .query(
            Request {
                option: 10,
                ..base_req
            },
            Some(&initial),
            &Progress::default(),
        )
        .unwrap();
    assert_eq!(unchanged.rows.len(), 1);
    assert_eq!(unchanged.rows[0].address, val_b);
    assert_eq!(unchanged.rows[0].value, 0x1357_2468u32.to_string());

    t.quit();
}

#[test]
fn live_lua_read_only_bridge_helpers_and_stdlib() {
    let mut t = Target::start();
    let s = t.session();
    let pid = t.child.id();
    let score = t.fields["score"];
    let root = t.fields["root"];
    let f32_addr = t.fields["f32"];
    let f64_addr = t.fields["f64"];
    let utf8_addr = t.fields["utf8"];
    let utf16_addr = t.fields["utf16"];
    let marker = t.fields["marker"];

    // Verify scan::Session live read & resolution helpers directly.
    assert_eq!(
        s.read_bytes(score, 4).unwrap(),
        713_942_875_i32.to_le_bytes()
    );
    assert!(s.read_bytes(0, 4).is_err());
    assert!(s.read_bytes(score, 0).is_err());
    let avail = s.read_available(utf8_addr, 64).unwrap().unwrap();
    assert!(avail.starts_with("Caffè-星\0".as_bytes()));
    assert_eq!(s.read_available(0x10, 16).unwrap(), None);
    let (reg_base, reg_size, reg_flags, reg_kind) = s.region_at(score).unwrap().unwrap();
    assert!(reg_base <= score && score < reg_base + reg_size);
    assert_ne!(reg_flags & 2, 0);
    assert!(reg_kind == 0x20000 || reg_kind == 0x40000 || reg_kind == 0x1000000);
    let mut syms = BTreeMap::from([("myscore".to_owned(), score)]);
    let aliases = BTreeMap::from([("step".to_owned(), "#4".to_owned())]);
    assert_eq!(
        s.resolve_expression("myscore+step", &syms, &aliases)
            .unwrap(),
        score + 4
    );
    let display = BTreeMap::from([("myscore".to_owned(), "MyScore".to_owned())]);
    assert_eq!(
        s.describe_address(score, true, true, &syms, &display)
            .unwrap(),
        "MyScore"
    );
    syms.clear();
    let mod_desc = s
        .describe_address(marker, true, true, &syms, &display)
        .unwrap();
    assert!(mod_desc.contains("cheat-star-fixture"), "{mod_desc}");

    let is64 = size_of::<usize>() == 8;
    let ct = Table::parse(format!(
        r#"<CheatTable>
        <CheatEntries>
          <CheatEntry>
            <ID>1</ID>
            <Description>"Score"</Description>
            <VariableType>4 Bytes</VariableType>
            <Address>[[{root:X}]]</Address>
          </CheatEntry>
          <CheatEntry>
            <ID>2</ID>
            <Description>"WriteAA"</Description>
            <VariableType>Auto Assembler Script</VariableType>
            <AssemblerScript>[ENABLE]
{score:X}:
dd #999
[DISABLE]
</AssemblerScript>
          </CheatEntry>
        </CheatEntries>
        <LuaScript><![CDATA[
if getOpenedProcessID() == 0 then error('no pid') end
assert(getOpenedProcessID() == {pid})
assert(targetIs64Bit() == {is64})

local mods = enumModules()
local foundMod = false
for _, m in ipairs(mods) do
  if m.Name == 'cheat-star-fixture' then
    foundMod = true
    assert(m.Address > 0 and m.Size > 0 and m.Is64Bit == {is64})
  end
end
assert(foundMod, 'fixture module missing')
assert(#enumModules(0) == #mods and #enumModules({pid}) == #mods)
assert(not pcall(enumModules, {pid} + 1))

local modSize = getModuleSize('cheat-star-fixture')
assert(modSize and modSize >= 0x1000)
assert(inModule(0x{marker:X}))
local reg = getMemoryRegion(0x{score:X})
assert(reg and reg.BaseAddress <= 0x{score:X} and reg.RegionSize >= 4 and reg.Protect ~= 0)

local modName = getNameFromAddress(0x{marker:X})
assert(modName:find('cheat-star-fixture', 1, true), modName)
registerSymbol('LiveScore', 0x{score:X})
assert(getNameFromAddress(0x{score:X}) == 'LiveScore')

local pat = 'DE AD 42 19 7E C3 55 A8 11 9F 6B 04 E2 3C 8D 77'
local found = AOBScanModuleUnique('cheat-star-fixture', pat)
assert(found == 0x{marker:X}, tostring(found))
assert(aOBScanModuleUnique('cheat-star-fixture', pat) == found)
local list = AOBScanModule('cheat-star-fixture', pat)
assert(list and list.Count == 1 and tonumber(list[0], 16) == 0x{marker:X})
list.destroy()

assert(readInteger(0x{score:X}) == 713942875)
assert(math.abs(readFloat(0x{f32_addr:X}) - 12.3) < 0.001)
assert(math.abs(readDouble(0x{f64_addr:X}) - (-12.3)) < 0.0001)
assert(readString(0x{utf8_addr:X}, 32, false) == 'Caffè-星')
assert(readString(0x{utf16_addr:X}, 32, true) == 'Neve-☃')
assert(readInteger(0x10) == nil)

local rec = getAddressList().getMemoryRecordByDescription('Score')
assert(rec.CurrentAddress == 0x{score:X})
assert(rec.Value == '713942875' and rec.NumericalValue == 713942875)

-- Extended Lua 5.3 stdlib: metatables, rawset/rawlen, bit32, monotonic os.clock
local mt = {{ __index = {{ boost = 7 }} }}
local box = setmetatable({{ 10, 20 }}, mt)
assert(getmetatable(box) == mt and box.boost == 7 and rawlen(box) == 2)
rawset(box, 3, 30)
assert(rawlen(box) == 3)
assert(getmetatable(getAddressList()) == false)
assert(not pcall(setmetatable, getAddressList(), {{}}))

assert(bit32.band(0xFF0F, 0x0FFF) == 0x0F0F)
assert(bit32.bor(0x10, 0x05) == 0x15)
assert(bit32.bxor(0xAA, 0xFF) == 0x55)
assert(bit32.bnot(0) == 0xFFFFFFFF)
assert(bit32.lshift(1, 8) == 256 and bit32.rshift(256, 8) == 1)
assert(bit32.arshift(0x80000000, 4) == 0xF8000000)
assert(bit32.btest(0x10, 0x10) and not bit32.btest(0x10, 0x01))
assert(bit32.extract(0xABCD, 4, 8) == 0xBC)
assert(bit32.replace(0xABCD, 0x55, 4, 8) == 0xA55D)
local t0 = os.clock()
local t1 = os.clock()
assert(type(t0) == 'number' and t0 >= 0 and t1 >= t0)
assert(os.execute == nil and os.remove == nil and os.getenv == nil)
assert(io == nil and loadfile == nil and dofile == nil and require == nil)
assert(type(load) == 'function' and load('\27Lua') == nil and load('return 1', 'x', 'b') == nil)

-- Read-only session must never expose or permit writes
assert(writeInteger == nil and writeBytes == nil and writeString == nil and memoryrecord_setValue == nil)
assert(not pcall(function() rec.Value = '999' end))
print('ro-ok')
]]></LuaScript>
        </CheatTable>"#
    ))
    .unwrap();

    let run = ct
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&s),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(run.output, ["ro-ok"]);
    assert!(run.writes.is_none());
    assert_eq!(t.send("READ score"), "713942875");

    // AA byte store on read-only live session must fail.
    assert!(
        ct.run_lua_with_options(cheat_star::lua::Session {
            id: Some(2),
            live: Some(&s),
            ..Default::default()
        })
        .is_err()
    );
    assert_eq!(t.send("READ score"), "713942875");

    // Invalid Session combinations are rejected.
    let img = image(&[(score, 713_942_875_i32.to_le_bytes().to_vec())]);
    assert!(
        ct.run_lua_with_options(cheat_star::lua::Session {
            image: Some(&img),
            live: Some(&s),
            ..Default::default()
        })
        .is_err()
    );
    assert!(
        ct.run_lua_with_options(cheat_star::lua::Session {
            live: Some(&s),
            simulate: true,
            ..Default::default()
        })
        .is_err()
    );

    t.quit();
}

#[test]
fn live_lua_read_write_mutates_score_pointer_chain_and_aa_record() {
    let mut t = Target::start();
    let pid = t.child.id();
    let s = Process::by_pid(pid).unwrap().attach_writable().unwrap();
    let score = t.fields["score"];
    let reserve = t.fields["reserve"];
    let root = t.fields["root"];
    let marker = t.fields["marker"];

    let ct = Table::parse(format!(
        r#"<CheatTable>
        <CheatEntries>
          <CheatEntry>
            <ID>1</ID>
            <Description>"ScorePtr"</Description>
            <VariableType>4 Bytes</VariableType>
            <Address>[[{root:X}]]</Address>
          </CheatEntry>
          <CheatEntry>
            <ID>10</ID>
            <Description>"LiveAA"</Description>
            <VariableType>Auto Assembler Script</VariableType>
            <AssemblerScript>[ENABLE]
aobscanmodule(MarkerSym, cheat-star-fixture, DE AD 42 19 7E C3 55 A8 11 9F 6B 04 E2 3C 8D 77)
registersymbol(MarkerSym)
{reserve:X}:
dd #445566
{{$lua}}
assert(getAddress('MarkerSym') == 0x{marker:X})
local Helper = {{}}
Helper.__index = Helper
function Helper.new(delta) return setmetatable({{ delta = delta }}, Helper) end
function Helper:compute(x) return bit32.bxor(bit32.band(x, 0xFFFF), self.delta) end

local h = Helper.new(0x1234)
local before = readInteger(0x{score:X})
assert(before == 713942875)
local computed = h:compute(before)
assert(writeInteger(0x{score:X}, computed))
assert(readInteger(0x{score:X}) == computed)

local rec = getAddressList().getMemoryRecordByDescription('ScorePtr')
assert(rec.NumericalValue == computed)
rec.Value = tostring(computed + 1000)
assert(readInteger(0x{score:X}) == computed + 1000)
assert(readInteger(0x{reserve:X}) == 445566)
assert(cheatStarSimulation == nil)
print('rw-ok', computed + 1000)
{{$asm}}
[DISABLE]
unregistersymbol(MarkerSym)
</AssemblerScript>
          </CheatEntry>
        </CheatEntries>
        </CheatTable>"#
    ))
    .unwrap();

    let expected_score = ((713_942_875_u32 & 0xFFFF) ^ 0x1234) + 1000;
    let run = ct
        .run_lua_with_options(cheat_star::lua::Session {
            id: Some(10),
            live: Some(&s),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(run.output, [format!("rw-ok\t{expected_score}")]);
    let writes = run.writes.expect("writable live run reports writes");
    assert_eq!(writes.operations, 3);
    assert_eq!(writes.bytes, 12);

    // Child itself observes the exact Lua- and AA-written values.
    assert_eq!(t.send("READ score"), expected_score.to_string());
    assert_eq!(t.send("READ reserve"), "445566");

    t.quit();
}

#[test]
fn live_lua_aobscan_memscan_and_foundlist_track_live_writes() {
    let mut t = Target::start();
    let pid = t.child.id();
    let s = Process::by_pid(pid).unwrap().attach_writable().unwrap();
    let score = t.fields["score"];
    let pattern = t.fields["pattern"];
    let marker = t.fields["marker"];

    let ct = Table::parse(format!(
        r#"<CheatTable><LuaScript><![CDATA[
local aob = AOBScan('A3 71 ?? C4 F9 1B 38 DA')
assert(aob and aob.Count >= 1)
local sawPattern = false
for i = 0, aob.Count - 1 do
  if tonumber(aob[i], 16) == 0x{pattern:X} then sawPattern = true end
end
assert(sawPattern, 'pattern address missing from AOBScan')
aob.destroy()

local unique = AOBScanUnique('DE AD 42 19 7E C3 55 A8 11 9F 6B 04 E2 3C 8D 77')
assert(unique == 0x{marker:X}, tostring(unique))

local ms = createMemScan()
local fl = createFoundList(ms)
ms.firstScan(soExactValue, vtDword, rtRounded, '713942875', nil,
  0x{score:X}, 0x{score:X} + 4, '+W', fsmAligned, '4', false, false, false, false)
ms.waitTillDone()
fl.initialize()
assert(fl.Count == 1)
assert(tonumber(fl.Address[0], 16) == 0x{score:X})
assert(fl.Value[0] == '713942875')

writeInteger(0x{score:X}, 713942900)
assert(fl.Value[0] == '713942900')

ms.nextScan(soIncreasedValue, rtRounded)
fl.initialize()
assert(fl.Count == 1 and tonumber(fl[0], 16) == 0x{score:X} and fl.Value[0] == '713942900')
fl.destroy()
ms.destroy()
print('scan-ok')
]]></LuaScript></CheatTable>"#
    ))
    .unwrap();

    let run = ct
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&s),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(run.output, ["scan-ok"]);
    assert_eq!(t.send("READ score"), "713942900");

    t.quit();
}

#[test]
fn foundlist_value_reads_aob_and_bitfield_matches_straddling_adjacent_readable_mappings() {
    // Allocate 3 contiguous pages: page0 (rw-p), page1 (r--p), page2 (---p).
    // Place an 8-byte AOB pattern and a 15-bit bitfield straddling page0 -> page1.
    let mut cmd = Command::new("python3");
    cmd.args([
        "-I",
        "-S",
        "-c",
        r#"
import ctypes, mmap, sys
libc = ctypes.CDLL(None)
libc.mprotect.argtypes = [ctypes.c_void_p, ctypes.c_size_t, ctypes.c_int]
libc.mprotect.restype = ctypes.c_int
ps = mmap.PAGESIZE
buf = mmap.mmap(-1, 3 * ps, flags=mmap.MAP_PRIVATE | mmap.MAP_ANONYMOUS, prot=mmap.PROT_READ | mmap.PROT_WRITE)
base = ctypes.addressof(ctypes.c_char.from_buffer(buf))
# AOB straddling page0 -> page1 at boundary - 4 .. boundary + 4
aob = bytes([0xA1, 0xB2, 0xC3, 0xD4, 0xE5, 0xF6, 0x17, 0x28])
buf[ps - 4 : ps + 4] = aob
buf[2 * ps - 1] = 0xE8  # truncated at the inaccessible page
# 15-bit bitfield value 0b101_1010_0110_1101 starting at bit 3 of (ps - 1):
# low byte at ps - 1 has bits 3..7 = lower 5 bits (01101) -> (0b01101 << 3) | 0b000 = 0x68
# Wait: make sure the AOB doesn't collide; place bitfield at the same boundary!
# Actually, let's place AOB at ps - 4 .. ps + 4 and use a distinct bitfield pattern
# inside the exact boundary bytes ps - 1 .. ps + 1:
# byte[ps - 1] = 0xD4 (bits: 1101_0100), byte[ps] = 0xE5 (bits: 1110_0101), byte[ps + 1] = 0xF6 (bits: 1111_0110)
# 15-bit value at (ps - 1, bit 3):
# ((0xF6E5D4 >> 3) & 0x7FFF) = 0x4CBA = 0b100110010111010
rc1 = libc.mprotect(base + ps, ps, mmap.PROT_READ)
rc2 = libc.mprotect(base + 2 * ps, ps, 0)
assert rc1 == 0 and rc2 == 0
print(f"{base:#x} {ps:#x}", flush=True)
if sys.stdin.readline().strip() == "QUIT":
    print("OK", flush=True)
"#,
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped());
    let mut launched = Launched::spawn(&mut cmd).unwrap();
    let mut output = BufReader::new(launched.child_mut().stdout.take().unwrap());
    let mut line = String::new();
    output.read_line(&mut line).unwrap();
    let mut parts = line.split_whitespace();
    let base = u64::from_str_radix(parts.next().unwrap().strip_prefix("0x").unwrap(), 16).unwrap();
    let ps = u64::from_str_radix(parts.next().unwrap().strip_prefix("0x").unwrap(), 16).unwrap();
    let boundary = base + ps;
    let aob_addr = boundary - 4;
    let bit_addr = boundary - 1;

    let session = launched.attach_writable().unwrap();
    // Confirm the kernel kept page0 (rw-p) and page1 (r--p) as two distinct adjacent mappings.
    let regions = session.readable_regions().unwrap();
    let r0 = regions.iter().find(|r| r.span.contains(&aob_addr)).unwrap();
    let r1 = regions.iter().find(|r| r.span.contains(&boundary)).unwrap();
    assert_eq!(r0.span.end, boundary);
    assert_eq!(r1.span.start, boundary);
    assert_ne!(r0.permissions, r1.permissions);

    // A1 (MOV moffs) spans both readable mappings, including the byte after the AOB on x64.
    let len = 1 + session.pointer_width().unwrap();
    assert_eq!(session.instruction_size(aob_addr).unwrap(), len);
    let check = |address: u64| {
        cheat_star::compat::check_aa_script_session(
            &session,
            &format!("{base:X}:\nreassemble({address:X})"),
            true,
            cheat_star::scan::WritePolicy::PrivateData,
            &Default::default(),
        )
    };
    let readable = check(aob_addr);
    assert!(readable.ok, "{:?}", readable.error);
    assert!(!check(boundary + ps - 1).ok);
    let rows = session.disassemble(aob_addr, 1).unwrap();
    assert!(rows[0].valid);
    assert_eq!(rows[0].bytes, session.read_bytes(aob_addr, len).unwrap());
    assert!(
        session
            .disassemble(boundary + ps - 1, 1)
            .unwrap()
            .is_empty()
    );
    assert!(session.instruction_size(boundary + ps - 1).is_err());
    // Direct read_bytes succeeds across page0 -> page1, fails across page1 -> page2 (---p).
    assert_eq!(
        session.read_bytes(aob_addr, 8).unwrap(),
        [0xA1, 0xB2, 0xC3, 0xD4, 0xE5, 0xF6, 0x17, 0x28]
    );
    assert_eq!(
        session
            .read_bytes(base + 2 * ps - 4, 8)
            .unwrap_err()
            .downcast_ref::<AccessError>(),
        Some(&AccessError::Missing(base + 2 * ps - 4))
    );
    // Conservative write_bytes still rejects writes crossing mapping boundaries.
    assert_eq!(
        session
            .write_bytes(aob_addr, &[0u8; 8])
            .unwrap_err()
            .downcast_ref::<AccessError>(),
        Some(&AccessError::Missing(aob_addr))
    );

    // 15-bit value starting at bit 3 of boundary - 1 from bytes [0xD4, 0xE5, 0xF6]:
    let expected_bits = format!("{:015b}", (0xF6E5D4_u32 >> 3) & 0x7FFF);

    // Lua FirstScan -> FoundList.Value -> NextScan Unchanged for BOTH AOB and Bitfield straddling page0 -> page1.
    let ct = Table::parse(format!(
        r#"<CheatTable><LuaScript><![CDATA[
assert(getInstructionSize(0x{aob_addr:X}) == {len})
assert(disassemble(0x{aob_addr:X}):find('A1 B2 C3 D4 E5'))
if targetIs64Bit() then
  assert(splitDisassembledString('{aob_addr:X} - 0F B6 05 F9 FF FF FF - movzx eax,byte ptr [rip-7]') == '[A1]')
end
-- 1. AOB match straddling rw-p -> r--p boundary
local ms = createMemScan()
local fl = createFoundList(ms)
ms.firstScan(soExactValue, vtByteArray, rtRounded, 'A1 B2 C3 D4 E5 F6 17 28', nil,
  0x{base:X}, 0x{end:X}, '', fsmNotAligned, '', true, false, false, false)
ms.waitTillDone()
fl.initialize()
assert(fl.Count == 1, 'expected 1 AOB hit, got ' .. tostring(fl.Count))
assert(tonumber(fl.Address[0], 16) == 0x{aob_addr:X})
assert(fl.Value[0] == 'A1 B2 C3 D4 E5 F6 17 28', 'got ' .. tostring(fl.Value[0]))
ms.nextScan(soUnchanged, rtRounded)
fl.initialize()
assert(fl.Count == 1, 'expected 1 unchanged AOB hit, got ' .. tostring(fl.Count))
assert(fl.Value[0] == 'A1 B2 C3 D4 E5 F6 17 28')
fl.destroy()
ms.destroy()

-- 2. Bitfield match straddling rw-p -> r--p boundary (15 bits starting at bit 3 of boundary - 1)
local ms2 = createMemScan()
local fl2 = createFoundList(ms2)
ms2.firstScan(soExactValue, vtBinary, rtRounded, '{expected_bits}', nil,
  0x{bit_lo:X}, 0x{bit_hi:X}, '', fsmNotAligned, '', false, false, false, false)
ms2.waitTillDone()
fl2.initialize()
assert(fl2.Count == 1, 'expected 1 bitfield hit, got ' .. tostring(fl2.Count))
assert(tonumber(fl2.Address[0], 16) == 0x{bit_addr:X})
assert(fl2.BitStart[0] == 3, 'got bit ' .. tostring(fl2.BitStart[0]))
assert(fl2.Value[0] == '{expected_bits}', 'got ' .. tostring(fl2.Value[0]))
ms2.nextScan(soUnchanged, rtRounded)
fl2.initialize()
assert(fl2.Count == 1, 'expected 1 unchanged bitfield hit, got ' .. tostring(fl2.Count))
assert(fl2.Value[0] == '{expected_bits}')
fl2.destroy()
ms2.destroy()
print('straddle-ok')
]]></LuaScript></CheatTable>"#,
        base = base,
        end = base + 2 * ps,
        aob_addr = aob_addr,
        bit_lo = boundary - 2,
        bit_hi = boundary + 3,
        bit_addr = bit_addr,
        expected_bits = expected_bits,
    ))
    .unwrap();

    let run = ct
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&session),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(run.output, ["straddle-ok"]);

    let mut stdin = launched.child_mut().stdin.take().unwrap();
    writeln!(stdin, "QUIT").unwrap();
    let mut ok = String::new();
    output.read_line(&mut ok).unwrap();
    assert_eq!(ok.trim(), "OK");
    assert!(launched.child_mut().wait().unwrap().success());
}

#[test]
fn live_lua_aob_unique_stops_early_and_shares_scan_and_memory_budget_with_aa() {
    let mut t = Target::start();
    let info: Value = serde_json::from_str(&t.send("BIGBUF")).unwrap();
    let base = u64::from_str_radix(
        info["base"].as_str().unwrap().strip_prefix("0x").unwrap(),
        16,
    )
    .unwrap();
    let s = t.session();
    let marker = t.fields["marker"];

    // 1. Live AOBScanUnique / AOBScanModuleUnique return nil cleanly on >16,384 (and >1,000,000) matches.
    let unique_ct = Table::parse(format!(
        r#"<CheatTable><LuaScript><![CDATA[
assert(AOBScanUnique('00') == nil)
assert(aobScanUnique('00') == nil)
assert(AOBScanModuleUnique('cheat-star-fixture', '00') == nil)
assert(aobScanModuleUnique('cheat-star-fixture', '00') == nil)
assert(aobScanModuleUnique('cheat-star-fixture', 'DE AD 42 19 7E C3 55 A8 11 9F 6B 04 E2 3C 8D 77') == 0x{marker:X})
print('unique-ok')
]]></LuaScript></CheatTable>"#
    ))
    .unwrap();
    let run = unique_ct
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&s),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(run.output, ["unique-ok"]);

    // 2. AA aobscanmodule scans share the 256-scan LiveBudget with Lua scans.
    let make_budget_ct = |lua_scans: usize| {
        Table::parse(format!(
            r#"<CheatTable><CheatEntries><CheatEntry>
            <ID>1</ID>
            <Description>"SharedBudget"</Description>
            <VariableType>Auto Assembler Script</VariableType>
            <AssemblerScript>[ENABLE]
aobscanmodule(M1, cheat-star-fixture, DE AD 42 19 7E C3 55 A8 11 9F 6B 04 E2 3C 8D 77)
aobscanmodule(M2, cheat-star-fixture, DE AD 42 19 7E C3 55 A8 11 9F 6B 04 E2 3C 8D 77)
{{$lua}}
for i = 1, {lua_scans} do
  assert(AOBScanModuleUnique('cheat-star-fixture', 'DE AD 42 19 7E C3 55 A8 11 9F 6B 04 E2 3C 8D 77') == 0x{marker:X})
end
print('budget-ok')
{{$asm}}
[DISABLE]
</AssemblerScript>
            </CheatEntry></CheatEntries></CheatTable>"#
        ))
        .unwrap()
    };
    // 2 AA scans + 254 Lua scans = 256 -> succeeds.
    let ok_run = make_budget_ct(254)
        .run_lua_with_options(cheat_star::lua::Session {
            id: Some(1),
            live: Some(&s),
            timeout: Some(std::time::Duration::from_secs(30)),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(ok_run.output, ["budget-ok"]);
    // 2 AA scans + 255 Lua scans = 257 -> exceeds shared 256-scan limit.
    let err = make_budget_ct(255)
        .run_lua_with_options(cheat_star::lua::Session {
            id: Some(1),
            live: Some(&s),
            timeout: Some(std::time::Duration::from_secs(30)),
            ..Default::default()
        })
        .unwrap_err();
    assert!(
        format!("{err:#}").contains("Scan count limit exceeded"),
        "{err:#}"
    );

    // 3. Cumulative Rust-side retained hit memory across live scans is capped at 64 MiB.
    let mem_cap_ct = Table::parse(format!(
        r#"<CheatTable><LuaScript><![CDATA[
local scans = {{}}
for i = 1, 20 do
  local ms = createMemScan()
  ms.firstScan(soExactValue, vtByte, rtRounded, '0', nil,
    0x{start:X}, 0x{end:X}, '+W', fsmNotAligned, '', false, false, false, false)
  scans[i] = ms
end
]]></LuaScript></CheatTable>"#,
        start = base + 0x2000,
        end = base + 0x2000 + 300_000,
    ))
    .unwrap();
    let mem_err = mem_cap_ct
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&s),
            timeout: Some(std::time::Duration::from_secs(15)),
            ..Default::default()
        })
        .unwrap_err();
    assert!(
        format!("{mem_err:#}").contains("Live scan memory limit exceeded"),
        "{mem_err:#}"
    );

    t.quit();
}

#[test]
fn live_pointer_scan_nonzero_offsets_rebuild_roundtrip_and_cross_restart_aslr() {
    let mut t1 = Target::start();
    let session1 = t1.session();
    let target1 = t1.fields["chain_target"];
    let chain_root1 = t1.fields["chain_root"];
    let module1 = session1.module("cheat-star-fixture").unwrap();
    let expected_rva = chain_root1 - module1.base;

    let opts = PointerScanOptions {
        max_depth: 3,
        max_offset: 0x100,
        static_only: true,
        ..Default::default()
    };
    let result = session1
        .scan_pointers(target1, &opts, &Progress::default())
        .unwrap();
    assert_eq!(result.width, size_of::<usize>());
    assert!(result.edges_indexed > 0);
    let found = result
        .paths
        .iter()
        .find(|p| {
            p.module.as_deref() == Some("cheat-star-fixture")
                && p.base_offset == expected_rva
                && p.offsets == [0x20, 0x18]
        })
        .unwrap_or_else(|| {
            panic!(
                "missing static chain rva={expected_rva:#x} in {:?}",
                result.paths
            )
        })
        .clone();
    assert_eq!(found.root, chain_root1);

    // Rebuild heap chain in the same process and verify rescan narrows/survives cleanly.
    let rebuilt_reply = t1.send("REBUILD_CHAIN");
    let target1_rebuilt = u64::from_str_radix(
        rebuilt_reply
            .strip_prefix("chain_target 0x")
            .expect("chain_target hex reply"),
        16,
    )
    .unwrap();
    assert_ne!(target1_rebuilt, target1);

    let survived_rebuild = session1
        .rescan_pointers(&result.paths, target1_rebuilt, &Progress::default())
        .unwrap();
    assert!(
        survived_rebuild.iter().any(|p| p == &found),
        "static chain should survive REBUILD_CHAIN: {survived_rebuild:?}"
    );

    // Full .CT XML round-trip: to_record -> Table::append -> save_copy -> open -> watch -> observe & write_watch.
    let dir = tempfile::tempdir().unwrap();
    let ct_path = dir.path().join("pointer.CT");
    let mut table = Table::empty();
    table
        .append(vec![found.to_record("Chain value".into(), Kind::I32, 4)])
        .unwrap();
    let saved = table.save_copy(&ct_path).unwrap();
    assert!(!saved.changed());
    let reopened = Table::open(&ct_path).unwrap();
    assert_eq!(reopened.entries.len(), 1);
    assert_eq!(reopened.entries[0].offsets, vec!["18", "20"]);
    let plan = reopened.watch(0).unwrap();

    // Also verify expression() parses to the exact same Watch plan.
    let expr = found.expression();
    let expr_plan = Table::parse(format!(
        "<CheatTable><CheatEntries><CheatEntry><ID>0</ID><VariableType>4 Bytes</VariableType><ShowAsSigned>1</ShowAsSigned><Address>{expr}</Address></CheatEntry></CheatEntries></CheatTable>"
    ))
    .unwrap()
    .watch(0)
    .unwrap();
    assert_eq!(plan, expr_plan);

    let reading = session1
        .observe(&[&plan], &Default::default())
        .unwrap()
        .remove(0)
        .unwrap();
    assert_eq!(reading.location, target1_rebuilt);
    assert_eq!(reading.value, "555");

    let writable1 = Process::by_pid(t1.child.id())
        .unwrap()
        .attach_writable()
        .unwrap();
    let (written_at, written) = writable1
        .write_watch(&plan, &Default::default(), "888")
        .unwrap();
    assert_eq!(written_at, target1_rebuilt);
    assert_eq!(written.len(), 4);
    assert_eq!(t1.send("READ chain"), "888");

    // Cross-restart ASLR test: stop child #1, start fresh child #2 with new PID/ASLR/heap,
    // rescan paths from child #1 against child #2's chain_target.
    let paths_from_1 = result.paths;
    t1.quit();

    let t2 = Target::start();
    let session2 = t2.session();
    let target2 = t2.fields["chain_target"];
    let chain_root2 = t2.fields["chain_root"];
    let survived_restart = session2
        .rescan_pointers(&paths_from_1, target2, &Progress::default())
        .unwrap();
    let rebased = survived_restart
        .iter()
        .find(|p| {
            p.module.as_deref() == Some("cheat-star-fixture")
                && p.base_offset == expected_rva
                && p.offsets == [0x20, 0x18]
        })
        .unwrap_or_else(|| {
            panic!("static chain failed cross-restart ASLR rescan: {survived_restart:?}")
        });
    assert_eq!(rebased.root, chain_root2);

    // The exact same saved .CT file from child #1 resolves directly in child #2!
    let reading2 = session2
        .observe(&[&plan], &Default::default())
        .unwrap()
        .remove(0)
        .unwrap();
    assert_eq!(reading2.location, target2);
    assert_eq!(reading2.value, "555");

    t2.quit();
}

#[test]
fn offline_image_pointer_scanner_handles_cycles_unaligned_and_truncation() {
    fn hex_words(words: &[u64]) -> String {
        words
            .iter()
            .flat_map(|w| w.to_le_bytes())
            .map(|b| format!("{b:02X}"))
            .collect()
    }
    // 64-bit image with:
    // - module "app.bin" at 0x10000..0x11000:
    //   0x10004 (unaligned 4-byte offset!) -> 0x20000
    //   0x10010 (aligned) -> 0x20000
    // - 0x20000: offset +0x20 -> 0x30000
    // - 0x30000: offset +0x18 -> value 777
    // - cycle: 0x40000 -> 0x40008, 0x40008 -> 0x40000, 0x40010 -> 0x30018
    let mut mod_seg = [0u8; 0x20];
    mod_seg[0x04..0x0C].copy_from_slice(&0x20000u64.to_le_bytes());
    mod_seg[0x10..0x18].copy_from_slice(&0x20000u64.to_le_bytes());
    let mod_hex: String = mod_seg.iter().map(|b| format!("{b:02X}")).collect();

    let mut outer = [0u64; 6];
    outer[4] = 0x30000;
    let mut inner = [0u64; 5];
    inner[3] = 777;

    let img = MemoryImage::parse(
        &serde_json::to_vec(&json!({
            "pointer_size": 8,
            "modules": [{"name": "app.bin", "base": "10000", "size": "1000"}],
            "segments": [
                {"address": "10000", "bytes": mod_hex},
                {"address": "20000", "bytes": hex_words(&outer)},
                {"address": "30000", "bytes": hex_words(&inner)},
                {"address": "40000", "bytes": hex_words(&[0x40008, 0x40000, 0x30018])},
            ]
        }))
        .unwrap(),
    )
    .unwrap();

    // Aligned static scan finds 0x10010, skips 0x10004.
    let aligned = img
        .scan_pointers(
            0x30018,
            &PointerScanOptions {
                max_depth: 3,
                max_offset: 0x100,
                static_only: true,
                unaligned: false,
                ..Default::default()
            },
            &Progress::default(),
        )
        .unwrap();
    assert_eq!(aligned.paths.len(), 1);
    assert_eq!(aligned.paths[0].base_offset, 0x10);
    assert_eq!(aligned.paths[0].offsets, vec![0x20, 0x18]);

    // Unaligned scan finds both 0x10004 and 0x10010.
    let unaligned = img
        .scan_pointers(
            0x30018,
            &PointerScanOptions {
                max_depth: 3,
                max_offset: 0x100,
                static_only: true,
                unaligned: true,
                ..Default::default()
            },
            &Progress::default(),
        )
        .unwrap();
    assert_eq!(unaligned.paths.len(), 2);
    assert!(unaligned.paths.iter().any(|p| p.base_offset == 0x04));
    assert!(unaligned.paths.iter().any(|p| p.base_offset == 0x10));

    // Dynamic scan with cycle finishes cleanly without duplicate/infinite loops.
    let dynamic = img
        .scan_pointers(
            0x30018,
            &PointerScanOptions {
                max_depth: 4,
                max_offset: 0x100,
                static_only: false,
                ..Default::default()
            },
            &Progress::default(),
        )
        .unwrap();
    assert!(
        dynamic
            .paths
            .iter()
            .any(|p| p.module.is_none() && p.root == 0x20020)
    );
    assert!(
        dynamic
            .paths
            .iter()
            .any(|p| p.module.as_deref() == Some("app.bin"))
    );

    // Result cap sets truncated_results cleanly.
    let capped = img
        .scan_pointers(
            0x30018,
            &PointerScanOptions {
                max_depth: 3,
                max_offset: 0x100,
                static_only: true,
                unaligned: true,
                max_results: 1,
                ..Default::default()
            },
            &Progress::default(),
        )
        .unwrap();
    assert_eq!(capped.paths.len(), 1);
    assert!(capped.truncated_results);

    // Rescan against shifted ASLR image keeps only static module paths and updates root.
    let mut mod_seg2 = [0u8; 0x20];
    mod_seg2[0x10..0x18].copy_from_slice(&0x60000u64.to_le_bytes());
    let mod_hex2: String = mod_seg2.iter().map(|b| format!("{b:02X}")).collect();
    let mut outer2 = [0u64; 6];
    outer2[4] = 0x70000;
    let img2 = MemoryImage::parse(
        &serde_json::to_vec(&json!({
            "pointer_size": 8,
            "modules": [{"name": "app.bin", "base": "50000", "size": "1000"}],
            "segments": [
                {"address": "50000", "bytes": mod_hex2},
                {"address": "60000", "bytes": hex_words(&outer2)},
                {"address": "70000", "bytes": hex_words(&inner)},
            ]
        }))
        .unwrap(),
    )
    .unwrap();
    let survived = img2
        .rescan_pointers(&dynamic.paths, 0x70018, &Progress::default())
        .unwrap();
    assert_eq!(survived.len(), 1);
    assert_eq!(survived[0].module.as_deref(), Some("app.bin"));
    assert_eq!(survived[0].base_offset, 0x10);
    assert_eq!(survived[0].root, 0x50010);
    assert_eq!(survived[0].offsets, vec![0x20, 0x18]);
}

#[test]
fn live_disassemble_and_lua_disassembler_api() {
    let t = Target::start();
    let session = t.session();
    let code = t.fields["code"];

    let insns = session.disassemble(code, 16).unwrap();
    assert!(!insns.is_empty());
    assert_eq!(insns[0].address, code);
    for pair in insns.windows(2) {
        assert_eq!(
            pair[1].address,
            pair[0].address + pair[0].bytes.len() as u64,
            "non-contiguous instruction addresses: {pair:?}"
        );
    }
    for insn in &insns {
        assert!(!insn.bytes.is_empty() && insn.bytes.len() <= 15);
        assert!(!insn.hex.is_empty());
        assert!(!insn.text.is_empty());
    }
    assert_eq!(
        session.instruction_size(code).unwrap(),
        insns[0].bytes.len()
    );
    assert!(
        insns.iter().any(|i| i.branch_target.is_some()
            && i.symbol
                .as_deref()
                .is_some_and(|s| s.contains("cheat-star-fixture"))),
        "expected a branch/call instruction with fixture symbol in {insns:?}"
    );
    assert_eq!(
        session
            .disassemble(0, 4)
            .unwrap_err()
            .downcast_ref::<AccessError>(),
        Some(&AccessError::Missing(0))
    );
    assert!(session.disassemble(code, 0).is_err());
    assert!(session.disassemble(code, 513).is_err());

    let expected_hex = &insns[0].hex;
    let expected_text = &insns[0].text;
    let expected_len = insns[0].bytes.len();
    let expected_addr = format!("{code:08X}");
    let script = format!(
        r#"<CheatTable><LuaScript><![CDATA[
local line = disassemble(0x{code:X})
assert(line == Disassemble('{code:X}'))
local sz = getInstructionSize(0x{code:X})
assert(sz == GetInstructionSize('{code:X}') and sz == {expected_len})
local extra, opcode, bytes, address = splitDisassembledString(line)
local e2, o2, b2, a2 = SplitDisassembledString(line)
assert(extra == e2 and opcode == o2 and bytes == b2 and address == a2)
assert(address == '{expected_addr}', 'addr=' .. tostring(address))
assert(bytes == '{expected_hex}', 'bytes=' .. tostring(bytes))
assert(opcode == [[{expected_text}]], 'opcode=' .. tostring(opcode))
assert(not pcall(disassemble, 0))
assert(not pcall(getInstructionSize, 0))
print(opcode)
]]></LuaScript></CheatTable>"#
    );
    let run = Table::parse(script)
        .unwrap()
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&session),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(run.output, [expected_text.as_str()]);
    t.quit();
}

#[test]
fn subreaper_adopts_orphaned_grandchild_and_reaps_safely() {
    if std::env::var_os("CHEAT_STAR_SUBREAPER_ISOLATED").is_none() {
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "subreaper_adopts_orphaned_grandchild_and_reaps_safely",
                "--nocapture",
            ])
            .env("CHEAT_STAR_SUBREAPER_ISOLATED", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "isolated subreaper test failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    fn proc_state_ppid(pid: u32) -> Option<(String, u32)> {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let (_, fields) = stat.rsplit_once(')')?;
        let mut parts = fields.split_whitespace();
        let state = parts.next()?.to_owned();
        let ppid = parts.next()?.parse::<u32>().ok()?;
        Some((state, ppid))
    }

    fn wait_for_zombie(pid: u32, my_pid: u32) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while std::time::Instant::now() < deadline {
            if let Some((state, ppid)) = proc_state_ppid(pid)
                && state == "Z"
                && ppid == my_pid
            {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!(
            "pid {pid} did not become adopted zombie (state/ppid={:?})",
            proc_state_ppid(pid)
        );
    }

    fn spawn_orphaned_grandchild() -> (u32, u64, std::process::ChildStdin, BufReader<ChildStdout>) {
        let mut launcher = Command::new(env!("CARGO_BIN_EXE_cheat-star-fixture"))
            .arg("--spawn-grandchild")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let launcher_pid = launcher.id();
        let stdin = launcher.stdin.take().unwrap();
        let mut stdout = BufReader::new(launcher.stdout.take().unwrap());
        assert!(launcher.wait().unwrap().success());
        let mut line = String::new();
        assert_ne!(stdout.read_line(&mut line).unwrap(), 0);
        let hello: Value = serde_json::from_str(&line).unwrap();
        let grandchild_pid = hello["pid"].as_u64().unwrap() as u32;
        assert_ne!(grandchild_pid, launcher_pid);
        let score = u64::from_str_radix(
            hello["fields"]["score"]
                .as_str()
                .unwrap()
                .strip_prefix("0x")
                .unwrap(),
            16,
        )
        .unwrap();
        (grandchild_pid, score, stdin, stdout)
    }

    let my_pid = std::process::id();
    assert!(!is_subreaper().unwrap());
    enable_subreaper().unwrap();
    enable_subreaper().unwrap();
    assert!(is_subreaper().unwrap());

    let (grandchild_pid, score_addr, mut gc_stdin, mut gc_stdout) = spawn_orphaned_grandchild();
    let (state, ppid) = proc_state_ppid(grandchild_pid).expect("grandchild missing from /proc");
    assert_ne!(state, "Z", "grandchild should still be running");
    assert_eq!(
        ppid, my_pid,
        "orphaned grandchild must be reparented to subreaper PID {my_pid}, got {ppid}"
    );

    // Attach under ptrace_scope=1 and read live `score` from the adopted grandchild.
    let session = Process::by_pid(grandchild_pid).unwrap().attach().unwrap();
    let score_watch = watch(&format!("{score_addr:X}"));
    let reading = session
        .observe(&[&score_watch], &Default::default())
        .unwrap()
        .remove(0)
        .unwrap();
    assert_eq!(reading.value, "713942875");

    writeln!(gc_stdin, "INC score 5").unwrap();
    gc_stdin.flush().unwrap();
    let mut ack = String::new();
    gc_stdout.read_line(&mut ack).unwrap();
    assert_eq!(ack.trim(), "OK");
    let reading = session
        .observe(&[&score_watch], &Default::default())
        .unwrap()
        .remove(0)
        .unwrap();
    assert_eq!(reading.value, "713942880");

    // Start both a live Launched child and an already-exited direct Child to verify
    // `reap_adopted` neither disturbs running processes nor steals excluded exit statuses.
    let mut live_cmd = Command::new(env!("CARGO_BIN_EXE_cheat-star-fixture"));
    live_cmd.stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut other_live = Launched::spawn(&mut live_cmd).unwrap();
    let other_live_pid = other_live.pid();

    let mut other_zombie = Command::new("sh")
        .args(["-c", "exit 42"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let other_zombie_pid = other_zombie.id();
    wait_for_zombie(other_zombie_pid, my_pid);

    // While grandchild is still running, reap_adopted must reap 0 and leave it alive.
    assert_eq!(reap_adopted(&[other_live_pid, other_zombie_pid]), 0);
    assert!(
        session
            .observe(&[&score_watch], &Default::default())
            .is_ok()
    );

    // Stop the orphaned grandchild so it becomes an adopted zombie, then reap it safely.
    writeln!(gc_stdin, "QUIT").unwrap();
    gc_stdin.flush().unwrap();
    ack.clear();
    gc_stdout.read_line(&mut ack).unwrap();
    assert_eq!(ack.trim(), "OK");
    drop(gc_stdin);
    drop(gc_stdout);
    wait_for_zombie(grandchild_pid, my_pid);

    let reaped = reap_adopted(&[other_live_pid, other_zombie_pid]);
    assert!(
        reaped >= 1,
        "expected to reap orphaned grandchild, got {reaped}"
    );
    assert!(
        proc_state_ppid(grandchild_pid).is_none(),
        "grandchild {grandchild_pid} should be fully reaped"
    );
    assert!(other_live.try_wait().unwrap().is_none());
    let status = other_zombie.wait().unwrap();
    assert_eq!(status.code(), Some(42));

    // Verify Launched::reap_orphans reaps adopted zombies without disturbing self.child.
    let (gc2_pid, _, mut gc2_stdin, mut gc2_stdout) = spawn_orphaned_grandchild();
    writeln!(gc2_stdin, "QUIT").unwrap();
    gc2_stdin.flush().unwrap();
    ack.clear();
    gc2_stdout.read_line(&mut ack).unwrap();
    drop(gc2_stdin);
    drop(gc2_stdout);
    wait_for_zombie(gc2_pid, my_pid);
    assert!(other_live.reap_orphans() >= 1);
    assert!(proc_state_ppid(gc2_pid).is_none());
    assert!(other_live.try_wait().unwrap().is_none());

    // Verify Launched::stop reaps adopted zombies cleanly when subreaper is active.
    let (gc3_pid, _, mut gc3_stdin, mut gc3_stdout) = spawn_orphaned_grandchild();
    writeln!(gc3_stdin, "QUIT").unwrap();
    gc3_stdin.flush().unwrap();
    ack.clear();
    gc3_stdout.read_line(&mut ack).unwrap();
    drop(gc3_stdin);
    drop(gc3_stdout);
    wait_for_zombie(gc3_pid, my_pid);
    other_live.stop().unwrap();
    assert!(proc_state_ppid(gc3_pid).is_none());
}

#[test]
fn live_code_patching_and_rollback_with_write_policy_code_patch() {
    let mut t = Target::start();
    let bonus_fn = t.fields["bonus_fn"];
    assert_eq!(t.send("CALL_BONUS 41"), "42");

    let rw_default = Process::by_pid(t.child.id())
        .unwrap()
        .attach_writable()
        .unwrap();
    let orig_bytes = rw_default.read_bytes(bonus_fn, 6).unwrap();
    let orig_hex: String = orig_bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ");

    let aa_script = format!(
        r#"
[ENABLE]
assert({bonus_fn:X}, {orig_hex})
{bonus_fn:X}:
  mov eax, #999
  ret

[DISABLE]
{bonus_fn:X}:
  db {orig_hex}
"#
    );

    // 1. Default WritePolicy::PrivateData MUST refuse patching r-xp code pages!
    let mut syms = std::collections::BTreeMap::new();
    let err = cheat_star::compat::run_aa_script_session(
        &rw_default,
        &aa_script,
        true,
        cheat_star::scan::WritePolicy::PrivateData,
        &mut syms,
    )
    .unwrap_err();
    assert_eq!(
        err.downcast_ref::<AccessError>(),
        Some(&AccessError::Missing(bonus_fn)),
        "expected PrivateData to reject r-xp patch with Missing, got: {err:#}"
    );
    assert_eq!(t.send("CALL_BONUS 41"), "42");

    // 2. Read-only live Lua autoAssemble rejects write patches with read_only!
    let ro = t.session();
    let lua_ro = Table::parse(format!(
        r#"<CheatTable><LuaScript><![CDATA[
local ok, err = autoAssemble([[{aa_script}]])
assert(ok == false and err:find('read_only'), 'expected read_only, got: ' .. tostring(err))
print('live-ro-rejected')
]]></LuaScript></CheatTable>"#
    ))
    .unwrap();
    let ro_run = lua_ro
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&ro),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(ro_run.output, ["live-ro-rejected"]);

    // 3. Opt-in WritePolicy::CodePatch patches the live r-xp function cleanly!
    let check = cheat_star::compat::check_aa_script_session(
        &rw_default,
        &aa_script,
        true,
        cheat_star::scan::WritePolicy::CodePatch,
        &syms,
    );
    assert!(check.ok, "CodePatch check failed: {:?}", check.error);
    assert_eq!(check.patches.len(), 1);
    assert_eq!(check.patches[0].original, orig_bytes);

    let applied = cheat_star::compat::run_aa_script_session(
        &rw_default,
        &aa_script,
        true,
        cheat_star::scan::WritePolicy::CodePatch,
        &mut syms,
    )
    .unwrap();
    assert_eq!(applied.patches.len(), 1);
    assert_eq!(t.send("CALL_BONUS 41"), "999");

    // 4. [DISABLE] restores original bytes and original behavior!
    let restored = cheat_star::compat::run_aa_script_session(
        &rw_default,
        &aa_script,
        false,
        cheat_star::scan::WritePolicy::CodePatch,
        &mut syms,
    )
    .unwrap();
    assert_eq!(restored.patches.len(), 1);
    assert_eq!(rw_default.read_bytes(bonus_fn, 6).unwrap(), orig_bytes);
    assert_eq!(t.send("CALL_BONUS 41"), "42");

    // 5. Live Lua autoAssemble on a session explicitly attached with WritePolicy::CodePatch.
    let code_session = Process::by_pid(t.child.id())
        .unwrap()
        .attach_writable_with_policy(cheat_star::scan::WritePolicy::CodePatch)
        .unwrap();
    let lua_patch = Table::parse(format!(
        r#"<CheatTable><LuaScript><![CDATA[
local ok, info = autoAssemble([[{aa_script}]])
assert(ok == true, tostring(info))
print('patched-via-lua')
]]></LuaScript></CheatTable>"#
    ))
    .unwrap();
    let run = lua_patch
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&code_session),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(run.output, ["patched-via-lua"]);
    assert_eq!(t.send("CALL_BONUS 41"), "999");

    // Cleanly restore via [DISABLE] before quitting.
    cheat_star::compat::run_aa_script_session(
        &code_session,
        &aa_script,
        false,
        cheat_star::scan::WritePolicy::CodePatch,
        &mut syms,
    )
    .unwrap();
    assert_eq!(t.send("CALL_BONUS 41"), "42");
    t.quit();
}

fn maps_contains_addr(pid: u32, addr: u64) -> bool {
    let Ok(text) = std::fs::read_to_string(format!("/proc/{pid}/maps")) else {
        return false;
    };
    text.lines().any(|line| {
        line.split_whitespace()
            .next()
            .and_then(|span| span.split_once('-'))
            .and_then(|(s, e)| {
                Some((
                    u64::from_str_radix(s, 16).ok()?,
                    u64::from_str_radix(e, 16).ok()?,
                ))
            })
            .is_some_and(|(s, e)| addr >= s && addr < e)
    })
}

fn count_rwxp_mappings(pid: u32) -> usize {
    std::fs::read_to_string(format!("/proc/{pid}/maps"))
        .unwrap_or_default()
        .lines()
        .filter(|line| line.split_whitespace().nth(1) == Some("rwxp"))
        .count()
}

fn build_bonus_cave_script(session: &cheat_star::scan::Session, bonus_fn: u64) -> String {
    let insns = session.disassemble(bonus_fn, 8).unwrap();
    let mut covered = Vec::new();
    let mut hook_len = 0usize;
    for insn in &insns {
        assert!(insn.valid, "invalid prologue instruction: {insn:?}");
        covered.push(insn.clone());
        hook_len += insn.bytes.len();
        if hook_len >= 5 {
            break;
        }
    }
    assert!(hook_len >= 5, "compute_bonus too short to hook: {insns:?}");
    let orig_hex: String = covered
        .iter()
        .flat_map(|i| i.bytes.iter())
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ");
    let reasm_lines: String = covered
        .iter()
        .map(|i| format!("  reassemble({:X})\n", i.address))
        .collect();
    let nops = "  nop\n".repeat(hook_len - 5);
    format!(
        r#"[ENABLE]
alloc(newmem, 2048, {bonus_fn:X})
label(returnhere)
assert({bonus_fn:X}, {orig_hex})

newmem:
  mov edi, #100
{reasm_lines}  jmp returnhere

{bonus_fn:X}:
  jmp newmem
{nops}returnhere:

[DISABLE]
{bonus_fn:X}:
  db {orig_hex}
dealloc(newmem)
"#
    )
}

#[test]
fn live_aa_code_cave_injection_enable_disable_and_dry_run() {
    let mut t = Target::start();
    let pid = t.child.id();
    let bonus_fn = t.fields["bonus_fn"];
    assert_eq!(t.send("CALL_BONUS 41"), "42");
    // Keep a second background thread actively running during Stop-All + RIP-guarded patching.
    assert_eq!(t.send("DECAY"), "OK");

    let session = Process::by_pid(pid)
        .unwrap()
        .attach_writable_with_policy(cheat_star::scan::WritePolicy::CodePatch)
        .unwrap();
    let script = build_bonus_cave_script(&session, bonus_fn);
    let mut syms = BTreeMap::new();

    // 1. Dry-run autoAssembleCheck MUST have zero side effects (no new mappings, no patch).
    let rwx_before = count_rwxp_mappings(pid);
    let check = cheat_star::compat::check_aa_script_session(
        &session,
        &script,
        true,
        cheat_star::scan::WritePolicy::CodePatch,
        &syms,
    );
    assert!(check.ok, "dry-run check failed: {:?}", check.error);
    assert_eq!(check.patches.len(), 2);
    assert_eq!(count_rwxp_mappings(pid), rwx_before);
    assert!(session.named_allocation("newmem").is_none());
    assert_eq!(t.send("CALL_BONUS 41"), "42");

    // 2. [ENABLE] allocates cave near bonus_fn, writes cave FIRST, then RIP-guards hook.
    let enabled = cheat_star::compat::run_aa_script_session(
        &session,
        &script,
        true,
        cheat_star::scan::WritePolicy::CodePatch,
        &mut syms,
    )
    .unwrap();
    let &(cave_addr, cave_size) = enabled.allocations.get("newmem").expect("missing newmem");
    assert_eq!(cave_size, 2048);
    assert!(
        cave_addr.abs_diff(bonus_fn) < i32::MAX as u64,
        "cave {cave_addr:#x} not within ±2 GiB of {bonus_fn:#x}"
    );
    assert!(
        maps_contains_addr(pid, cave_addr),
        "cave {cave_addr:#x} must be mapped in /proc/{pid}/maps"
    );
    assert_eq!(t.send("CALL_BONUS 41"), "101");

    // 3. [DISABLE] restores hook bytes FIRST, then unmaps cave cleanly.
    let disabled = cheat_star::compat::run_aa_script_session(
        &session,
        &script,
        false,
        cheat_star::scan::WritePolicy::CodePatch,
        &mut syms,
    )
    .unwrap();
    assert_eq!(disabled.deallocated, vec!["newmem"]);
    assert!(
        !maps_contains_addr(pid, cave_addr),
        "cave {cave_addr:#x} must be unmapped after [DISABLE]"
    );
    assert!(session.named_allocation("newmem").is_none());
    assert_eq!(t.send("CALL_BONUS 41"), "42");

    assert_eq!(t.send("STOP_DECAY"), "OK");
    t.quit();
}

#[test]
fn live_aa_enable_rollback_deallocates_cave_on_mid_script_failure() {
    let t = Target::start();
    let pid = t.child.id();
    let bonus_fn = t.fields["bonus_fn"];
    let session = Process::by_pid(pid)
        .unwrap()
        .attach_writable_with_policy(cheat_star::scan::WritePolicy::CodePatch)
        .unwrap();

    let rwx_before = count_rwxp_mappings(pid);
    let failing_script = format!(
        r#"[ENABLE]
alloc(leakcheck, 4096, {bonus_fn:X})
assert({bonus_fn:X}, FF FF FF FF)
leakcheck:
  nop
"#
    );
    let mut syms = BTreeMap::new();
    let err = cheat_star::compat::run_aa_script_session(
        &session,
        &failing_script,
        true,
        cheat_star::scan::WritePolicy::CodePatch,
        &mut syms,
    )
    .unwrap_err();
    assert!(format!("{err:#}").contains("assert mismatch"), "{err:#}");
    assert_eq!(
        count_rwxp_mappings(pid),
        rwx_before,
        "failed [ENABLE] leaked an rwxp mapping"
    );
    assert!(session.named_allocation("leakcheck").is_none());
    assert!(session.remote_allocations().is_empty());
    t.quit();
}

#[test]
fn live_lua_allocate_memory_dealloc_code_cave_and_read_only_rejection() {
    let mut t = Target::start();
    let pid = t.child.id();
    let bonus_fn = t.fields["bonus_fn"];
    let score = t.fields["score"];

    // 1. Read-only live session rejects allocateMemory and deAlloc with read_only.
    let ro = t.session();
    let ro_table = Table::parse(format!(
        r#"<CheatTable><LuaScript><![CDATA[
local ok1, err1 = pcall(allocateMemory, 4096)
assert(not ok1 and tostring(err1):find('read_only'), 'expected read_only, got: ' .. tostring(err1))
local ok2, err2 = pcall(deAlloc, 0x{score:X})
assert(not ok2 and tostring(err2):find('read_only'), 'expected read_only, got: ' .. tostring(err2))
print('ro-alloc-blocked')
]]></LuaScript></CheatTable>"#
    ))
    .unwrap();
    let ro_run = ro_table
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&ro),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(ro_run.output, ["ro-alloc-blocked"]);

    // 2. Writable PrivateData session rejects allocateMemory (requires CodePatch).
    let rw_priv = Process::by_pid(pid).unwrap().attach_writable().unwrap();
    let priv_table = Table::parse(
        r#"<CheatTable><LuaScript><![CDATA[
local ok, err = pcall(allocateMemory, 4096)
assert(not ok and tostring(err):find('CodePatch'), 'expected CodePatch error, got: ' .. tostring(err))
print('priv-blocked')
]]></LuaScript></CheatTable>"#
            .into(),
    )
    .unwrap();
    let priv_run = priv_table
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&rw_priv),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(priv_run.output, ["priv-blocked"]);

    // 3. Writable CodePatch session: allocateMemory/deAlloc + autoAssemble code cave!
    let rw_code = Process::by_pid(pid)
        .unwrap()
        .attach_writable_with_policy(cheat_star::scan::WritePolicy::CodePatch)
        .unwrap();
    let cave_script = build_bonus_cave_script(&rw_code, bonus_fn);
    let rwx_before = count_rwxp_mappings(pid);
    let code_table = Table::parse(format!(
        r#"<CheatTable><LuaScript><![CDATA[
local mem = allocateMemory(4096, 0x{bonus_fn:X})
assert(type(mem) == 'number' and mem > 0)
writeInteger(mem, 123456)
assert(readInteger(mem) == 123456)
assert(deAlloc(mem) == true)

local script = [===[{cave_script}]===]
local chk, cerr = autoAssembleCheck(script, true)
assert(chk == true, tostring(cerr))
local ok, info = autoAssemble(script)
assert(ok == true and type(info) == 'table' and info.allocs.newmem ~= nil, tostring(info))
print(string.format('cave=%X', info.allocs.newmem.address))
local dok, derr = autoAssemble(script, info)
assert(dok == true, tostring(derr))
print('lua-cave-ok')
]]></LuaScript></CheatTable>"#
    ))
    .unwrap();
    let run = code_table
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&rw_code),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(run.output.len(), 2, "{:?}", run.output);
    assert_eq!(run.output[1], "lua-cave-ok");
    let cave_hex = run.output[0].strip_prefix("cave=").unwrap();
    let cave_addr = u64::from_str_radix(cave_hex, 16).unwrap();
    assert!(!maps_contains_addr(pid, cave_addr));
    assert_eq!(count_rwxp_mappings(pid), rwx_before);
    assert_eq!(t.send("CALL_BONUS 41"), "42");

    t.quit();
}

#[test]
fn live_watch_access_captures_main_and_newly_spawned_threads() {
    let mut t = Target::start();
    let pid = t.child.id();
    let score = t.fields["score"];
    let session = t.session();

    // 1. Write watchpoint: captures main thread (TOUCH) AND newly cloned thread (SPAWN_WRITER).
    let mut watcher = session
        .watch_access(score, cheat_star::scan::WatchAccess::Write, 4)
        .unwrap();
    assert_eq!(t.send("TOUCH"), "OK");
    assert_eq!(t.send("TOUCH"), "OK");
    assert_eq!(t.send("SPAWN_WRITER"), "OK");

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    let report = loop {
        let rep = watcher.hits();
        if rep.total_hits >= 5
            && rep.hits.iter().any(|h| h.last_tid == pid)
            && rep.hits.iter().any(|h| h.last_tid != pid)
        {
            break rep;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "expected main + spawned thread write hits, got: {rep:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    assert!(report.active);
    assert!(report.error.is_none(), "{report:?}");
    assert!(report.hits.len() >= 2, "expected distinct RIPs: {report:?}");
    for hit in &report.hits {
        assert!(
            hit.instruction_address < hit.rip,
            "expected preceding instruction address < trap RIP: {hit:?}"
        );
        assert!(!hit.instruction.is_empty(), "empty instruction: {hit:?}");
        assert!(
            hit.module_offset
                .as_deref()
                .is_some_and(|m| m.contains("cheat-star-fixture")),
            "expected fixture module offset: {hit:?}"
        );
        assert_eq!(hit.registers.rip, hit.rip);
        assert_ne!(hit.registers.rsp, 0);
    }

    watcher.stop().unwrap();
    let stopped = watcher.hits();
    assert!(!stopped.active);

    // Target continues executing cleanly after detach.
    let before_touch: i32 = t.send("READ score").parse().unwrap();
    assert_eq!(t.send("TOUCH"), "OK");
    let after_touch: i32 = t.send("READ score").parse().unwrap();
    assert_eq!(after_touch, before_touch + 1);

    // 2. ReadWrite watchpoint captures read-only access (READ score).
    let mut rw_watcher = session
        .watch_access(score, cheat_star::scan::WatchAccess::ReadWrite, 4)
        .unwrap();
    let _ = t.send("READ score");
    let rw_deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    let rw_report = loop {
        let rep = rw_watcher.hits();
        if rep.total_hits >= 1 {
            break rep;
        }
        assert!(
            std::time::Instant::now() < rw_deadline,
            "expected ReadWrite hit on READ score: {rep:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    assert!(!rw_report.hits.is_empty());
    assert!(!rw_report.hits[0].instruction.is_empty());
    rw_watcher.stop().unwrap();

    t.quit();
}

#[test]
fn live_watch_instruction_addresses_from_write_watchpoint() {
    let mut t = Target::start();
    let score = t.fields["score"];
    let session = t.session();

    // Step 1: "Find what writes to this address" on `score`.
    let mut write_watcher = session
        .watch_access(score, cheat_star::scan::WatchAccess::Write, 4)
        .unwrap();
    assert_eq!(t.send("TOUCH"), "OK");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    let write_report = loop {
        let rep = write_watcher.hits();
        if !rep.hits.is_empty() {
            break rep;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "expected write hit on score, got: {rep:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    let insn_addr = write_report.hits[0].instruction_address;
    write_watcher.stop().unwrap();

    // Step 2: "Find out what addresses this instruction accesses" on that instruction.
    let mut insn_watcher = session.watch_instruction_addresses(insn_addr).unwrap();
    for _ in 0..3 {
        assert_eq!(t.send("TOUCH"), "OK");
    }
    let insn_deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    let insn_report = loop {
        let rep = insn_watcher.hits();
        if rep
            .entries
            .iter()
            .any(|e| e.address == score && e.count >= 3)
        {
            break rep;
        }
        assert!(
            std::time::Instant::now() < insn_deadline,
            "expected score ({score:#x}) among accessed addresses, got: {rep:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    };

    assert!(insn_report.active);
    assert!(insn_report.error.is_none(), "{insn_report:?}");
    assert_eq!(insn_report.instruction_address, insn_addr);
    assert!(!insn_report.instruction.is_empty());
    assert!(
        insn_report
            .module_offset
            .as_deref()
            .is_some_and(|m| m.contains("cheat-star-fixture")),
        "{insn_report:?}"
    );
    let score_entry = insn_report
        .entries
        .iter()
        .find(|e| e.address == score)
        .expect("score entry present");
    assert_eq!(score_entry.count, 3);

    insn_watcher.stop().unwrap();
    assert!(!insn_watcher.hits().active);

    // Target stays healthy after detach.
    let before: i32 = t.send("READ score").parse().unwrap();
    assert_eq!(t.send("TOUCH"), "OK");
    let after: i32 = t.send("READ score").parse().unwrap();
    assert_eq!(after, before + 1);

    // Step 3: Generate an AOB Injection template at `insn_addr`, enable it live
    // (allocating a real ±2 GiB code cave), verify TOUCH still executes through the
    // cave, and disable it cleanly restoring the original bytes.
    let rw = Process::by_pid(t.child.id())
        .unwrap()
        .attach_writable_with_policy(cheat_star::scan::WritePolicy::CodePatch)
        .unwrap();
    let tpl = cheat_star::compat::generate_injection_template_session(
        &rw,
        insn_addr,
        &cheat_star::compat::InjectionTemplateOptions::default(),
    )
    .unwrap();
    assert!(tpl.aob_unique, "expected unique AOB in fixture: {tpl:?}");
    assert!(tpl.stolen_bytes.len() >= 5);

    let mut symbols = std::collections::BTreeMap::new();
    let enabled = cheat_star::compat::run_aa_script_session(
        &rw,
        &tpl.script,
        true,
        cheat_star::scan::WritePolicy::CodePatch,
        &mut symbols,
    )
    .unwrap();
    assert!(enabled.allocations.contains_key("newmem"));

    // Target executes through the newly injected code cave!
    let before_hook: i32 = t.send("READ score").parse().unwrap();
    assert_eq!(t.send("TOUCH"), "OK");
    let after_hook: i32 = t.send("READ score").parse().unwrap();
    assert_eq!(after_hook, before_hook + 1);

    // Disable restores original bytes and deallocates the cave.
    let disabled = cheat_star::compat::run_aa_script_session(
        &rw,
        &tpl.script,
        false,
        cheat_star::scan::WritePolicy::CodePatch,
        &mut symbols,
    )
    .unwrap();
    assert!(disabled.deallocated.iter().any(|n| n == "newmem"));

    let before_after: i32 = t.send("READ score").parse().unwrap();
    assert_eq!(t.send("TOUCH"), "OK");
    let after_after: i32 = t.send("READ score").parse().unwrap();
    assert_eq!(after_after, before_after + 1);
    t.quit();
}

#[test]
fn live_mutual_exclusion_between_watch_access_and_remote_alloc() {
    let mut t = Target::start();
    let pid = t.child.id();
    let score = t.fields["score"];
    let session = Process::by_pid(pid)
        .unwrap()
        .attach_writable_with_policy(cheat_star::scan::WritePolicy::CodePatch)
        .unwrap();

    let mut watcher = session
        .watch_access(score, cheat_star::scan::WatchAccess::Write, 4)
        .unwrap();

    // Remote mmap MUST fail with AccessError::Busy while watcher holds PidGuard.
    let err = session.allocate_memory(4096, None).unwrap_err();
    assert!(
        matches!(
            err.downcast_ref::<AccessError>(),
            Some(AccessError::Busy(_))
        ),
        "expected Busy while watch_access active, got: {err:#}"
    );

    // Watcher remains completely undisturbed and continues recording hits.
    assert_eq!(t.send("TOUCH"), "OK");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        let rep = watcher.hits();
        if rep.total_hits >= 1 {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "watcher was disturbed after Busy rejection: {rep:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    // After stopping watcher, allocate_memory and free_memory succeed cleanly.
    watcher.stop().unwrap();
    let addr = session.allocate_memory(4096, None).unwrap();
    assert!(maps_contains_addr(pid, addr));
    session.free_memory(addr, None).unwrap();
    assert!(!maps_contains_addr(pid, addr));

    t.quit();
}

#[test]
fn live_remote_allocation_budget_pruning_and_busy_disable_retry() {
    let t = Target::start();
    let pid = t.child.id();
    let score = t.fields["score"];
    let session = Process::by_pid(pid)
        .unwrap()
        .attach_writable_with_policy(cheat_star::scan::WritePolicy::CodePatch)
        .unwrap();

    // 1. Cumulative byte cap (64 MiB): 4 x 16 MiB succeeds, 5th fails, freeing one allows allocating again.
    let chunk = cheat_star::scan::MAX_REMOTE_SIZE;
    let mut blocks = Vec::new();
    for _ in 0..4 {
        blocks.push(session.allocate_memory(chunk, None).unwrap());
    }
    let cap_err = session.allocate_memory(4096, None).unwrap_err();
    assert!(
        format!("{cap_err:#}").contains("byte limit"),
        "expected byte limit error, got: {cap_err:#}"
    );
    session.free_memory(blocks.pop().unwrap(), None).unwrap();
    let recovered = session.allocate_memory(4096, None).unwrap();
    session.free_memory(recovered, None).unwrap();
    for addr in blocks {
        session.free_memory(addr, None).unwrap();
    }
    assert!(session.remote_allocations().is_empty());

    // 2. Direct free_memory prunes matching named_allocations.
    let mut syms = BTreeMap::new();
    let script = "[ENABLE]\nalloc(pruneme, 4096)\npruneme:\n  nop\n[DISABLE]\ndealloc(pruneme)\n";
    let enabled = cheat_star::compat::run_aa_script_session(
        &session,
        script,
        true,
        cheat_star::scan::WritePolicy::CodePatch,
        &mut syms,
    )
    .unwrap();
    let (pruned_addr, _) = enabled.allocations["pruneme"];
    assert!(session.named_allocation("pruneme").is_some());
    session.free_memory(pruned_addr, None).unwrap();
    assert!(
        session.named_allocation("pruneme").is_none(),
        "free_memory must prune stale named_allocations entry"
    );

    // 3. Busy during [DISABLE] dealloc preserves cave tracking so retrying [DISABLE] succeeds cleanly.
    let two_cave = r#"[ENABLE]
alloc(cave1, 4096)
alloc(cave2, 4096)
cave1:
  nop
cave2:
  nop
[DISABLE]
dealloc(cave1)
dealloc(cave2)
"#;
    let en2 = cheat_star::compat::run_aa_script_session(
        &session,
        two_cave,
        true,
        cheat_star::scan::WritePolicy::CodePatch,
        &mut syms,
    )
    .unwrap();
    let (c1, _) = en2.allocations["cave1"];
    let (c2, _) = en2.allocations["cave2"];
    assert!(maps_contains_addr(pid, c1) && maps_contains_addr(pid, c2));

    // Hold PidGuard via watch_access so [DISABLE]'s dealloc returns Busy.
    let mut watcher = session
        .watch_access(score, cheat_star::scan::WatchAccess::Write, 4)
        .unwrap();
    let busy_err = cheat_star::compat::run_aa_script_session(
        &session,
        two_cave,
        false,
        cheat_star::scan::WritePolicy::CodePatch,
        &mut syms,
    )
    .unwrap_err();
    assert!(
        matches!(
            busy_err.downcast_ref::<AccessError>(),
            Some(AccessError::Busy(_))
        ),
        "expected Busy on [DISABLE] dealloc while watcher active, got: {busy_err:#}"
    );
    // Both caves remain tracked and mapped after Busy.
    assert!(session.named_allocation("cave1").is_some());
    assert!(session.named_allocation("cave2").is_some());
    assert!(maps_contains_addr(pid, c1) && maps_contains_addr(pid, c2));
    watcher.stop().unwrap();

    // Free cave1 directly, then retry [DISABLE]: cave1 is skipped without double-munmap and cave2 is freed!
    session.free_memory(c1, None).unwrap();
    let dis2 = cheat_star::compat::run_aa_script_session(
        &session,
        two_cave,
        false,
        cheat_star::scan::WritePolicy::CodePatch,
        &mut syms,
    )
    .unwrap();
    assert_eq!(dis2.deallocated, vec!["cave2"]);
    assert!(!maps_contains_addr(pid, c1) && !maps_contains_addr(pid, c2));
    assert!(session.remote_allocations().is_empty());

    // 4. Lua autoAssemble(script, disableInfo) also prunes disableInfo.allocs and avoids double-munmap.
    let lua_retry = Table::parse(
        r#"<CheatTable><LuaScript><![CDATA[
local script = [[
[ENABLE]
alloc(lcave1, 4096)
alloc(lcave2, 4096)
lcave1:
  nop
lcave2:
  nop
[DISABLE]
dealloc(lcave1)
dealloc(lcave2)
]]
local ok, info = autoAssemble(script)
assert(ok and info.allocs.lcave1 and info.allocs.lcave2)
assert(deAlloc(info.allocs.lcave1.address) == true)
-- Retrying disable via disableInfo must skip already-freed lcave1 and free lcave2 cleanly.
local dok, derr = autoAssemble(script, info)
assert(dok == true, tostring(derr))
assert(info.allocs.lcave2 == nil)
print('lua-retry-ok')
]]></LuaScript></CheatTable>"#
            .into(),
    )
    .unwrap();
    let lua_run = lua_retry
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&session),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(lua_run.output, ["lua-retry-ok"]);
    assert!(session.remote_allocations().is_empty());

    // 5. Unknown/typo dealloc(name) fails with an explicit error (both Session AA and Lua AA).
    let typo_script = "[DISABLE]\ndealloc(nonexistent_typo)\n";
    let typo_err = cheat_star::compat::run_aa_script_session(
        &session,
        typo_script,
        false,
        cheat_star::scan::WritePolicy::CodePatch,
        &mut syms,
    )
    .unwrap_err();
    assert!(
        format!("{typo_err:#}").contains("Unknown allocation 'nonexistent_typo' for dealloc"),
        "expected unknown allocation error, got: {typo_err:#}"
    );
    let lua_typo = Table::parse(
        r#"<CheatTable><LuaScript><![CDATA[
local ok, err = autoAssemble("[DISABLE]\ndealloc(nonexistent_typo)\n", {})
assert(not ok and tostring(err):find("Unknown allocation 'nonexistent_typo' for dealloc", 1, true),
    'expected unknown allocation error, got: ' .. tostring(err))
print('lua-typo-rejected')
]]></LuaScript></CheatTable>"#
            .into(),
    )
    .unwrap();
    let lua_typo_run = lua_typo
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&session),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(lua_typo_run.output, ["lua-typo-rejected"]);

    t.quit();
}

#[test]
fn live_concurrent_remote_allocations_respect_session_byte_cap() {
    let t = Target::start();
    let pid = t.child.id();
    let session = std::sync::Arc::new(
        Process::by_pid(pid)
            .unwrap()
            .attach_writable_with_policy(cheat_star::scan::WritePolicy::CodePatch)
            .unwrap(),
    );

    // Pre-allocate 3 x 16 MiB = 48 MiB so strictly one more 16 MiB block fits in the 64 MiB cap.
    let chunk = cheat_star::scan::MAX_REMOTE_SIZE;
    let mut base_blocks = Vec::new();
    for _ in 0..3 {
        base_blocks.push(session.allocate_memory(chunk, None).unwrap());
    }

    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let mut handles = Vec::new();
    for _ in 0..2 {
        let s = std::sync::Arc::clone(&session);
        let b = std::sync::Arc::clone(&barrier);
        handles.push(std::thread::spawn(move || {
            b.wait();
            s.allocate_memory(chunk, None)
        }));
    }

    let mut extra = Vec::new();
    let mut failures = 0usize;
    for h in handles {
        match h.join().unwrap() {
            Ok(addr) => extra.push(addr),
            Err(_) => failures += 1,
        }
    }
    assert!(
        extra.len() <= 1,
        "concurrent allocate_memory exceeded MAX_TOTAL_REMOTE_BYTES: {extra:?}"
    );
    assert!(
        failures >= 1,
        "at least one concurrent caller must be rejected"
    );
    let tracked = session.remote_allocations();
    let total_bytes: usize = tracked.iter().map(|a| a.size.next_multiple_of(4096)).sum();
    assert!(
        total_bytes <= cheat_star::scan::MAX_TOTAL_REMOTE_BYTES,
        "tracked remote bytes {total_bytes} exceeded cap"
    );
    assert!(tracked.len() <= cheat_star::scan::MAX_REMOTE_ALLOCATIONS);

    // Free everything cleanly and confirm no dangling reservations block subsequent allocations.
    for addr in extra.into_iter().chain(base_blocks) {
        session.free_memory(addr, None).unwrap();
    }
    assert!(session.remote_allocations().is_empty());
    let probe = session.allocate_memory(chunk, None).unwrap();
    session.free_memory(probe, None).unwrap();

    t.quit();
}

#[test]
fn live_lua_patch_code_hook_stale_restore_and_ro_rejection() {
    let mut t = Target::start();
    let pid = t.child.id();
    let bonus_fn = t.fields["bonus_fn"];
    assert_eq!(t.send("CALL_BONUS 41"), "42");

    let rw_code = Process::by_pid(pid)
        .unwrap()
        .attach_writable_with_policy(cheat_star::scan::WritePolicy::CodePatch)
        .unwrap();
    let orig = rw_code.read_bytes(bonus_fn, 6).unwrap();
    let orig_hex: String = orig
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ");
    // `mov eax, 777; ret` = B8 09 03 00 00 C3 (6 bytes)
    let repl_hex = "B8 09 03 00 00 C3";

    // 1. Read-only live session rejects patchCode with read_only.
    let ro = t.session();
    let ro_table = Table::parse(format!(
        r#"<CheatTable><LuaScript><![CDATA[
local ok, err = pcall(patchCode, 0x{bonus_fn:X}, '{orig_hex}', '{repl_hex}')
assert(not ok and tostring(err):find('read_only'), 'expected read_only, got: ' .. tostring(err))
print('ro-patchcode-blocked')
]]></LuaScript></CheatTable>"#
    ))
    .unwrap();
    let ro_run = ro_table
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&ro),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(ro_run.output, ["ro-patchcode-blocked"]);
    assert_eq!(t.send("CALL_BONUS 41"), "42");

    // 2. Writable CodePatch session: patchCode hooks compute_bonus, rejects stale bytes, restores cleanly.
    let patch_table = Table::parse(format!(
        r#"<CheatTable><LuaScript><![CDATA[
assert(patchCode(0x{bonus_fn:X}, '{orig_hex}', '{repl_hex}') == true)
-- Mismatched expected bytes must fail with StaleBytes ("did not match").
local okStale, errStale = pcall(patchCode, 0x{bonus_fn:X}, '{orig_hex}', '90 90 90 90 90 90')
assert(not okStale and tostring(errStale):lower():find('did not match'), 'expected stale error, got: ' .. tostring(errStale))
print('patchcode-applied')
]]></LuaScript></CheatTable>"#
    ))
    .unwrap();
    let run = patch_table
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&rw_code),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(run.output, ["patchcode-applied"]);
    assert_eq!(t.send("CALL_BONUS 41"), "777");

    // 3. Restore original bytes via patchCode and verify CALL_BONUS returns 42 again.
    let restore_table = Table::parse(format!(
        r#"<CheatTable><LuaScript><![CDATA[
assert(patchCode(0x{bonus_fn:X}, '{repl_hex}', '{orig_hex}') == true)
print('patchcode-restored')
]]></LuaScript></CheatTable>"#
    ))
    .unwrap();
    let r2 = restore_table
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&rw_code),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(r2.output, ["patchcode-restored"]);
    assert_eq!(t.send("CALL_BONUS 41"), "42");
    t.quit();
}

#[test]
fn live_lua_compare_exchange_integer_cas_and_ro_rejection() {
    let mut t = Target::start();
    let pid = t.child.id();
    let score = t.fields["score"];
    assert_eq!(t.send("SET score 100"), "OK");

    // 1. Read-only live session rejects compareExchangeInteger with read_only.
    let ro = t.session();
    let ro_table = Table::parse(format!(
        r#"<CheatTable><LuaScript><![CDATA[
local ok, err = pcall(compareExchangeInteger, 0x{score:X}, 100, 200)
assert(not ok and tostring(err):find('read_only'), 'expected read_only, got: ' .. tostring(err))
print('ro-cas-blocked')
]]></LuaScript></CheatTable>"#
    ))
    .unwrap();
    let ro_run = ro_table
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&ro),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(ro_run.output, ["ro-cas-blocked"]);

    // 2. Default WritePolicy::PrivateData writable session is sufficient for CAS.
    let rw = Process::by_pid(pid).unwrap().attach_writable().unwrap();
    let cas_table = Table::parse(format!(
        r#"<CheatTable><LuaScript><![CDATA[
assert(compareExchangeInteger(0x{score:X}, 999, 200) == false)
assert(readInteger(0x{score:X}) == 100)
assert(compareExchangeInteger(0x{score:X}, 100, 555) == true)
assert(readInteger(0x{score:X}) == 555)
assert(compareExchangeInteger(0x{score:X}, 100, 666) == false)
print('cas-ok')
]]></LuaScript></CheatTable>"#
    ))
    .unwrap();
    let run = cas_table
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&rw),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(run.output, ["cas-ok"]);
    assert_eq!(t.send("READ score"), "555");
    t.quit();
}

#[test]
fn live_lua_full_access_makes_rw_page_rwx_and_ro_rejection() {
    let t = Target::start();
    let pid = t.child.id();

    let rw_code = Process::by_pid(pid)
        .unwrap()
        .attach_writable_with_policy(cheat_star::scan::WritePolicy::CodePatch)
        .unwrap();
    let page = rw_code
        .allocate_memory_with_prot(4096, None, cheat_star::scan::RemoteProt::ReadWrite)
        .unwrap();

    let perm_of = |addr: u64| -> Option<String> {
        let text = std::fs::read_to_string(format!("/proc/{pid}/maps")).ok()?;
        for line in text.lines() {
            let mut parts = line.split_whitespace();
            let (s, e) = parts.next()?.split_once('-')?;
            let perms = parts.next()?;
            let start = u64::from_str_radix(s, 16).ok()?;
            let end = u64::from_str_radix(e, 16).ok()?;
            if addr >= start && addr < end {
                return Some(perms.to_owned());
            }
        }
        None
    };
    assert_eq!(perm_of(page).as_deref(), Some("rw-p"));

    // 1. Read-only live session rejects fullAccess with read_only.
    let ro = t.session();
    let ro_table = Table::parse(format!(
        r#"<CheatTable><LuaScript><![CDATA[
local ok, err = pcall(fullAccess, 0x{page:X}, 64)
assert(not ok and tostring(err):find('read_only'), 'expected read_only, got: ' .. tostring(err))
print('ro-fullaccess-blocked')
]]></LuaScript></CheatTable>"#
    ))
    .unwrap();
    let ro_run = ro_table
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&ro),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(ro_run.output, ["ro-fullaccess-blocked"]);
    assert_eq!(perm_of(page).as_deref(), Some("rw-p"));

    // 2. Writable CodePatch session promotes the unaligned interior span to rwxp.
    let ok_table = Table::parse(format!(
        r#"<CheatTable><LuaScript><![CDATA[
assert(fullAccess(0x{:X}, 32) == true)
print('fullaccess-ok')
]]></LuaScript></CheatTable>"#,
        page + 0x123
    ))
    .unwrap();
    let run = ok_table
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&rw_code),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(run.output, ["fullaccess-ok"]);
    assert_eq!(perm_of(page).as_deref(), Some("rwxp"));

    rw_code.free_memory(page, None).unwrap();
    t.quit();
}

#[test]
fn live_lua_pause_unpause_freezes_decay_and_auto_resumes_on_error() {
    let mut t = Target::start();
    let pid = t.child.id();
    let score = t.fields["score"];
    assert_eq!(t.send("SET score 10000"), "OK");
    assert_eq!(t.send("DECAY"), "OK");

    // 1. Read-only live session rejects pause/unpause with read_only.
    let ro = t.session();
    let ro_table = Table::parse(
        r#"<CheatTable><LuaScript><![CDATA[
local ok1, e1 = pcall(pause)
assert(not ok1 and tostring(e1):find('read_only'), tostring(e1))
local ok2, e2 = pcall(unpause)
assert(not ok2 and tostring(e2):find('read_only'), tostring(e2))
print('ro-pause-blocked')
]]></LuaScript></CheatTable>"#
            .into(),
    )
    .unwrap();
    let ro_run = ro_table
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&ro),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(ro_run.output, ["ro-pause-blocked"]);

    // 2. Writable session: pause freezes DECAY, unpause resumes DECAY.
    let rw = Process::by_pid(pid).unwrap().attach_writable().unwrap();
    let pause_table = Table::parse(format!(
        r#"<CheatTable><LuaScript><![CDATA[
pause()
sleep(20)
local frozen1 = readInteger(0x{score:X})
sleep(60)
local frozen2 = readInteger(0x{score:X})
assert(frozen1 == frozen2, 'SCORE changed while paused: ' .. tostring(frozen1) .. ' vs ' .. tostring(frozen2))
unpause()
sleep(80)
local resumed = readInteger(0x{score:X})
assert(resumed < frozen2, 'SCORE did not resume decaying after unpause: ' .. tostring(resumed) .. ' vs ' .. tostring(frozen2))
print('pause-unpause-ok')
]]></LuaScript></CheatTable>"#
    ))
    .unwrap();
    let run = pause_table
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&rw),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(run.output, ["pause-unpause-ok"]);

    // 3. Lua error while paused MUST automatically unpause the target process!
    let err_table = Table::parse(
        r#"<CheatTable><LuaScript><![CDATA[
pause()
error('boom while paused')
]]></LuaScript></CheatTable>"#
            .into(),
    )
    .unwrap();
    let err = err_table
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&rw),
            ..Default::default()
        })
        .unwrap_err();
    assert!(format!("{err:#}").contains("boom while paused"), "{err:#}");

    // Target must be responsive (not stuck in SIGSTOP)!
    let before = rw.read_bytes(score, 4).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(60));
    let after = rw.read_bytes(score, 4).unwrap();
    assert_ne!(
        before, after,
        "target remained frozen after Lua error teardown!"
    );
    assert_eq!(t.send("STOP_DECAY"), "OK");
    t.quit();
}

#[test]
fn live_lua_process_metadata_open_process_and_previous_opcode() {
    let t = Target::start();
    let pid = t.child.id();
    let bonus_fn = t.fields["bonus_fn"];
    let ro = t.session();
    let insns = ro.disassemble(bonus_fn, 3).unwrap();
    assert!(insns.len() >= 2 && insns[0].valid && insns[1].valid);
    let second_addr = insns[1].address;
    let first_addr = insns[0].address;

    let lua_table = Table::parse(format!(
        r#"<CheatTable><LuaScript><![CDATA[
assert(type(process) == 'string' and #process > 0)
assert(getCEVersion() == 7.5)
local plist = getProcesslist()
assert(plist[{pid}] == process)
local sl = createStringList()
sl.add('stale-entry')
getProcessList(sl)
assert(sl.indexOf('stale-entry') == -1)
local expectedLine = string.format('%08X-%s', {pid}, process)
assert(sl.indexOf(expectedLine) >= 0, 'missing formatted pid line: ' .. expectedLine)
local firstCount = sl.Count
getProcesslist(sl)
assert(sl.Count == firstCount or sl.indexOf('stale-entry') == -1)
assert(sl.indexOf(expectedLine) >= 0)
assert(getProcessIDFromProcessName(process) == {pid})
assert(getProcessIDFromProcessName('cheat-star-fixture') == {pid})
assert(getProcessIDFromProcessName('CHEAT-STAR-FIXTURE.EXE') == {pid})
assert(getProcessIDFromProcessName('definitely-not-running-99999') == nil)

-- Safe scoped openProcess: authorized target matches -> true; anything else -> false
assert(openProcess({pid}) == true)
assert(OpenProcess(process) == true)
assert(openProcess('cheat-star-fixture.exe') == true)
assert(openProcess({pid} + 999999) == false)
assert(openProcess('init') == false)

-- getPreviousOpcode on live code
assert(getPreviousOpcode(0x{second_addr:X}) == 0x{first_addr:X})
print('live-meta-ok')
]]></LuaScript></CheatTable>"#
    ))
    .unwrap();
    let run = lua_table
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&ro),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(run.output, ["live-meta-ok"]);
    t.quit();
}

#[test]
fn live_lua_debug_breakpoints_capture_hits_and_auto_detach_on_error() {
    let mut t = Target::start();
    let pid = t.child.id();
    let score = t.fields["score"];
    assert_eq!(t.send("SET score 50000"), "OK");
    assert_eq!(t.send("DECAY"), "OK");

    let ro = Process::by_pid(pid).unwrap().attach().unwrap();

    // 1. Set hardware write watchpoint, capture hits from DECAY, verify registers incl. CS, remove cleanly.
    let bp_table = Table::parse(format!(
        r#"<CheatTable><LuaScript><![CDATA[
assert(#debug_getBreakpointList() == 0)
assert(debug_setBreakpoint(0x{score:X}, 4, bptWrite, bpmDebugRegister) == true)
local list = debug_getBreakpointList()
assert(#list == 1 and list[1] == 0x{score:X})

-- Setting a second concurrent breakpoint returns a clean Busy error.
local ok2, err2 = pcall(debug_setBreakpoint, 0x{score:X}, 4, bptWrite)
assert(not ok2 and tostring(err2):lower():find('active'), 'expected busy error, got: ' .. tostring(err2))

sleep(80)
local snap = debug_getBreakpointHits(0x{score:X})
assert(snap.active == true, 'watcher should be active')
assert(snap.total_hits >= 1 and #snap.hits >= 1, 'expected hits from DECAY, got ' .. tostring(snap.total_hits))
local hit = snap.hits[1]
assert(hit.count >= 1 and hit.rip > 0 and hit.instruction_address > 0)
assert(type(hit.instruction) == 'string' and #hit.instruction > 0)
assert(type(hit.registers) == 'table')
assert(hit.registers.RIP == hit.rip)
assert(hit.registers.CS == 0x33 or hit.registers.CS == 0x23, 'unexpected CS: ' .. tostring(hit.registers.CS))
assert(type(hit.registers.RAX) == 'number' and type(hit.registers.RSP) == 'number')

assert(debug_removeBreakpoint(0x{score:X}) == true)
assert(#debug_getBreakpointList() == 0)
assert(debug_removeBreakpoint(0x{score:X}) == false)
print('bp-ok')
]]></LuaScript></CheatTable>"#
    ))
    .unwrap();
    let run = bp_table
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&ro),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(run.output, ["bp-ok"]);

    // 2. Lua error while watchpoint is active MUST automatically stop & detach ptrace!
    let err_table = Table::parse(format!(
        r#"<CheatTable><LuaScript><![CDATA[
assert(debug_setBreakpoint(0x{score:X}, 4, bptWrite) == true)
sleep(20)
error('boom while watching')
]]></LuaScript></CheatTable>"#
    ))
    .unwrap();
    let err = err_table
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&ro),
            ..Default::default()
        })
        .unwrap_err();
    assert!(
        format!("{err:#}").contains("boom while watching"),
        "{err:#}"
    );

    // Immediately starting a fresh native watch_access proves ptrace detached cleanly (no EBUSY/EPERM)!
    let mut fresh = ro
        .watch_access(score, cheat_star::scan::WatchAccess::Write, 4)
        .expect("previous Lua watchpoint did not detach on error");
    std::thread::sleep(std::time::Duration::from_millis(40));
    assert!(fresh.hits().total_hits >= 1);
    fresh.stop().unwrap();

    assert_eq!(t.send("STOP_DECAY"), "OK");
    t.quit();
}

#[test]
fn live_lua_pause_auto_resumes_on_timeout_normal_exit_and_works_with_patch_code() {
    let mut t = Target::start();
    let pid = t.child.id();
    let score = t.fields["score"];
    let bonus_fn = t.fields["bonus_fn"];
    assert_eq!(t.send("SET score 100000"), "OK");
    assert_eq!(t.send("DECAY"), "OK");

    let rw_code = Process::by_pid(pid)
        .unwrap()
        .attach_writable_with_policy(cheat_star::scan::WritePolicy::CodePatch)
        .unwrap();

    // 1. Normal exit after pause() WITHOUT unpause() MUST auto-resume the target!
    let normal_table = Table::parse(
        r#"<CheatTable><LuaScript><![CDATA[
pause()
print('left-paused')
]]></LuaScript></CheatTable>"#
            .into(),
    )
    .unwrap();
    let run = normal_table
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&rw_code),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(run.output, ["left-paused"]);
    let b1 = rw_code.read_bytes(score, 4).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(60));
    let b2 = rw_code.read_bytes(score, 4).unwrap();
    assert_ne!(b1, b2, "target stayed frozen after normal Lua exit!");

    // 2. Real wall-clock timeout while paused MUST auto-resume the target!
    let timeout_table = Table::parse(
        r#"<CheatTable><LuaScript><![CDATA[
pause()
sleep(2000)
]]></LuaScript></CheatTable>"#
            .into(),
    )
    .unwrap();
    let err = timeout_table
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&rw_code),
            timeout: Some(std::time::Duration::from_millis(80)),
            ..Default::default()
        })
        .unwrap_err();
    assert!(
        format!("{err:#}").contains("wall time limit"),
        "expected wall time timeout, got: {err:#}"
    );
    let b3 = rw_code.read_bytes(score, 4).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(60));
    let b4 = rw_code.read_bytes(score, 4).unwrap();
    assert_ne!(b3, b4, "target stayed frozen after wall-clock timeout!");

    // 3. pause() + patchCode() + unpause() interaction cleanly patches and resumes target!
    let orig = rw_code.read_bytes(bonus_fn, 6).unwrap();
    let orig_hex: String = orig
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ");
    let repl_hex = "B8 E7 03 00 00 C3"; // mov eax, 999; ret
    let combo_table = Table::parse(format!(
        r#"<CheatTable><LuaScript><![CDATA[
pause()
assert(patchCode(0x{bonus_fn:X}, '{orig_hex}', '{repl_hex}') == true)
unpause()
print('pause-patch-unpause-ok')
]]></LuaScript></CheatTable>"#
    ))
    .unwrap();
    let combo_run = combo_table
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&rw_code),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(combo_run.output, ["pause-patch-unpause-ok"]);
    assert_eq!(t.send("CALL_BONUS 41"), "999");

    // Restore original bytes cleanly.
    let restore = Table::parse(format!(
        r#"<CheatTable><LuaScript><![CDATA[
assert(patchCode(0x{bonus_fn:X}, '{repl_hex}', '{orig_hex}') == true)
]]></LuaScript></CheatTable>"#
    ))
    .unwrap();
    restore
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&rw_code),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(t.send("CALL_BONUS 41"), "42");
    assert_eq!(t.send("STOP_DECAY"), "OK");
    t.quit();
}

#[test]
fn live_lua_debug_breakpoint_auto_detaches_on_wall_clock_timeout() {
    let mut t = Target::start();
    let pid = t.child.id();
    let score = t.fields["score"];
    assert_eq!(t.send("SET score 50000"), "OK");
    assert_eq!(t.send("DECAY"), "OK");

    let ro = Process::by_pid(pid).unwrap().attach().unwrap();
    let timeout_table = Table::parse(format!(
        r#"<CheatTable><LuaScript><![CDATA[
assert(debug_setBreakpoint(0x{score:X}, 4, bptWrite, bpmDebugRegister) == true)
sleep(2000)
]]></LuaScript></CheatTable>"#
    ))
    .unwrap();
    let err = timeout_table
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&ro),
            timeout: Some(std::time::Duration::from_millis(80)),
            ..Default::default()
        })
        .unwrap_err();
    assert!(
        format!("{err:#}").contains("wall time limit"),
        "expected wall time timeout, got: {err:#}"
    );

    // Fresh native watch_access succeeds immediately, proving ptrace detached on timeout!
    let mut fresh = ro
        .watch_access(score, cheat_star::scan::WatchAccess::Write, 4)
        .expect("Lua watchpoint did not detach on wall-clock timeout");
    std::thread::sleep(std::time::Duration::from_millis(40));
    assert!(fresh.hits().total_hits >= 1);
    fresh.stop().unwrap();

    assert_eq!(t.send("STOP_DECAY"), "OK");
    t.quit();
}

#[test]
fn live_multislot_watch_access_and_lua_breakpoints() {
    use cheat_star::scan::{WatchAccess, WatchSpec};

    let mut t = Target::start();
    let pid = t.child.id();
    let score = t.fields["score"];
    let reserve = t.fields["reserve"];
    let u32_field = t.fields["u32"];
    let f32_field = t.fields["f32"];
    let bonus_fn = t.fields["bonus_fn"];
    assert_eq!(t.send("SET score 90000"), "OK");
    assert_eq!(t.send("SET reserve 80000"), "OK");
    assert_eq!(t.send("DECAY"), "OK");

    let ro = Process::by_pid(pid).unwrap().attach().unwrap();

    // (a) Session::watch_access_multi on BOTH SCORE (slot 0) and RESERVE (slot 1) simultaneously.
    assert!(ro.watch_access_multi(&[]).is_err());
    let mut watcher = ro
        .watch_access_multi(&[
            WatchSpec {
                address: score,
                kind: WatchAccess::Write,
                size: 4,
            },
            WatchSpec {
                address: reserve,
                kind: WatchAccess::Write,
                size: 4,
            },
        ])
        .expect("start 2-slot watch_access_multi");

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    let report = loop {
        let r = watcher.hits();
        let has_slot0 = r.hits.iter().any(|h| h.slot == 0 && h.count >= 1);
        let has_slot1 = r.hits.iter().any(|h| h.slot == 1 && h.count >= 1);
        if (has_slot0 && has_slot1) || std::time::Instant::now() >= deadline {
            break r;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };

    assert!(report.active, "multi-slot watcher should be active");
    assert!(
        report.error.is_none(),
        "unexpected error: {:?}",
        report.error
    );
    assert_eq!(report.address, score);
    assert_eq!(report.specs.len(), 2);
    assert_eq!(report.specs[0].address, score);
    assert_eq!(report.specs[1].address, reserve);
    let slot0_hits: Vec<_> = report.hits.iter().filter(|h| h.slot == 0).collect();
    let slot1_hits: Vec<_> = report.hits.iter().filter(|h| h.slot == 1).collect();
    assert!(
        !slot0_hits.is_empty(),
        "expected DR0 hits on SCORE: {:?}",
        report.hits
    );
    assert!(
        !slot1_hits.is_empty(),
        "expected DR1 hits on RESERVE: {:?}",
        report.hits
    );
    for h in slot0_hits.iter().chain(slot1_hits.iter()) {
        assert!(
            !h.instruction.is_empty(),
            "expected decoded instruction: {h:?}"
        );
    }

    watcher.stop().expect("clean multi-slot watcher stop");
    assert!(!watcher.hits().active);

    // (b) Lua debug_setBreakpoint on 2 simultaneous addresses (SCORE & RESERVE),
    //     4-slot max enforcement, per-address filtering, selective removal, and clean teardown.
    let lua_table = Table::parse(format!(
        r#"<CheatTable><LuaScript><![CDATA[
assert(#debug_getBreakpointList() == 0)
assert(debug_setBreakpoint(0x{score:X}, 4, bptWrite, bpmDebugRegister) == true)
assert(debug_setBreakpoint(0x{reserve:X}, 4, bptWrite, bpmDebugRegister) == true)

local list = debug_getBreakpointList()
assert(#list == 2 and list[1] == 0x{score:X} and list[2] == 0x{reserve:X}, 'unexpected list len: ' .. tostring(#list))

-- Duplicate address is rejected cleanly.
local okDup, errDup = pcall(debug_setBreakpoint, 0x{score:X}, 4, bptWrite)
assert(not okDup and tostring(errDup):lower():find('active'), 'expected duplicate error: ' .. tostring(errDup))

sleep(80)
local allSnap = debug_getBreakpointHits()
assert(allSnap.active == true)
assert(#allSnap.specs == 2)
local seen0, seen1 = false, false
for _, h in ipairs(allSnap.hits) do
  if h.slot == 0 then seen0 = true end
  if h.slot == 1 then seen1 = true end
end
assert(seen0 and seen1, 'expected hits on both slot 0 and slot 1')

local scoreSnap = debug_getBreakpointHits(0x{score:X})
assert(scoreSnap.active == true and scoreSnap.address == 0x{score:X} and scoreSnap.total_hits >= 1)
for _, h in ipairs(scoreSnap.hits) do
  assert(h.slot == 0, 'score filter returned non-slot-0 hit: ' .. tostring(h.slot))
end

local reserveSnap = debug_getBreakpointHits(0x{reserve:X})
assert(reserveSnap.active == true and reserveSnap.address == 0x{reserve:X} and reserveSnap.total_hits >= 1)
local reserveBeforeRemove = reserveSnap.total_hits
for _, h in ipairs(reserveSnap.hits) do
  assert(h.slot == 1, 'reserve filter returned non-slot-1 hit: ' .. tostring(h.slot))
end

-- Removing SCORE keeps RESERVE active and preserves its accumulated hits.
assert(debug_removeBreakpoint(0x{score:X}) == true)
local listAfter = debug_getBreakpointList()
assert(#listAfter == 1 and listAfter[1] == 0x{reserve:X})
local removedScoreSnap = debug_getBreakpointHits(0x{score:X})
assert(removedScoreSnap.active == false and removedScoreSnap.total_hits == 0)

sleep(60)
local reserveAfter = debug_getBreakpointHits(0x{reserve:X})
assert(reserveAfter.active == true and reserveAfter.total_hits > reserveBeforeRemove,
  'RESERVE should remain active and accumulate hits: ' .. tostring(reserveAfter.total_hits) .. ' vs ' .. tostring(reserveBeforeRemove))

-- Arm up to 4 slots total, then verify 5th slot is rejected cleanly.
assert(debug_setBreakpoint(0x{score:X}, 4, bptWrite) == true)
assert(debug_setBreakpoint(0x{u32_field:X}, 4, bptWrite) == true)
assert(debug_setBreakpoint(0x{bonus_fn:X}, 1, bptExecute) == true)
assert(#debug_getBreakpointList() == 4)
local ok5, err5 = pcall(debug_setBreakpoint, 0x{f32_field:X}, 4, bptWrite)
assert(not ok5 and tostring(err5):lower():find('4'), 'expected 4-slot limit error: ' .. tostring(err5))

-- Remove all remaining breakpoints cleanly.
assert(debug_removeBreakpoint(0x{reserve:X}) == true)
assert(debug_removeBreakpoint(0x{score:X}) == true)
assert(debug_removeBreakpoint(0x{u32_field:X}) == true)
assert(debug_removeBreakpoint(0x{bonus_fn:X}) == true)
assert(#debug_getBreakpointList() == 0)
print('multislot-lua-ok')
]]></LuaScript></CheatTable>"#
    ))
    .unwrap();

    let run = lua_table
        .run_lua_with_options(cheat_star::lua::Session {
            live: Some(&ro),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(run.output, ["multislot-lua-ok"]);

    // Verify target is completely healthy and ptrace detached cleanly.
    assert_eq!(t.send("STOP_DECAY"), "OK");
    assert_eq!(t.send("CALL_BONUS 41"), "42");
    t.quit();
}

#[test]
fn scripts_reusing_a_cave_name_free_only_their_own() {
    use cheat_star::{compat::run_aa_record_session, scan::WritePolicy::CodePatch};

    let t = Target::start();
    let pid = t.child.id();
    let session = Process::by_pid(pid)
        .unwrap()
        .attach_writable_with_policy(CodePatch)
        .unwrap();
    let mut syms = BTreeMap::new();
    let script = "[ENABLE]\nglobalalloc(pool, 64)\nalloc(newmem, 4096)\nnewmem:\n  nop\n\
                  [DISABLE]\ndealloc(newmem)\n";
    let wildcard = script.replace("dealloc(newmem)", "dealloc(*)");
    // Identical texts: only the record tells the first two apart.
    let mut run = |key, script: &str, enable| {
        run_aa_record_session(&session, key, script, enable, CodePatch, &mut syms).unwrap()
    };
    let mut caves = Vec::new();
    let mut pools = Vec::new();
    for (key, text) in [(1, script), (2, script), (3, &wildcard)] {
        let result = run(key, text, true);
        caves.push(result.allocations["newmem"].0);
        pools.push(result.allocations["pool"].0);
    }
    assert!(
        pools.iter().all(|&pool| pool == pools[0]),
        "globalalloc is shared"
    );
    let mapped = || -> Vec<bool> { caves.iter().map(|&a| maps_contains_addr(pid, a)).collect() };
    assert_eq!(mapped(), [true, true, true]);

    assert_eq!(run(1, script, false).deallocated, ["newmem"]);
    assert_eq!(mapped(), [false, true, true]);
    assert_eq!(run(3, &wildcard, false).deallocated, ["newmem"]);
    assert_eq!(mapped(), [false, true, false]);
    // Turning a script off again must not reach for someone else's cave.
    assert!(run(1, script, false).deallocated.is_empty());
    assert_eq!(mapped(), [false, true, false]);
    assert_eq!(run(2, script, false).deallocated, ["newmem"]);
    assert_eq!(mapped(), [false, false, false]);
    assert!(
        maps_contains_addr(pid, pools[0]),
        "no script owns a globalalloc"
    );
    t.quit();
}

#[test]
fn script_cave_values_are_writable_and_freezable_under_default_policy() {
    use cheat_star::{
        Table,
        compat::run_aa_record_session,
        scan::{Freezer, WritePolicy},
    };
    use std::sync::Arc;

    let t = Target::start();
    let pid = t.child.id();
    // Default WritePolicy::PrivateData (the exact policy used by GUI & JSONL).
    let session = Arc::new(Process::by_pid(pid).unwrap().attach_writable().unwrap());
    assert_eq!(session.write_policy(), WritePolicy::PrivateData);

    let mut syms = BTreeMap::new();
    let script = "[ENABLE]\nalloc(mycave, 64)\nregistersymbol(mycave)\nmycave:\n  dd #10\n\
                  [DISABLE]\nunregistersymbol(mycave)\ndealloc(mycave)\n";
    run_aa_record_session(&session, 1, script, true, WritePolicy::CodePatch, &mut syms).unwrap();
    let cave_addr = *syms.get("mycave").expect("mycave symbol registered");

    let table = Table::parse(
        r#"<CheatTable><CheatEntries>
        <CheatEntry><ID>1</ID><Description>"CaveVal"</Description><VariableType>4 Bytes</VariableType><Address>mycave</Address></CheatEntry>
        </CheatEntries></CheatTable>"#
            .into(),
    )
    .unwrap();
    let plan = table.watch(0).unwrap();

    // Reading, writing, and freezing a value inside a session-owned script cave all work!
    assert_eq!(
        session.observe(&[&plan], &syms).unwrap()[0]
            .as_ref()
            .unwrap()
            .value,
        "10"
    );
    session.write_watch(&plan, &syms, "4242").unwrap();
    assert_eq!(
        session.observe(&[&plan], &syms).unwrap()[0]
            .as_ref()
            .unwrap()
            .value,
        "4242"
    );
    let freezer = Freezer::new(Arc::clone(&session), Freezer::DEFAULT_INTERVAL).unwrap();
    freezer.set_symbols(syms.clone());
    freezer.set(1, plan.clone(), "9001".into()).unwrap();
    assert_eq!(
        session.observe(&[&plan], &syms).unwrap()[0]
            .as_ref()
            .unwrap()
            .value,
        "9001"
    );
    freezer.stop();

    // Clean up cave and verify deallocated cave is no longer writable.
    run_aa_record_session(
        &session,
        1,
        script,
        false,
        WritePolicy::CodePatch,
        &mut syms,
    )
    .unwrap();
    assert!(session.write_bytes(cave_addr, &[1, 2, 3, 4]).is_err());
    t.quit();
}
