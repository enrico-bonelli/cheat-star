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
        let mut child = Command::new(env!("CARGO_BIN_EXE_cheat-star-fixture"))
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
    // The current Linux viewer deliberately restricts reads to rw-p.
    assert_eq!(s.memory_page(readonly).unwrap().byte(readonly), None);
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
