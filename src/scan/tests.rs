use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
    sync::atomic::AtomicI32,
};

fn process() -> Process {
    Process {
        pid: 1,
        name: String::new(),
        started: 0,
        image: (0, 0),
    }
}
fn run(f: &File, old: Option<&Snapshot>, filter: Filter) -> Result<Snapshot> {
    let len = f.metadata()?.len();
    let ranges = regions(&format!("0-{len:x} rw-p 0 00:00 0"));
    search(f, process(), &ranges, old, filter, &Progress::default(), 64)
}
fn exact(k: Kind, s: &str) -> Filter {
    Filter::exact(k, s).unwrap()
}
#[test]
fn only_scans_private_writable_data() {
    let maps = "1000-2000 rw-p 0 00:00 0 [heap]\n2000-3000 r--p 0 00:00 0\n3000-4000 rw-s 0 00:00 0\n4000-5000 rw-p 0 00:00 10 /dev/example\n5000-6000 rwxp 0 00:00 0";
    assert_eq!(regions(maps), vec![0x1000..0x2000]);
}

#[test]
fn aligned_hits_at_block_edges_and_cancel() {
    let f = tempfile::tempfile().unwrap();
    let wanted = -12345678_i32;
    let len = BLOCK as u64 + 64;
    f.set_len(len).unwrap();
    let ranges = regions(&format!("0-{len:x} rw-p 0 00:00 0"));
    for addr in [5, BLOCK as u64 - 4, BLOCK as u64] {
        f.write_all_at(&wanted.to_le_bytes(), addr).unwrap();
    }

    let progress = Progress::default();
    let out = search(
        &f,
        process(),
        &ranges,
        None,
        exact(Kind::I32, &wanted.to_string()),
        &progress,
        1,
    )
    .unwrap();
    assert_eq!(
        out.hits.iter().map(|h| h.address).collect::<Vec<_>>(),
        [BLOCK as u64 - 4, BLOCK as u64]
    );
    assert_eq!(progress.fraction(), 1.);
    progress.cancel();
    assert!(
        search(
            &f,
            process(),
            &ranges,
            Some(&out),
            Filter::Unchanged,
            &progress,
            1
        )
        .is_err()
    );
}

#[test]
fn next_compares_with_last_snapshot_and_drops_unmapped_hits() {
    let f = tempfile::tempfile().unwrap();
    f.set_len(16).unwrap();
    let old = run(&f, None, exact(Kind::I32, "0")).unwrap();
    for (i, n) in [-3_i32, 0, 1, 7].iter().enumerate() {
        f.write_all_at(&n.to_le_bytes(), i as u64 * 4).unwrap();
    }
    f.set_len(12).unwrap();
    for (filter, expected) in [
        (Filter::Changed, vec!["-3", "1"]),
        (Filter::Unchanged, vec!["0"]),
        (Filter::Increased, vec!["1"]),
        (Filter::Decreased, vec!["-3"]),
        (exact(Kind::I32, "-3"), vec!["-3"]),
    ] {
        let out = run(&f, Some(&old), filter).unwrap();
        assert_eq!(out.lost, 1);
        assert_eq!(
            (0..out.count())
                .map(|i| out.display(i).1)
                .collect::<Vec<_>>(),
            expected
        );
        assert!((0..out.count()).all(|i| out.display(i).0 == "0"));
    }
}

#[test]
fn scan_child_game() {
    if std::env::var_os("CHEAT_STAR_TEST_CHILD").is_some() {
        let score = Box::new(AtomicI32::new(713_942_875));
        println!("\nscore {}", score.as_ptr() as usize);
        for line in std::io::stdin().lock().lines() {
            if line.unwrap() == "update" {
                score.store(714_000_000, Relaxed);
                println!("updated");
            }
        }
        return;
    }
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "scan::tests::scan_child_game", "--nocapture"])
        .env("CHEAT_STAR_TEST_CHILD", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let addr = lines
        .by_ref()
        .map(Result::unwrap)
        .find_map(|s| s.strip_prefix("score ").and_then(|v| v.parse::<u64>().ok()))
        .unwrap();
    let game = Process::list()
        .unwrap()
        .into_iter()
        .find(|p| p.pid == child.id())
        .unwrap();
    let session = game.attach().unwrap();
    let before = session
        .run(None, exact(Kind::I32, "713942875"), &Progress::default())
        .unwrap();
    assert!(before.hits().iter().any(|h| h.address == addr));
    let fixed = session
        .run(
            None,
            exact(Kind::Fixed32x100000, "7139.42875"),
            &Progress::default(),
        )
        .unwrap();
    let row = fixed.hits().iter().position(|h| h.address == addr).unwrap();
    let mut table = crate::Table::empty();
    table
        .append(vec![fixed.record(row, "Score".into()).unwrap()])
        .unwrap();
    let xml = table.to_xml().unwrap();
    assert!(xml.contains("<VariableType>Fixed point 32 (x100000)</VariableType>"));
    let reopened = crate::Table::parse(xml).unwrap();
    let plan = reopened.watch(0).unwrap();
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
    let valid = crate::Address::parse(&format!("{addr:X}"), Kind::I32, 1).unwrap();
    let invalid = crate::Address::parse("1", Kind::I32, 1).unwrap();
    assert_eq!(
        session.sample(&[invalid, valid]).unwrap(),
        [None, Some("713942875".into())]
    );
    let unknown = session
        .run(None, Filter::Unknown(Kind::I32), &Progress::default())
        .unwrap();
    writeln!(child.stdin.as_mut().unwrap(), "update").unwrap();
    assert_eq!(lines.next().unwrap().unwrap(), "updated");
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
    let index = after.hits().iter().position(|h| h.address == addr).unwrap();
    assert_eq!(
        after.display(index),
        ("713942875".into(), "714000000".into())
    );
    let updated = session
        .run(Some(&unknown), Filter::Increased, &Progress::default())
        .unwrap();
    assert!(updated.hits().iter().any(|h| h.address == addr));
    assert!(updated.count() > 0);
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());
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
fn all_numeric_widths_exact_unknown_and_increased() {
    for (kind, low, high) in [
        (Kind::I8, "-128", "127"),
        (Kind::U8, "1", "255"),
        (Kind::I16, "-32768", "32767"),
        (Kind::U16, "23", "65535"),
        (Kind::I32, "-14", "12"),
        (Kind::U32, "300", "4294967295"),
        (Kind::I64, "-9223372036854775808", "1"),
        (Kind::U64, "32767", "18446744073709551615"),
        (Kind::F32, "-1.25", "0.125"),
        (Kind::F64, "-1234.125", "987.5"),
        (
            Kind::Fixed64x100000,
            "-92233720368547.75808",
            "92233720368547.75807",
        ),
        (Kind::Fixed32x100000, "-21474.83648", "21474.83647"),
        (Kind::Fixed32x1000, "-2147483.648", "2147483.647"),
    ] {
        let f = tempfile::tempfile().unwrap();
        f.set_len(8192).unwrap();
        let write = |s| {
            let Filter::Exact(e) = exact(kind, s) else {
                unreachable!()
            };
            f.write_all_at(&e.data, 4096).unwrap();
        };
        write(low);
        let old = run(&f, None, exact(kind, low)).unwrap();
        assert_eq!(old.count(), 1);
        assert_eq!(old.display(0).1, low);
        let baseline = run(&f, None, Filter::Unknown(kind)).unwrap();
        assert_eq!(baseline.count(), 8192 / kind.width());
        write(high);
        for snapshot in [&old, &baseline] {
            let new = run(&f, Some(snapshot), Filter::Increased).unwrap();
            assert_eq!(new.count(), 1);
            assert_eq!(new.hits()[0].address, 4096);
            assert_eq!(new.display(0), (low.into(), high.into()));
            write(low);
            let back = run(&f, Some(&new), Filter::Decreased).unwrap();
            assert_eq!(back.display(0), (high.into(), low.into()));
            write(high);
        }
    }
}

#[test]
fn text_can_cross_blocks_and_pages_even_at_odd_addresses() {
    for kind in [Kind::Utf8, Kind::Utf16] {
        let f = tempfile::tempfile().unwrap();
        f.set_len(BLOCK as u64 + 64).unwrap();
        let addr = BLOCK as u64 - 3;
        let before = " città 🦀 ";
        let after = " Città 🦀 ";
        let write = |s| {
            let Filter::Exact(e) = exact(kind, s) else {
                unreachable!()
            };
            f.write_all_at(&e.data, addr).unwrap();
        };
        write(before);
        let old = run(&f, None, exact(kind, before)).unwrap();
        assert_eq!(old.count(), 1);
        assert_eq!(old.hits()[0].address, addr);
        assert_eq!(run(&f, None, exact(kind, after)).unwrap().count(), 0);
        assert!(run(&f, Some(&old), exact(kind, "city")).is_err());
        assert!(run(&f, Some(&old), Filter::Increased).is_err());
        assert!(run(&f, None, Filter::Unknown(kind)).is_err());
        write(after);
        for filter in [Filter::Changed, exact(kind, after)] {
            let new = run(&f, Some(&old), filter).unwrap();
            assert_eq!(new.display(0), (before.into(), after.into()));
            assert_eq!(run(&f, Some(&new), Filter::Unchanged).unwrap().count(), 1);
        }
    }
}

#[test]
fn text_can_overlap_but_cannot_span_unrelated_maps() {
    let f = tempfile::tempfile().unwrap();
    f.write_all_at(b"aaaaaaaa", 0).unwrap();
    assert_eq!(run(&f, None, exact(Kind::Utf8, "aaa")).unwrap().count(), 6);
    let out = search(
        &f,
        process(),
        &[0..4, 4..8],
        None,
        exact(Kind::Utf8, "aaa"),
        &Progress::default(),
        1,
    )
    .unwrap();
    assert_eq!(out.count(), 4);
}

#[test]
fn large_unknown_filters_keep_only_surviving_slots() {
    let f = tempfile::tempfile().unwrap();
    let len = 2 * 1024 * 1024;
    f.set_len(len).unwrap();
    let ranges = regions("0-200000 rw-p 0 00:00 0");
    assert!(
        search(
            &f,
            process(),
            &ranges,
            None,
            Filter::Unknown(Kind::U8),
            &Progress::default(),
            1
        )
        .is_err()
    );
    let initial = run(&f, None, Filter::Unknown(Kind::U8)).unwrap();
    assert_eq!(initial.count(), len as usize);
    assert!(initial.hits().is_empty());
    f.write_all_at(&[7], 51).unwrap();
    let unchanged = run(&f, Some(&initial), Filter::Unchanged).unwrap();
    assert_eq!(unchanged.count(), initial.count() - 1);
    f.write_all_at(&[8, 9], 51).unwrap();
    let changed = run(&f, Some(&unchanged), Filter::Changed).unwrap();
    assert_eq!(changed.count(), 1);
    assert_eq!(changed.hits()[0].address, 52);
    assert_eq!(changed.display(0), ("0".into(), "9".into()));
}

#[test]
fn invalid_inputs_are_rejected() {
    for (kind, text) in [
        (Kind::U8, "-1"),
        (Kind::I8, "128"),
        (Kind::F32, "NaN"),
        (Kind::F64, "1e400"),
        (Kind::Utf8, ""),
    ] {
        assert!(Filter::exact(kind, text).is_err());
    }
    assert!(Filter::exact(Kind::Utf16, &"x".repeat(2049)).is_err());
}

#[test]
fn common_exact_values_refine_without_restoring_original_nonmatches() {
    let f = tempfile::tempfile().unwrap();
    let len = 1024 * 1024;
    f.set_len(len).unwrap();
    f.write_all_at(&[9], 246).unwrap();
    let first = run(&f, None, exact(Kind::U8, "0")).unwrap();
    assert_eq!(first.count(), len as usize - 1);
    assert!(first.hits().is_empty());
    f.write_all_at(&[1, 1], 245).unwrap();
    let changed = run(&f, Some(&first), Filter::Changed).unwrap();
    assert_eq!(changed.count(), 1);
    assert_eq!(changed.hits()[0].address, 245);
}

#[test]
fn unknown_to_exact_across_batches_and_unmapped_pages() {
    let f = tempfile::tempfile().unwrap();
    let len = BLOCK * 3;
    f.set_len(len as u64).unwrap();
    let old = run(&f, None, Filter::Unknown(Kind::I32)).unwrap();
    let addresses = [0, BLOCK - 4, BLOCK, BLOCK + 4096, 2 * BLOCK, len - 4];
    for addr in addresses {
        f.write_all_at(&12345_i32.to_le_bytes(), addr as u64)
            .unwrap();
    }
    let ranges = [0..BLOCK as u64, (BLOCK + 4096) as u64..len as u64];
    let new = search(
        &f,
        process(),
        &ranges,
        Some(&old),
        exact(Kind::I32, "12345"),
        &Progress::default(),
        64,
    )
    .unwrap();
    assert_eq!(new.lost, 4096 / 4);
    assert_eq!(
        new.hits()
            .iter()
            .map(|h| h.address as usize)
            .collect::<Vec<_>>(),
        [0, BLOCK - 4, BLOCK + 4096, 2 * BLOCK, len - 4]
    );
}

#[test]
fn fixed_input_preserves_low_bits_and_rejects_rounding() {
    for (kind, input, raw, expected) in [
        (
            Kind::Fixed64x100000,
            "90071992547.40993",
            9_007_199_254_740_993_i64,
            "90071992547.40993",
        ),
        (
            Kind::Fixed64x100000,
            "-92233720368547.75808",
            i64::MIN,
            "-92233720368547.75808",
        ),
        (Kind::Fixed32x100000, "-.00001", -1, "-0.00001"),
        (Kind::Fixed32x1000, " +001.050 ", 1050, "1.05"),
        (Kind::Fixed32x1000, "-0.000", 0, "0"),
    ] {
        let Filter::Exact(encoded) = exact(kind, input) else {
            unreachable!()
        };
        assert_eq!(encoded.data, raw.to_le_bytes()[..kind.width()]);
        assert_eq!(kind.format(&encoded.data), expected);
    }
    for (kind, input) in [
        (Kind::Fixed64x100000, "92233720368547.75808"),
        (Kind::Fixed64x100000, "-92233720368547.75809"),
        (Kind::Fixed32x100000, "21474.83648"),
        (Kind::Fixed32x100000, "-21474.83649"),
        (Kind::Fixed32x1000, "2147483.648"),
        (Kind::Fixed32x1000, "-2147483.649"),
        (Kind::Fixed32x1000, "0.0001"),
        (Kind::Fixed64x100000, "1.100000"),
    ] {
        assert!(Filter::exact(kind, input).is_err(), "{input}");
    }
    for input in [
        "", "+", "-.", ".", "1,23", "1.0.2", "1e2", "1 2", "NaN", "--1", "½",
    ] {
        assert!(
            Filter::exact(Kind::Fixed64x100000, input).is_err(),
            "{input}"
        );
    }
}

fn every_byte(f: &File, ranges: &[Range<u64>], filter: Filter) -> Snapshot {
    search(
        f,
        process(),
        ranges,
        None,
        filter,
        &Progress::default(),
        ScanOptions {
            limit_mib: 8,
            unaligned: true,
        },
    )
    .unwrap()
}

#[test]
fn between_is_inclusive_and_preserves_numeric_precision() {
    for (kind, low, high) in [
        (Kind::I8, "-128", "-1"),
        (Kind::U8, "1", "255"),
        (Kind::I16, "-32768", "0"),
        (Kind::U16, "0", "65535"),
        (Kind::I32, "-45", "31"),
        (Kind::U32, "9", "4294967295"),
        (Kind::I64, "-9223372036854775808", "-9223372036854775807"),
        (Kind::U64, "18446744073709551614", "18446744073709551615"),
        (Kind::F32, "-3.5", "3.75"),
        (Kind::F64, "-1.125", "0.125"),
        (
            Kind::Fixed64x100000,
            "92233720368547.75806",
            "92233720368547.75807",
        ),
        (Kind::Fixed32x100000, "-1.00001", "-1"),
        (Kind::Fixed32x1000, "-0.123", "0.456"),
    ] {
        let f = tempfile::tempfile().unwrap();
        for (i, s) in [low, high, high, low].iter().enumerate() {
            let Filter::Exact(e) = exact(kind, s) else {
                unreachable!()
            };
            f.write_all_at(&e.data, (i * kind.width()) as u64).unwrap();
        }
        let first = run(&f, None, Filter::between(kind, low, high).unwrap()).unwrap();
        assert_eq!(first.count(), 4);
        let second = run(&f, Some(&first), Filter::between(kind, high, high).unwrap()).unwrap();
        assert_eq!(second.count(), 2);
        assert_eq!(second.hits()[0].address, kind.width() as u64);
        assert!(Filter::between(kind, high, low).is_err());
    }
}

#[test]
fn between_rejects_bad_bounds_wrong_types_and_nan_samples() {
    for (kind, lo, hi) in [
        (Kind::Utf8, "a", "b"),
        (Kind::U8, "-1", "1"),
        (Kind::I32, "", "3"),
        (Kind::F64, "NaN", "1"),
        (Kind::F32, "0", "inf"),
        (Kind::Fixed32x1000, "0", "1.0001"),
    ] {
        assert!(Filter::between(kind, lo, hi).is_err());
    }
    let f = tempfile::tempfile().unwrap();
    for (i, v) in [f32::NAN, -0.0, 0.0, f32::INFINITY].into_iter().enumerate() {
        f.write_all_at(&v.to_le_bytes(), i as u64 * 4).unwrap();
    }
    let first = run(&f, None, Filter::between(Kind::F32, "0", "0").unwrap()).unwrap();
    assert_eq!(first.count(), 2);
    assert!(
        run(
            &f,
            Some(&first),
            Filter::between(Kind::I32, "0", "4").unwrap()
        )
        .is_err()
    );
}

#[test]
fn overlapping_windows_include_page_and_block_edges_but_not_mapping_edges() {
    let f = tempfile::tempfile().unwrap();
    let len = BLOCK * 2 + 32;
    f.set_len(len as u64).unwrap();
    let positions = [3, 4094, BLOCK - 1, BLOCK + 1 + 4096, 2 * BLOCK - 3, len - 4];
    let needle = 0x12345678_i32;
    for &at in &positions {
        f.write_all_at(&needle.to_le_bytes(), at as u64).unwrap();
    }
    let ranges = regions(&format!("0-{len:x} rw-p 0 00:00 0"));
    let want = needle.to_string();
    let filter = exact(Kind::I32, &want);
    let aligned = run(&f, None, filter.clone()).unwrap();
    assert_eq!(aligned.count(), 1);
    let initial = every_byte(&f, &ranges, Filter::Unknown(Kind::I32));
    assert_eq!(initial.count(), len - 3);
    for out in [
        every_byte(&f, &ranges, filter.clone()),
        every_byte(
            &f,
            &ranges,
            Filter::between(Kind::I32, &want, &want).unwrap(),
        ),
        run(&f, Some(&initial), filter.clone()).unwrap(),
    ] {
        assert!(out.unaligned());
        assert_eq!(
            out.hits()
                .iter()
                .map(|h| h.address as usize)
                .collect::<Vec<_>>(),
            positions
        );
        assert_eq!(
            run(&f, Some(&out), Filter::Unchanged).unwrap().count(),
            positions.len()
        );
    }
    let split = [0..BLOCK as u64, BLOCK as u64..len as u64];
    assert_eq!(every_byte(&f, &split, filter).count(), positions.len() - 1);
    let refined = search(
        &f,
        process(),
        &split,
        Some(&initial),
        Filter::Unchanged,
        &Progress::default(),
        8,
    )
    .unwrap();
    assert_eq!(refined.lost, 3);
    assert_eq!(refined.count(), len - 6);
}

#[test]
fn dense_unaligned_scans_keep_only_active_windows_and_previous_values() {
    let f = tempfile::tempfile().unwrap();
    let len = 1024 * 1024;
    f.set_len(len).unwrap();
    f.write_all_at(&[1], 9).unwrap();
    let ranges = regions("0-100000 rw-p 0 00:00 0");
    let filter = Filter::between(Kind::U32, "0", "0").unwrap();
    for previous in [
        every_byte(&f, &ranges, filter.clone()),
        every_byte(&f, &ranges, exact(Kind::U32, "0")),
    ] {
        assert!(previous.hits().is_empty());
        assert_eq!(previous.count(), len as usize - 7);
        let kept = run(&f, Some(&previous), Filter::Unchanged).unwrap();
        f.write_all_at(&[0], 9).unwrap();
        f.write_all_at(&[2], BLOCK as u64).unwrap();
        let narrowed = run(&f, Some(&kept), Filter::Increased).unwrap();
        assert_eq!(narrowed.count(), 4);
        assert_eq!(narrowed.display(0), ("0".into(), "33554432".into()));
        assert_eq!(narrowed.display(3), ("0".into(), "2".into()));
        f.write_all_at(&[1], 9).unwrap();
        f.write_all_at(&[0], BLOCK as u64).unwrap();
    }
}

#[test]
fn interval_budget_counts_matching_pages_only() {
    let f = tempfile::tempfile().unwrap();
    f.set_len(2 * 1024 * 1024).unwrap();
    let ranges = regions("0-200000 rw-p 0 00:00 0");
    let find = |low| {
        search(
            &f,
            process(),
            &ranges,
            None,
            Filter::between(Kind::I32, low, "1").unwrap(),
            &Progress::default(),
            1,
        )
    };
    assert!(find("0").is_err());
    f.write_all_at(&1_i32.to_le_bytes(), 4096).unwrap();
    assert_eq!(find("1").unwrap().count(), 1);
}

#[test]
fn float_exact_matches_signed_zero_in_first_and_next_preserving_bits() {
    for kind in [Kind::F32, Kind::F64] {
        let width = kind.width();
        let f = tempfile::tempfile().unwrap();
        let negative = kind.encode("-0").unwrap();
        let positive = kind.encode("0").unwrap();
        let nan = if width == 4 {
            f32::NAN.to_le_bytes().to_vec()
        } else {
            f64::NAN.to_le_bytes().to_vec()
        };
        f.write_all_at(
            &[
                negative.clone(),
                positive.clone(),
                nan,
                kind.encode("1").unwrap(),
            ]
            .concat(),
            0,
        )
        .unwrap();
        for input in ["0", "-0"] {
            let first = run(&f, None, exact(kind, input)).unwrap();
            assert_eq!(first.count(), 2);
            assert_eq!(first.hits[0].value.bytes(width), negative);
            assert_eq!(first.hits[1].value.bytes(width), positive);
            let next = run(&f, Some(&first), exact(kind, input)).unwrap();
            assert_eq!(next.count(), 2);
        }
        let all = run(&f, None, Filter::Unknown(kind)).unwrap();
        let other = run(&f, Some(&all), exact(kind, "-0")).unwrap();
        assert_eq!(other.count(), 2);
        f.write_all_at(&positive, 0).unwrap();
        let changed = run(&f, Some(&other), Filter::Changed).unwrap();
        assert_eq!(changed.count(), 1);
        assert_eq!(changed.hits[0].previous.bytes(width), negative);
    }
}

#[test]
fn float_zero_dense_refinement_keeps_original_sign_and_checks_unaligned_windows() {
    let f = tempfile::tempfile().unwrap();
    let len = 4 * (MAX_HITS as u64 + 1);
    f.set_len(len).unwrap();
    let neg = (-0f32).to_le_bytes();
    f.write_all_at(&neg, 0).unwrap();
    let a = run(&f, None, exact(Kind::F32, "0")).unwrap();
    assert_eq!(a.count(), MAX_HITS + 1);
    let b = run(&f, Some(&a), exact(Kind::F32, "-0")).unwrap();
    assert_eq!(b.count(), a.count());
    f.write_all_at(&0f32.to_le_bytes(), 0).unwrap();
    let c = run(&f, Some(&b), Filter::Changed).unwrap();
    assert_eq!(c.count(), 1);
    assert_eq!(c.hits[0].previous.bytes(4), neg);
    f.write_all_at(&neg, 1).unwrap();
    let unaligned = every_byte(&f, std::slice::from_ref(&(0..5)), exact(Kind::F32, "0"));
    assert!(unaligned.hits().iter().any(|v| v.address == 1));
}

#[test]
fn whole_part_uses_the_declared_fixed_point_scale() {
    for kind in [
        Kind::Fixed32x1000,
        Kind::Fixed32x100000,
        Kind::Fixed64x100000,
    ] {
        for (input, expected) in [("42.999", "42"), ("-42.999", "-42"), ("-0.999", "0")] {
            let raw = kind.encode(input).unwrap();
            assert_eq!(kind.format_as(&raw, DisplayMode::Whole), expected);
        }
    }
}
