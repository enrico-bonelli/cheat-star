//! Bounded, per-VM buffers. A stream token encodes a slot and an offset,
//! never a host pointer. Retired slots are not reused during the run.
use mlua::{Error, UserData, UserDataMethods};

const FIRST: u64 = 0x4000_0000_0000_0000;
const STRIDE: u64 = 1 << 32;
const MAX_STREAM: usize = 2 * 1024 * 1024;
const MAX_TOTAL: usize = 8 * 1024 * 1024;
const MAX_TRANSFER: usize = 1024 * 1024;

#[derive(Default)]
pub(super) struct Streams {
    slots: Vec<Option<Vec<u8>>>,
    total: usize,
    traffic: usize,
}

impl Streams {
    fn locate(&self, token: u64) -> Option<(usize, usize)> {
        let n = token.checked_sub(FIRST)?;
        let slot = usize::try_from(n / STRIDE).ok()?;
        let offset = (n % STRIDE) as usize;
        self.slots
            .get(slot)?
            .as_ref()
            .filter(|v| offset <= v.len())?;
        Some((slot, offset))
    }

    fn charge(&mut self, n: usize) -> mlua::Result<()> {
        if n > MAX_TRANSFER || self.traffic + n > 64 * 1024 * 1024 {
            return Err(Error::runtime("Stream transfer limit exceeded"));
        }
        self.traffic += n;
        Ok(())
    }

    fn resize(&mut self, slot: usize, n: usize) -> mlua::Result<()> {
        let data = self.slots[slot].as_mut().expect("checked live stream");
        let other = self.total - data.len();
        if n > MAX_STREAM || other + n > MAX_TOTAL {
            return Err(Error::runtime("Stream size limit exceeded"));
        }
        if n > data.len() {
            let growth = n - data.len();
            if self.traffic + growth > 64 * 1024 * 1024 {
                return Err(Error::runtime("Stream transfer limit exceeded"));
            }
            self.traffic += growth;
        }
        data.resize(n, 0);
        if n < data.capacity() / 2 {
            data.shrink_to_fit();
        }
        self.total = other + n;
        Ok(())
    }
}

impl UserData for Streams {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method_mut("allocate", |_, s, (): ()| {
            if s.slots.len() >= 256 {
                return Err(Error::runtime("Stream creation limit exceeded"));
            }
            let token = FIRST + STRIDE * s.slots.len() as u64;
            s.slots.push(Some(Vec::new()));
            Ok(token)
        });
        methods.add_method_mut("destroy", |_, s, token: u64| {
            if let Some((slot, 0)) = s.locate(token) {
                s.total -= s.slots[slot].take().unwrap().len();
            }
            Ok(())
        });
        methods.add_method_mut("resize", |_, s, (token, n): (u64, usize)| {
            let Some((slot, 0)) = s.locate(token) else {
                return Err(Error::runtime("Invalid stream"));
            };
            s.resize(slot, n)
        });
        methods.add_method_mut("read", |lua, s, (token, n): (u64, usize)| {
            let Some((slot, start)) = s.locate(token) else {
                return Ok(None);
            };
            s.charge(n)?;
            let data = s.slots[slot].as_ref().unwrap();
            data.get(start..start + n)
                .map(|bytes| lua.create_string(bytes))
                .transpose()
        });
        methods.add_method_mut(
            "write",
            |_, s, (token, bytes, grow): (u64, mlua::String, bool)| {
                let Some((slot, start)) = s.locate(token) else {
                    return Ok(false);
                };
                s.charge(bytes.as_bytes().len())?;
                let end = start + bytes.as_bytes().len();
                if end > s.slots[slot].as_ref().unwrap().len() {
                    if !grow {
                        return Ok(false);
                    }
                    s.resize(slot, end)?;
                }
                s.slots[slot].as_mut().unwrap()[start..end].copy_from_slice(&bytes.as_bytes());
                Ok(true)
            },
        );
    }
}
