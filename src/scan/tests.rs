use super::*;
use std::os::unix::fs::FileExt;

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
fn scans_writable_mappings_except_devices() {
    let maps = "1000-2000 rw-p 0 00:00 0 [heap]\n2000-3000 r--p 0 00:00 0\n3000-4000 rw-s 0 00:00 0\n4000-5000 rw-p 0 00:00 10 /dev/example\n5000-6000 rwxp 0 00:00 0";
    assert_eq!(
        regions(maps),
        vec![0x1000..0x2000, 0x3000..0x4000, 0x5000..0x6000]
    );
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

// Opt in with cargo test --release --no-default-features
// --lib measure_snapshots -- --ignored --nocapture --test-threads=1
#[test]
#[ignore = "opt-in release measurement"]
fn measure_snapshots() {
    use std::time::Instant;
    fn report(name: &str, mut times: Vec<u128>) {
        times.remove(0);
        times.sort_unstable();
        println!(
            "{name} us {} [{}..{}]",
            (times[4] + times[5]) / 2,
            times[0],
            times[9]
        );
    }
    for mib in [1, 16, 64] {
        let n = mib * 1024 * 1024;
        let f = tempfile::tempfile().unwrap();
        let mut data = vec![7u8; n];
        data[..4].fill(8);
        f.write_all_at(&data, 0).unwrap();
        drop(data);
        let mut reads = vec![];
        let mut cancelled = vec![];
        for _ in 0..11 {
            let start = Instant::now();
            blocks(
                &f,
                std::slice::from_ref(&(0..n as u64)),
                &Progress::default(),
                |_, b, _| {
                    std::hint::black_box(b);
                    Ok(())
                },
            )
            .unwrap();
            reads.push(start.elapsed().as_micros());
            let progress = Progress::default();
            let at = std::cell::Cell::new(start);
            let result = blocks(
                &f,
                std::slice::from_ref(&(0..n as u64)),
                &progress,
                |_, _, _| {
                    at.set(Instant::now());
                    progress.cancel();
                    Ok(())
                },
            );
            assert!(result.is_err());
            cancelled.push(at.get().elapsed().as_nanos());
        }
        report(&format!("{n} read"), reads);
        cancelled.remove(0);
        cancelled.sort_unstable();
        println!(
            "cancel ns {} [{}..{}]",
            (cancelled[4] + cancelled[5]) / 2,
            cancelled[0],
            cancelled[9]
        );
        for (case, word, count) in [("none", 9, 0), ("rare", 8, 1), ("dense", 7, n / 4 - 1)] {
            let mut first = vec![];
            let mut next = vec![];
            let mut size = 0;
            for _ in 0..11 {
                let filter = exact(Kind::U32, &u32::from_le_bytes([word; 4]).to_string());
                let start = Instant::now();
                let old = run(&f, None, filter).unwrap();
                first.push(start.elapsed().as_micros());
                assert_eq!(old.count(), count);
                let start = Instant::now();
                let new = run(&f, Some(&old), Filter::Unchanged).unwrap();
                next.push(start.elapsed().as_micros());
                assert_eq!(new.count(), count);
                size = old.estimated_bytes() + new.estimated_bytes();
            }
            report(&format!("{case} {size} B first"), first);
            report("refine", next);
        }
    }
    println!(
        "{}",
        std::fs::read_to_string("/proc/self/status")
            .unwrap()
            .lines()
            .find(|l| l.starts_with("VmHWM"))
            .unwrap()
    );
}

#[test]
fn inspect_policy_includes_shared_executable_but_excludes_device_maps() {
    let maps = "1000-2000 r--p 0 00:00 0\n2000-3000 rw-p 0 00:00 0\n3000-4000 rw-s 0 00:00 0\n4000-5000 rwxp 0 00:00 0\n5000-6000 r--p 0 00:00 0 /dev/example";
    assert_eq!(
        mappings(maps, true),
        vec![
            0x1000..0x2000,
            0x2000..0x3000,
            0x3000..0x4000,
            0x4000..0x5000
        ]
    );
    assert_eq!(
        regions(maps),
        vec![0x2000..0x3000, 0x3000..0x4000, 0x4000..0x5000]
    );
    assert_eq!(
        access::classify(std::io::Error::from(ErrorKind::PermissionDenied).into())
            .downcast_ref::<AccessError>(),
        Some(&AccessError::Denied)
    );
}

#[test]
fn candidate_chains_need_independent_validation() {
    // Small exact-pointer experiment. Both roots look valid on the first
    // image. One follows the field after relocation, the other is incidental.
    for width in [4usize, 8] {
        let make = |moved: bool| {
            let mut segments = vec![];
            for (at, value) in [
                (0x1000, 0x2000u64),
                (0x1100, 0x2100),
                (0x1200, 0x2200),
                (0x2000, if moved { 0x3100 } else { 0x3000 }),
                (0x2100, 0x3000),
                (0x2200, 0x1200),
                (0x3000, 40),
                (0x3100, 42),
            ] {
                let bytes = value.to_le_bytes()[..width]
                    .iter()
                    .map(|b| format!("{b:02X}"))
                    .collect::<String>();
                segments.push(serde_json::json!({"address":format!("{at:X}"),"bytes":bytes}));
            }
            MemoryImage::parse(
                serde_json::json!({"pointer_size":width,"segments":segments})
                    .to_string()
                    .as_bytes(),
            )
            .unwrap()
        };
        let roots = [0x1000, 0x1100, 0x1200, 0x1300, 0x1000];
        let (first, next) = (make(false), make(true));
        let check = |moved, depth| first.verified_chains(&roots, 0x3000, &next, moved, depth);
        let validated = check(0x3100, 4).unwrap();
        assert_eq!(validated.len(), 1);
        assert_eq!(validated[0].expression, "[[1000]]");
        assert!(check(0x3100, 1).unwrap().is_empty());
        assert!(check(0x3000, 4).is_err());
        assert!(check(0x3100, 17).is_err());
    }
}

#[test]
fn dense_exact_refinement_drops_the_unmapped_tail_of_a_shared_page() {
    let f = tempfile::tempfile().unwrap();
    let pages = MAX_HITS.div_ceil(1024);
    let bytes = pages * 4096;
    f.set_len((bytes + 4096) as u64).unwrap();
    let before = run(&f, None, exact(Kind::U32, "0")).unwrap();
    assert!(before.hits().is_empty());
    f.set_len((bytes + 4) as u64).unwrap();
    let after = run(&f, Some(&before), Filter::Unchanged).unwrap();
    assert_eq!(after.lost, 1023);
    assert_eq!(after.count(), bytes / 4 + 1);
    assert_eq!(after.count() + after.lost, before.count());
}

#[test]
fn full_capture_text_budget_charges_compared_prefix() {
    let len = 4 * 1024 * 1024;
    for (vartype, kind) in [(6, Kind::Utf8), (7, Kind::Utf16)] {
        let mut data = vec![0; len];
        let text = "0123456789ABCDEF longer text";
        let pattern = kind.encode(text).unwrap();
        let at = len - pattern.len();
        data[at..].copy_from_slice(&pattern);
        let range = 0x1000..0x1000 + len as u64;
        let image = MemoryImage::captured(range.clone(), data, 2, 0x20000);
        let request = Request {
            range,
            vartype,
            option: 1,
            low: text.into(),
            ..Default::default()
        };
        let hits = image.query(request, None, &Progress::default()).unwrap();
        assert_eq!(hits.rows.len(), 1);
        assert_eq!(hits.rows[0].address, 0x1000 + at as u64);
    }
}

#[test]
fn interrupted_partial_and_faults_stop_at_page_boundary() {
    struct Gaps;
    impl Source for Gaps {
        fn chunk(&self, out: &mut [u8], at: u64) -> std::io::Result<usize> {
            match at {
                0 => Ok(19),
                19 => Err(std::io::Error::from_raw_os_error(14)),
                4096 => Ok(out.len()),
                _ => panic!("invalid offset {at}"),
            }
        }
    }
    let mut visits = Vec::new();
    let lost = blocks(
        &Gaps,
        std::slice::from_ref(&(0..8192)),
        &Progress::default(),
        |at, buf, joined| {
            visits.push((at, buf.len(), joined));
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(lost, 4096 - 19);
    assert_eq!(visits, [(0, 19, false), (4096, 4096, false)]);
    for (errno, expected) in [
        (3, AccessError::Closed),
        (5, AccessError::Missing(19)),
        (14, AccessError::Missing(19)),
    ] {
        let err = access::classify_at(std::io::Error::from_raw_os_error(errno).into(), 19);
        assert_eq!(err.downcast_ref::<AccessError>(), Some(&expected));
    }
}

#[test]
fn regression_unchanged_shared_first_page_keeps_zero_pool() {
    let file = tempfile::tempfile().unwrap();
    file.set_len(2 * 1024 * 1024).unwrap();
    file.write_all_at(&[1], 0).unwrap();
    let old = run(&file, None, Filter::Unknown(Kind::U8)).unwrap();
    let new = run(&file, Some(&old), Filter::Unchanged).unwrap();
    assert_eq!(old.count(), new.count());
    assert_eq!(old.page_storage, 2 * (4096 + 32));
    assert!(old.estimated_bytes() < 200_000);
    assert_eq!(new.estimated_bytes(), old.estimated_bytes());
}

#[test]
fn regression_last_address_page() {
    let image = MemoryImage::captured((u64::MAX - 4095)..u64::MAX, vec![42; 4095], 2, 0x20000);
    let p = Progress::default();
    let old = image.scan(None, exact(Kind::U8, "42"), &p, 64).unwrap();
    let new = image.scan(Some(&old), Filter::Unchanged, &p, 64).unwrap();
    assert_eq!(new.count(), 4095);
}

#[test]
fn float_rounded_matches_ce_decimal_precision_and_parallel_first_scan() {
    let mut seg = Vec::new();
    for v in [99.4f32, 99.6, 100.0, 100.3, 100.6, 100.34, 100.4] {
        seg.extend_from_slice(&v.to_le_bytes());
    }
    let hex: String = seg
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(" ");
    let json = format!(
        r#"{{"pointer_size":8,"segments":[{{"address":"1000","protection":"W","bytes":"{hex}"}}]}}"#
    );
    let img = MemoryImage::parse(json.as_bytes()).unwrap();

    // Rounded "100" matches 99.6, 100.0, 100.3, 100.34, 100.4 (all round to 100), not 99.4 or 100.6.
    let r0 = img
        .scan(
            None,
            Filter::rounded(Kind::F32, "100").unwrap(),
            &Progress::default(),
            16,
        )
        .unwrap();
    let addrs0: Vec<u64> = r0.hits().iter().map(|h| h.address).collect();
    assert_eq!(addrs0, vec![0x1004, 0x1008, 0x100C, 0x1014, 0x1018]);

    // Rounded "100.3" matches 100.3 and 100.34, not 100.0 or 100.4.
    let r1 = img
        .scan(
            None,
            Filter::rounded(Kind::F32, "100.3").unwrap(),
            &Progress::default(),
            16,
        )
        .unwrap();
    let addrs1: Vec<u64> = r1.hits().iter().map(|h| h.address).collect();
    assert_eq!(addrs1, vec![0x100C, 0x1014]);

    // Exact "100" matches only 100.0.
    let ex = img
        .scan(
            None,
            Filter::exact(Kind::F32, "100").unwrap(),
            &Progress::default(),
            16,
        )
        .unwrap();
    assert_eq!(ex.hits().len(), 1);
    assert_eq!(ex.hits()[0].address, 0x1008);

    // Parallel first-scan path (>= 8 MiB): hits stay sorted in ascending address order.
    let file = tempfile::tempfile().unwrap();
    file.set_len(10 * 1024 * 1024).unwrap();
    for pos in [
        0u64,
        3 * 1024 * 1024 + 4,
        7 * 1024 * 1024 + 8,
        9 * 1024 * 1024 + 12,
    ] {
        file.write_all_at(&100.3f32.to_le_bytes(), pos).unwrap();
    }
    let par = run(&file, None, Filter::rounded(Kind::F32, "100").unwrap()).unwrap();
    let got: Vec<u64> = par.hits().iter().map(|h| h.address).collect();
    assert_eq!(
        got,
        vec![
            0,
            3 * 1024 * 1024 + 4,
            7 * 1024 * 1024 + 8,
            9 * 1024 * 1024 + 12
        ]
    );
}

#[test]
fn rounded_and_between_scans_strictly_obey_memory_limit_across_threads() {
    // 10 MiB zero-filled file triggers multi-threaded scan (>= 8 MiB).
    // Both Rounded(0.0) and Between(-1.0..1.0) match every page and must fail
    // fast once the shared 2 MiB limit is reached.
    let file = tempfile::tempfile().unwrap();
    file.set_len(10 * 1024 * 1024).unwrap();
    let span = 0..10 * 1024 * 1024;
    let ranges = std::slice::from_ref(&span);
    for filter in [
        Filter::rounded(Kind::F32, "0").unwrap(),
        Filter::between(Kind::F32, "-1", "1").unwrap(),
    ] {
        let p = Progress::default();
        let err = search(&file, process(), ranges, None, filter, &p, 2)
            .unwrap_err()
            .to_string();
        assert!(err.contains("2 MiB limit"), "unexpected error: {err}");
    }
}
