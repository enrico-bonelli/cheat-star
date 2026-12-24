//! Read-only resource monitor for the native Dominions 6.40 x86-64 build.
//! Layout verified against the Linux port's 6.40 profile. No table code is run.
use std::{
    fs::{self, File},
    os::unix::fs::{FileExt, MetadataExt},
};

use anyhow::{Context, Result, ensure};

const BUILD_ID: [u8; 20] = [
    0xa7, 0x53, 0xb2, 0xaf, 0xd9, 0x39, 0x59, 0x5f, 0xe4, 0x3d, 0xb0, 0xb3, 0x9b, 0xb8, 0x80, 0x13,
    0x60, 0x2a, 0x13, 0x57,
];
const BUILD_ID_RVA: u64 = 676;
const NATIONS_RVA: u64 = 352_791_680;
const NATIONS: u16 = 500;
const STRIDE: u64 = 0x1520;
const CONTROLLER: u64 = 0x10;
pub const RESOURCES: [&str; 4] = ["Gold", "Fire gems", "Air gems", "Blood slaves"];
const OFFSETS: [u64; 4] = [0, 0xf04, 0xf08, 0xf24];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Game {
    pub pid: u32,
    start_ticks: u64,
}

impl Game {
    pub fn same_process(&self, process: &crate::scan::Process) -> bool {
        self.pid == process.pid && self.start_ticks == process.started
    }

    fn identify(pid: u32) -> Result<Self> {
        let path = format!("/proc/{pid}");
        ensure!(
            fs::metadata(&path)?.uid() == fs::metadata("/proc/self")?.uid(),
            "Different user"
        );
        let exe = fs::read_link(format!("{path}/exe"))?;
        ensure!(
            exe.file_name().is_some_and(|s| s == "dom6_amd64"),
            "Not Dominions 6"
        );
        let stat = fs::read_to_string(format!("{path}/stat"))?;
        // After the final ')' the first token is field 3. Start time is field 22.
        let start_ticks = stat
            .rsplit_once(')')
            .and_then(|(_, s)| s.split_whitespace().nth(19))
            .context("Missing process start time")?
            .parse()?;
        Ok(Self { pid, start_ticks })
    }

    pub fn running() -> Result<Vec<Self>> {
        let mut games = Vec::new();
        for entry in fs::read_dir("/proc")?.flatten() {
            if let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>()
                && fs::read_to_string(entry.path().join("comm"))
                    .is_ok_and(|s| s.trim() == "dom6_amd64")
                && let Ok(game) = Self::identify(pid)
            {
                games.push(game);
            }
        }
        games.sort_by_key(|game| game.pid);
        Ok(games)
    }

    pub fn connect(self) -> Result<Monitor> {
        ensure!(Self::identify(self.pid)? == self, "Game instance changed");
        let dir = format!("/proc/{}", self.pid);
        let exe = fs::metadata(format!("{dir}/exe"))?;
        let maps = fs::read_to_string(format!("{dir}/maps"))?;
        let base = image_base(&maps, exe.ino()).context("Game image mapping not found")?;
        let memory =
            File::open(format!("{dir}/mem")).context("Linux denied read access to Dominions 6")?;
        ensure!(Self::identify(self.pid)? == self, "Game instance changed");
        Monitor::new(memory, base)
    }
}

fn image_base(maps: &str, inode: u64) -> Option<u64> {
    maps.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        let range = fields.next()?;
        let permissions = fields.next()?;
        let offset = u64::from_str_radix(fields.next()?, 16).ok()?;
        let mapped_inode = fields.nth(1)?.parse::<u64>().ok()?;
        if permissions.starts_with('r')
            && offset == 0
            && mapped_inode == inode
            && line.ends_with("/dom6_amd64")
        {
            u64::from_str_radix(range.split_once('-')?.0, 16).ok()
        } else {
            None
        }
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Nation {
    pub id: u16,
    pub values: [i32; 4],
}

impl Nation {
    /// Resolve only the plain scalar symbols covered by this build profile.
    pub fn value_for(&self, expression: &str) -> Option<i32> {
        Self::resource_index(expression).map(|i| self.values[i])
    }

    fn resource_index(expression: &str) -> Option<usize> {
        let (symbol, offset) = match expression.trim().split_once('+') {
            Some((symbol, s)) => (symbol.trim(), u64::from_str_radix(s.trim(), 16).ok()?),
            None => (expression.trim(), 0),
        };
        if !symbol.eq_ignore_ascii_case("dp6_nation") {
            return None;
        }
        OFFSETS.iter().position(|&n| n == offset)
    }
}

/// Keep a read-only descriptor to the original address space. A recycled PID
/// cannot redirect reads to another process.
pub struct Monitor {
    memory: File,
    base: u64,
}

impl Monitor {
    fn new(memory: File, base: u64) -> Result<Self> {
        let mut id = [0; 20];
        memory.read_exact_at(&mut id, base + BUILD_ID_RVA)?;
        ensure!(
            id == BUILD_ID,
            "Unsupported game build. This profile requires Dominions 6.40 for Linux."
        );
        Ok(Self { memory, base })
    }

    pub fn resource_location(&self, nation: &Nation, expression: &str) -> Option<u64> {
        let index = Nation::resource_index(expression)?;
        Some(self.base + NATIONS_RVA + u64::from(nation.id) * STRIDE + OFFSETS[index])
    }

    pub fn resource_at(&self, nation: &Nation, address: u64) -> Option<&'static str> {
        let start = self.base + NATIONS_RVA + u64::from(nation.id) * STRIDE;
        OFFSETS
            .iter()
            .position(|offset| start + offset == address)
            .map(|i| RESOURCES[i])
    }

    pub fn sample(&self) -> Result<Vec<Nation>> {
        let mut players = Vec::new();
        for id in 0..NATIONS {
            let start = self.base + NATIONS_RVA + u64::from(id) * STRIDE;
            let mut controller = [0; 2];
            self.memory
                .read_exact_at(&mut controller, start + CONTROLLER)?;
            if i16::from_le_bytes(controller) != 1 {
                continue;
            }
            let mut values = [0; 4];
            for (value, offset) in values.iter_mut().zip(OFFSETS) {
                let mut bytes = [0; 4];
                self.memory.read_exact_at(&mut bytes, start + offset)?;
                *value = i32::from_le_bytes(bytes);
            }
            players.push(Nation { id, values });
        }
        Ok(players)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempfile;

    use crate::scan::{Filter, Kind, Process, Progress, Session};

    fn live_game() -> (Monitor, Nation, Session) {
        let pid = std::env::var("DOM6_PID").unwrap().parse::<u32>().unwrap();
        let game = Game::running()
            .unwrap()
            .into_iter()
            .find(|g| g.pid == pid)
            .unwrap();
        let monitor = game.connect().unwrap();
        let players = monitor.sample().unwrap();
        assert_eq!(players.len(), 1);
        let player = players[0].clone();
        let target = Process::list()
            .unwrap()
            .into_iter()
            .find(|p| p.pid == pid)
            .unwrap();
        assert!(game.same_process(&target));
        let session = target.attach().unwrap();
        (monitor, player, session)
    }

    #[test]
    #[ignore = "Requires DOM6_PID with a single human player."]
    fn verify_module_watches() {
        let (monitor, player, session) = live_game();
        let id = player.id;
        let mut xml = format!(
            r#"<CheatTable><UserdefinedSymbols>
            <SymbolEntry><Name>nationList</Name><Address>"dom6_amd64"+${NATIONS_RVA:X}</Address></SymbolEntry>
            <SymbolEntry><Name>nationSize</Name><Address>{STRIDE:X}</Address></SymbolEntry>
            <SymbolEntry><Name>player</Name><Address>nationList+(#{id}*nationSize)</Address></SymbolEntry>
            </UserdefinedSymbols><CheatEntries>"#
        );
        for offset in OFFSETS {
            xml.push_str(&format!("<CheatEntry><VariableType>4 Bytes</VariableType><ShowAsSigned>1</ShowAsSigned><Address>player+{offset:X}</Address></CheatEntry>"));
        }
        xml.push_str("</CheatEntries></CheatTable>");
        let table = crate::Table::parse(xml.clone()).unwrap();
        let report = table.compatibility();
        assert_eq!(report.count(crate::compat::Status::External), 4);
        assert_eq!(report.symbols.len(), 4);
        assert!(
            report
                .symbols
                .iter()
                .all(|symbol| symbol.issue.is_none() && symbol.entries == [0, 1, 2, 3])
        );
        let watches = [0, 1, 2, 3].map(|i| table.watch(i).unwrap());
        let readings = session
            .observe(&watches.each_ref(), &Default::default())
            .unwrap();
        for (i, result) in readings.into_iter().enumerate() {
            let reading = result.unwrap();
            let expr = format!("dp6_nation+{:X}", OFFSETS[i]);
            assert_eq!(
                Some(reading.location),
                monitor.resource_location(&player, &expr)
            );
            assert_eq!(reading.value, player.values[i].to_string());
            println!("{} = {}", RESOURCES[i], reading.value);
        }
        assert_eq!(table.to_xml().unwrap(), xml);
    }

    #[test]
    #[ignore = "Requires DOM6_PID with a single human player. Replays 16 resource bytes offline."]
    fn verify_lua_resource_formats() {
        let (monitor, player, _) = live_game();
        // Copy only the four displayed values to synthetic addresses. The Lua
        // engine receives neither process descriptors nor the game's addresses.
        let mut bytes = String::new();
        for offset in OFFSETS {
            let at = monitor
                .resource_location(&player, &format!("dp6_nation+{offset:X}"))
                .unwrap();
            let mut raw = [0; 4];
            monitor.memory.read_exact_at(&mut raw, at).unwrap();
            for byte in raw {
                use std::fmt::Write;
                write!(bytes, "{byte:02X}").unwrap();
            }
        }
        drop(monitor);
        let fixture =
            serde_json::json!({"pointer_size":8, "segments":[{"address":"1000", "bytes":bytes}]});
        let image =
            crate::scan::MemoryImage::parse(&serde_json::to_vec(&fixture).unwrap()).unwrap();
        let table = crate::Table::parse(r#"<CheatTable><CheatEntries>
          <CheatEntry><VariableType>Array of byte</VariableType><ByteLength>4</ByteLength><ShowAsHex>1</ShowAsHex><Address>1000</Address></CheatEntry>
          </CheatEntries><LuaScript>
            assert(writeBytes==nil)
            local template=AddressList[0]
            local group=AddressList.createMemoryRecord()
            group.IsAddressGroupHeader=true
            group.Address=0x1000
            for i=0,3 do
              local r=template.duplicate()
              r.Address='+#'..(i*4)
              r.Parent=group
            end
            template.destroy()
            local copy=group.duplicate()
            group.delete()
            assert(copy.Index==0 and copy.Count==4)
            for i=0,3 do
              local r=copy[i]
              local bytes=r.Value
              r.Type=vtBinary
              r.Binary.Size=32
              local hits=AOBScan(bytes,'',fsmAligned,'4')
              local scan=createMemScan()
              scan.firstScan(soExactValue,vtDword,rtRounded,r.NumericalValue,nil,
                0x1000,0x1010,'',fsmAligned,'4',false,false,false,false)
              scan.waitTillDone()
              local found=createFoundList(scan)
              found.initialize()
              assert(hits and found.Count==hits.Count)
              local index=hits.indexOf(string.format('%08X',r.CurrentAddress))
              assert(index>=0 and found.Address[index]==hits[index])
              assert(tonumber(found.Value[index])==r.NumericalValue)
              scan.firstScan(soExactValue,vtBinary,rtRounded,tostring(r.NumericalValue),nil,
                r.CurrentAddress,r.CurrentAddress+4,'',fsmAligned,'4',false,true,false,false)
              scan.waitTillDone()
              found.initialize()
              assert(found.Address[0]==hits[index] and found.BitStart[0]==0)
              assert(tonumber(found.Value[0])==r.NumericalValue)
              found.destroy()
              scan.destroy()
              hits.destroy()
              print(bytes,r.NumericalValue)
            end
            copy.delete()
            assert(AddressList.Count==0)
          </LuaScript></CheatTable>"#.into()).unwrap();
        let run = table.run_lua_with_image(None, Some(&image)).unwrap();
        assert_eq!(run.output.len(), 4);
        for ((name, value), line) in RESOURCES.iter().zip(player.values).zip(run.output) {
            let expected = value.to_le_bytes().map(|b| format!("{b:02X}")).join(" ");
            assert_eq!(line, format!("{expected}\t{}", value as u32));
            println!("{name}: {line}");
        }
    }

    #[test]
    #[ignore = "Requires DOM6_PID with a single human player. Allows up to 3072 MiB of numeric snapshot data."]
    fn verify_unknown_gold() {
        let (monitor, player, session) = live_game();
        let start = std::time::Instant::now();
        let initial = session
            .scan(None, Filter::Unknown(Kind::I32), &Progress::default(), 3072)
            .unwrap();
        println!(
            "Initial scan: {} candidates, {} skipped bytes, {:.2?}",
            initial.count(),
            initial.skipped_bytes,
            start.elapsed()
        );
        let next = std::time::Instant::now();
        let gold = player.values[0];
        let result = session
            .run(
                Some(&initial),
                Filter::exact(Kind::I32, &gold.to_string()).unwrap(),
                &Progress::default(),
            )
            .unwrap();
        assert_eq!(
            result
                .hits()
                .iter()
                .filter(|h| monitor.resource_at(&player, h.address) == Some("Gold"))
                .count(),
            1
        );
        println!("Gold: {} matches in {:.2?}", result.count(), next.elapsed());
        if let Ok(status) = std::fs::read_to_string("/proc/self/status")
            && let Some(peak) = status.lines().find(|line| line.starts_with("VmHWM:"))
        {
            println!("{peak}");
        }
    }

    #[test]
    #[ignore = "Requires DOM6_PID with a single human player and nonzero gold."]
    fn verify_unaligned_gold_interval() {
        let (monitor, player, session) = live_game();
        let gold = player.values[0];
        assert!(gold > 1);
        let start = std::time::Instant::now();
        let bounds = Filter::between(
            Kind::I32,
            &gold.saturating_sub(1).to_string(),
            &gold.saturating_add(1).to_string(),
        )
        .unwrap();
        let first = session
            .scan(
                None,
                bounds,
                &Progress::default(),
                crate::scan::ScanOptions {
                    limit_mib: 512,
                    unaligned: true,
                },
            )
            .unwrap();
        assert!(first.unaligned());
        let next = session
            .run(
                Some(&first),
                Filter::exact(Kind::I32, &gold.to_string()).unwrap(),
                &Progress::default(),
            )
            .unwrap();
        assert!(next.unaligned());
        assert_eq!(
            next.hits()
                .iter()
                .filter(|h| monitor.resource_at(&player, h.address) == Some("Gold"))
                .count(),
            1
        );
        println!(
            "Gold {gold}, {} interval matches, {} exact matches in {:.2?}",
            first.count(),
            next.count(),
            start.elapsed()
        );
    }

    #[test]
    #[ignore = "Requires DOM6_PID and an open single-human game with nonzero resources"]
    fn verify_independent_numeric_scans() {
        let (monitor, player, session) = live_game();
        let mut records = Vec::new();
        for (index, resource) in RESOURCES.iter().enumerate() {
            let value = player.values[index];
            assert_ne!(value, 0, "Use a game with nonzero resources");
            let start = std::time::Instant::now();
            let found = session
                .run(
                    None,
                    Filter::exact(Kind::I32, &value.to_string()).unwrap(),
                    &Progress::default(),
                )
                .unwrap();
            let elapsed = start.elapsed();
            let check = monitor.base + NATIONS_RVA + STRIDE * u64::from(player.id) + OFFSETS[index];
            assert!(found.hits().iter().any(|hit| hit.address == check));
            assert_eq!(
                found
                    .hits()
                    .iter()
                    .filter(|hit| monitor.resource_at(&player, hit.address) == Some(*resource))
                    .count(),
                1
            );
            let pos = found
                .hits()
                .iter()
                .position(|h| h.address == check)
                .unwrap();
            records.push(found.record(pos, (*resource).to_string()).unwrap());
            let refined = session
                .run(Some(&found), Filter::Unchanged, &Progress::default())
                .unwrap();
            assert!(refined.hits().iter().any(|hit| hit.address == check));
            println!(
                "{resource} = {value}, {} matches in {elapsed:.2?}, {} unchanged, {} unreadable bytes",
                found.hits().len(),
                refined.hits().len(),
                found.skipped_bytes
            );
        }

        let mut table = crate::Table::empty();
        table.append(records).unwrap();
        let table = crate::Table::parse(table.to_xml().unwrap()).unwrap();
        let watched: Vec<_> = table
            .entries
            .iter()
            .map(|e| e.direct_address().unwrap())
            .collect();
        let observed = session.sample(&watched).unwrap();
        assert_eq!(observed, player.values.map(|v| Some(v.to_string())));
        println!("Verified all four live values after CT round trip");
    }

    #[test]
    fn mapped_image_with_spaces_and_unrelated_regions() {
        let maps = "1000-2000 r--p 00000000 08:02 45 /other/dom6_amd64\n3000-7000 r-xp 00001000 08:02 67 /Games/Dominions 6/dom6_amd64\n2000-3000 r--p 00000000 08:02 67 /Games/Dominions 6/dom6_amd64";
        assert_eq!(image_base(maps, 67), Some(0x2000));
        assert_eq!(image_base(maps, 99), None);
    }

    #[test]
    fn rejects_other_builds() {
        let file = tempfile().unwrap();
        file.set_len(4096).unwrap();
        assert!(Monitor::new(file, 0).is_err());
    }

    #[test]
    fn follows_multiple_humans_changes_and_exit() {
        // Sparse fixture. Only the relevant fields occupy disk blocks.
        let file = tempfile().unwrap();
        file.set_len(NATIONS_RVA + u64::from(NATIONS) * STRIDE)
            .unwrap();
        file.write_all_at(&BUILD_ID, BUILD_ID_RVA).unwrap();
        let monitor = Monitor::new(file.try_clone().unwrap(), 0).unwrap();
        assert!(monitor.sample().unwrap().is_empty());
        for id in [3_u64, 499] {
            let start = NATIONS_RVA + id * STRIDE;
            file.write_all_at(&1_i16.to_le_bytes(), start + 16).unwrap();
            for (i, v) in [(0, 75_432_i32), (0xf04, 40), (0xf08, 99), (0xf24, 17)] {
                file.write_all_at(&v.to_le_bytes(), start + i).unwrap();
            }
        }
        let players = monitor.sample().unwrap();
        assert_eq!(players.len(), 2);
        assert_eq!(
            players[0],
            Nation {
                id: 3,
                values: [75_432, 40, 99, 17]
            }
        );
        assert_eq!(players[1].id, 499);
        assert_eq!(
            monitor.resource_at(&players[0], NATIONS_RVA + 3 * STRIDE),
            Some("Gold")
        );
        assert_eq!(
            monitor.resource_at(&players[1], NATIONS_RVA + 3 * STRIDE),
            None
        );
        assert_eq!(players[0].value_for("dp6_nation+F24"), Some(17));
        assert_eq!(players[0].value_for("dp6_nation+F28"), None);
        assert_eq!(players[0].value_for("another_symbol"), None);
        file.write_all_at(&12_i32.to_le_bytes(), NATIONS_RVA + 3 * STRIDE)
            .unwrap();
        assert_eq!(monitor.sample().unwrap()[0].values[0], 12);
        file.set_len(0).unwrap();
        assert!(monitor.sample().is_err());
    }
}
