//! Finds values again whose pointer chain starts at a fixed place in a module.
//!
//! A table says nothing about the data around such a place. The chain itself is
//! the evidence: from a wrong start, following several pointers almost never
//! ends in writable memory. This needs the running game.
use super::{Certainty, Layout, Move, Outcome, Program, Reader, mentions, resolve_address_expr};
use crate::{Table, scan::Kind};
use anyhow::Result;
use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
};

/// How far around the old place to look, nearest first.
const REACH: [u64; 3] = [0x1000, 0x4000, 0x10000];
/// Chains this long confirm themselves when only one start works.
const CONVINCING: usize = 3;
const PAGE: u64 = 4096;
/// Bound speculative page caching (~64 MiB) on large multi-GiB games.
const MAX_CACHED_PAGES: usize = 16_384;

/// The result for one value of a table.
#[derive(Clone, Debug, serde::Serialize)]
pub struct ValueRepair {
    /// Position in [`Table::entries`].
    pub entry: usize,
    pub description: String,
    /// `Fits` means that the chain leads to a value, right or not. `Unknown`
    /// means that there is no chain to follow.
    pub outcome: Outcome,
    pub step: Option<Move>,
    /// What the game has there now.
    pub value: Option<String>,
    /// The address field with the new start.
    #[serde(skip)]
    pub address: Option<String>,
}

/// Reads pages once: thousands of chains share their first steps.
struct Pages<'a> {
    program: &'a dyn Program,
    ranges: Vec<(Range<u64>, bool)>,
    width: u64,
    pages: HashMap<u64, Option<Vec<u8>>>,
}

impl Pages<'_> {
    fn range(&self, address: u64) -> Option<&(Range<u64>, bool)> {
        let after = self.ranges.partition_point(|(r, _)| r.start <= address);
        let found = self.ranges.get(after.checked_sub(1)?)?;
        found.0.contains(&address).then_some(found)
    }

    fn read(&mut self, address: u64, len: usize) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(len);
        for at in address..address.checked_add(len as u64)? {
            let page = at & !(PAGE - 1);
            if !self.pages.contains_key(&page) {
                if self.pages.len() >= MAX_CACHED_PAGES {
                    self.pages.clear();
                }
                let mapped = self.range(page).is_some();
                let bytes = mapped
                    .then(|| self.program.read(page, PAGE as usize).ok())
                    .flatten();
                self.pages.insert(page, bytes);
            }
            out.push(self.pages[&page].as_ref()?[(at - page) as usize]);
        }
        Some(out)
    }

    /// Follow `offsets` from the pointer at `start` to writable memory.
    fn follow(&mut self, start: u64, offsets: &[i64], len: usize) -> Option<u64> {
        let mut at = start;
        for &offset in offsets {
            let bytes = self.read(at, self.width as usize)?;
            let mut value = [0; 8];
            value[..bytes.len()].copy_from_slice(&bytes);
            let value = u64::from_le_bytes(value);
            // Objects are aligned, and small numbers are no pointers.
            if value < 0x10000 || !value.is_multiple_of(4) {
                return None;
            }
            at = value.checked_add_signed(offset)?;
        }
        let (range, writable) = self.range(at)?;
        (*writable && at.checked_add(len as u64)? <= range.end).then_some(at)
    }
}

struct Chain {
    entry: usize,
    start: u64,
    offsets: Vec<i64>,
    kind: Kind,
    len: usize,
}

pub(super) fn repair(
    program: &dyn Program,
    table: &Table,
    layout: &Layout,
) -> Result<Vec<ValueRepair>> {
    let mut out: BTreeMap<usize, ValueRepair> = BTreeMap::new();
    let mut chains = Vec::new();
    for (index, entry) in table.entries.iter().enumerate() {
        if entry.script.is_some() {
            continue;
        }
        // Relative addresses follow their parent, and expressions with more
        // than one place are not simple starts.
        let [mention] = &mentions(&entry.address.value, layout)[..] else {
            continue;
        };
        let Ok((plan, _)) = table.inspect_address(index) else {
            continue;
        };
        out.insert(
            index,
            ValueRepair {
                entry: index,
                description: entry.description.value.clone(),
                outcome: Outcome::Unknown,
                step: None,
                value: None,
                address: None,
            },
        );
        let offsets = plan.pointer_offsets();
        // Skip compound base expressions such as `game.exe+3000+10`, where
        // rewriting only the first hex token would double-apply the trailing addend.
        let resolved_base =
            resolve_address_expr(&entry.address.value, &BTreeMap::new(), &Reader(layout)).ok();
        if !offsets.is_empty() && resolved_base == Some(mention.address) {
            chains.push(Chain {
                entry: index,
                start: mention.address,
                offsets,
                kind: plan.kind,
                len: plan.bytes,
            });
        }
    }
    // Distance between places that can hold a pointer.
    let step = u64::from(layout.bitness / 8);
    let ranges = program.data()?;
    if ranges.is_empty() {
        return Ok(out.into_values().collect());
    }
    let mut pages = Pages {
        program,
        ranges,
        width: step,
        pages: HashMap::new(),
    };
    // Long chains prove more. Others from the same start follow them.
    chains.sort_by_key(|c| std::cmp::Reverse(c.offsets.len()));
    let mut moved: BTreeMap<u64, u64> = BTreeMap::new();
    for chain in chains {
        program.check_progress()?;
        let result = out.get_mut(&chain.entry).expect("listed above");
        let mut reach = |start| pages.follow(start, &chain.offsets, chain.len);
        let mut found = Vec::new();
        let mut certainty = Certainty::Guess;
        let confirmed = moved.get(&chain.start).copied();
        if let Some(start) = confirmed.filter(|&start| reach(start).is_some()) {
            found.push(start);
            certainty = Certainty::Sure;
        } else if reach(chain.start).is_some() {
            found.push(chain.start);
        } else {
            let module = layout.module_at(chain.start).map(|m| m.span.clone());
            for distance in REACH {
                let span = module.clone().unwrap_or_default();
                let low = chain.start.saturating_sub(distance).max(span.start);
                let high = chain.start.saturating_add(distance).min(span.end);
                // Pointers in a module are aligned like the old one.
                let first = low + (chain.start.wrapping_sub(low)) % step;
                let mut hits = Vec::new();
                for (checked, start) in (first..high).step_by(step as usize).enumerate() {
                    if checked % 256 == 0 {
                        program.check_progress()?;
                    }
                    if reach(start).is_some() {
                        hits.push(start);
                    }
                }
                found = hits;
                if !found.is_empty() {
                    break;
                }
            }
            if found.len() == 1 && chain.offsets.len() >= CONVINCING {
                certainty = Certainty::Sure;
            }
        }
        let nearest = found.iter().min_by_key(|s| s.abs_diff(chain.start));
        let Some(&start) = nearest else {
            result.outcome = Outcome::Missing;
            continue;
        };
        result.value = pages
            .follow(start, &chain.offsets, chain.len)
            .and_then(|at| pages.read(at, chain.len))
            .filter(|_| !chain.kind.text())
            .map(|bytes| chain.kind.format(&bytes));
        if start == chain.start {
            result.outcome = Outcome::Fits;
            continue;
        }
        if certainty == Certainty::Sure {
            moved.insert(chain.start, start);
            result.outcome = Outcome::Repaired;
        } else {
            result.outcome = Outcome::Likely;
        }
        result.step = Some(Move {
            from: layout.name(chain.start),
            to: layout.name(start),
            certainty,
            matches: found.len(),
        });
        let text = &table.entries[chain.entry].address.value;
        if let [mention] = &mentions(text, layout)[..] {
            let mut text = text.clone();
            text.replace_range(mention.digits.clone(), &mention.digits_for(&text, start));
            result.address = Some(text);
        }
    }
    Ok(out.into_values().collect())
}

#[cfg(test)]
mod tests {
    use super::super::{ProgramFile, repair_table};
    use super::*;

    const DATA: Range<u64> = 0x40_2000..0x40_8000;
    const HEAP: Range<u64> = 0x100_0000..0x100_4000;

    /// A 32-bit game whose data and heap are filled in by the test.
    struct Game {
        file: ProgramFile,
        memory: BTreeMap<u64, u32>,
    }

    impl Program for Game {
        fn bitness(&self) -> Result<u32> {
            self.file.bitness()
        }
        fn modules(&self) -> Result<Vec<(String, u64, u64)>> {
            self.file.modules()
        }
        fn read(&self, address: u64, len: usize) -> Result<Vec<u8>> {
            if !DATA.contains(&address) && !HEAP.contains(&address) {
                return self.file.read(address, len);
            }
            let mut out = vec![0; len];
            for (at, value) in self.memory.range(address..address + len as u64) {
                let at = (at - address) as usize;
                out[at..at + 4].copy_from_slice(&value.to_le_bytes());
            }
            Ok(out)
        }
        fn data(&self) -> Result<Vec<(Range<u64>, bool)>> {
            Ok(vec![(DATA, true), (HEAP, true)])
        }
    }

    fn game(memory: &[(u64, u32)]) -> Game {
        let mut file = vec![0; 0x9000];
        file[..2].copy_from_slice(b"MZ");
        file[0x3C] = 0x80;
        let mut put = |at: usize, value: u32| {
            file[at..at + 4].copy_from_slice(&value.to_le_bytes());
        };
        put(0x80, 0x4550);
        put(0x84, 1 << 16 | 0x14C);
        put(0x94, 0xE0);
        put(0x98, 0x10B);
        put(0xB4, 0x40_0000);
        put(0xD0, 0x9000);
        // One section with code.
        put(0x178 + 8, 0x1000);
        put(0x178 + 12, 0x1000);
        put(0x178 + 16, 0x1000);
        put(0x178 + 20, 0x1000);
        put(0x178 + 36, 0x6000_0020);
        Game {
            file: ProgramFile::parse("game.exe".into(), &file).unwrap(),
            memory: memory.iter().copied().collect(),
        }
    }

    fn table(entries: &str) -> Table {
        Table::parse(format!(
            "<CheatTable><CheatEntries>{entries}</CheatEntries></CheatTable>"
        ))
        .unwrap()
    }

    fn entry(id: u32, address: &str, offsets: &[&str]) -> String {
        let list: String = offsets
            .iter()
            .map(|o| format!("<Offset>{o}</Offset>"))
            .collect();
        format!(
            "<CheatEntry><ID>{id}</ID><Description>\"v{id}\"</Description><VariableType>4 Bytes</VariableType><Address>{address}</Address><Offsets>{list}</Offsets></CheatEntry>"
        )
    }

    /// The chain `[[[start]+8]+4]+C`, whose value is 1470.
    const CHAIN: [(u64, u32); 3] = [
        (0x100_0008, 0x100_1000),
        (0x100_1004, 0x100_2000),
        (0x100_200C, 1470),
    ];

    #[test]
    fn a_chain_that_moved_is_found_and_saved() {
        let mut memory = CHAIN.to_vec();
        memory.push((0x40_30B0, 0x100_0000));
        let game = game(&memory);
        // Offsets are stored last first. The second value has the same start
        // and is too short to confirm itself.
        let long = entry(0, "\"game.exe\"+00003000", &["C", "4", "8"]);
        let short = entry(1, "game.exe+3000", &["8"]);
        let mut table = table(&(short + &long));
        let report = repair_table(&game, &table).unwrap();
        let result: Vec<_> = report
            .values
            .iter()
            .map(|v| (v.outcome, v.value.as_deref()))
            .collect();
        assert_eq!(
            result,
            [
                (Outcome::Repaired, Some("16781312")),
                (Outcome::Repaired, Some("1470"))
            ]
        );
        let accepted = report.apply(&mut table, |o| o == Outcome::Repaired);
        assert_eq!(accepted.unwrap(), 2);
        // What the saved copy says when it is opened again.
        let saved = Table::parse(table.to_xml().unwrap()).unwrap();
        assert_eq!(saved.entries[0].address.value, "game.exe+30B0");
        assert_eq!(saved.entries[1].address.value, "\"game.exe\"+000030B0");
        let again = repair_table(&game, &saved).unwrap();
        assert!(again.values.iter().all(|v| v.outcome == Outcome::Fits));
        assert_eq!(again.values[1].value.as_deref(), Some("1470"));
    }

    #[test]
    fn doubtful_chains_are_not_presented_as_found() {
        let one = |memory: &[(u64, u32)], offsets: &[&str]| {
            let table = table(&entry(0, "game.exe+3000", offsets));
            let mut report = repair_table(&game(memory), &table).unwrap();
            report.values.remove(0)
        };
        let long = ["C", "4", "8"];
        // Two starts lead to a value: the nearest is only a proposal.
        let mut memory = CHAIN.to_vec();
        memory.extend([(0x40_3040, 0x100_0000), (0x40_2F00, 0x100_0000)]);
        let two = one(&memory, &long);
        assert_eq!(two.outcome, Outcome::Likely);
        assert_eq!(two.address.as_deref(), Some("game.exe+3040"));
        assert_eq!(two.step.unwrap().matches, 2);
        // A single step proves little.
        let short = one(&[(0x40_3040, 0x100_0000)], &["8"]);
        assert_eq!(short.outcome, Outcome::Likely);
        // Before a game is loaded the chain ends early.
        let menu = one(&[(0x40_3040, 0x100_0000)], &long);
        assert_eq!((menu.outcome, menu.address), (Outcome::Missing, None));
        // Without a pointer nothing tells right from wrong.
        assert_eq!(one(&CHAIN, &[]).outcome, Outcome::Unknown);
    }

    #[test]
    fn compound_base_offset_is_not_corrupted() {
        let mut memory = CHAIN.to_vec();
        memory.push((0x40_3010, 0x100_0000));
        let game = game(&memory);
        let tbl = table(&entry(0, "game.exe+3000+10", &["C", "4", "8"]));
        let report = repair_table(&game, &tbl).unwrap();
        assert_eq!(report.values.len(), 1);
        assert_eq!(report.values[0].outcome, Outcome::Unknown);
        assert!(report.values[0].address.is_none());
    }
}
