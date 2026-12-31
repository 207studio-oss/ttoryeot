use std::borrow::Cow;
use std::io::{Cursor, Write};

use cfb::CompoundFile;

use hwp_model::report::Fatal;

pub type Container<'a> = CompoundFile<Cursor<Cow<'a, [u8]>>>;

const MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
const HEADER_LEN: usize = 512;
const DIFAT_IN_HEADER: usize = 109;
const ENTRY_LEN: usize = 128;
const END_OF_CHAIN: u32 = 0xFFFF_FFFE;
const FREE: u32 = 0xFFFF_FFFF;
const NO_ENTRY: u32 = 0xFFFF_FFFF;
const STORAGE: u8 = 1;
const STREAM: u8 = 2;
const MAX_STORAGE_DEPTH: usize = 8;

pub fn open(bytes: &[u8]) -> Result<Container<'_>, Fatal> {
    if let Ok(file) = cfb::OpenOptions::new().open_with(Cursor::new(Cow::Borrowed(bytes))) {
        if file.walk().any(|entry| {
            entry.is_storage() && entry.path().components().count() > MAX_STORAGE_DEPTH + 1
        }) {
            return Err(Fatal::CorruptDocument(format!(
                "storages nest deeper than {MAX_STORAGE_DEPTH}"
            )));
        }
        return Ok(file);
    }
    let rebuilt = read_streams(bytes)
        .and_then(|streams| write_standard(&streams))
        .ok_or(Fatal::NotHwp)?;
    cfb::OpenOptions::new()
        .open_with(Cursor::new(Cow::Owned(rebuilt)))
        .map_err(|_| Fatal::NotHwp)
}

struct Raw<'a> {
    bytes: &'a [u8],
    sector_len: usize,
    sectors: usize,
    fat: Vec<u32>,
}

impl Raw<'_> {
    fn sector(&self, id: u32) -> Option<&[u8]> {
        let start = (id as usize).checked_add(1)?.checked_mul(self.sector_len)?;
        self.bytes.get(start..start.checked_add(self.sector_len)?)
    }

    fn chain(&self, start: u32) -> Option<Vec<u8>> {
        let mut data = Vec::new();
        for id in chain(start, &self.fat, self.sectors)? {
            data.extend_from_slice(self.sector(id)?);
        }
        Some(data)
    }
}

fn chain(start: u32, table: &[u32], sectors: usize) -> Option<Vec<u32>> {
    let limit = table.len().min(sectors);
    let mut ids = Vec::new();
    let mut id = start;
    while id != END_OF_CHAIN {
        if ids.len() >= limit {
            return None;
        }
        ids.push(id);
        id = *table.get(id as usize)?;
    }
    Some(ids)
}

fn words(data: &[u8]) -> impl Iterator<Item = u32> + '_ {
    data.as_chunks::<4>()
        .0
        .iter()
        .map(|word| u32::from_le_bytes(*word))
}

fn read_streams(bytes: &[u8]) -> Option<Vec<(String, Vec<u8>)>> {
    let header = bytes.get(..HEADER_LEN)?;
    if header[..8] != MAGIC {
        return None;
    }
    let u16_at = |offset: usize| u16::from_le_bytes([header[offset], header[offset + 1]]);
    let u32_at = |offset: usize| {
        u32::from_le_bytes([
            header[offset],
            header[offset + 1],
            header[offset + 2],
            header[offset + 3],
        ])
    };
    let major = u16_at(26);
    let sector_shift = u16_at(30);
    let mini_shift = u16_at(32);
    if !matches!((major, sector_shift), (3, 9) | (4, 12)) || mini_shift != 6 {
        return None;
    }
    let sector_len = 1usize << sector_shift;
    let mut raw = Raw {
        bytes,
        sector_len,
        sectors: (bytes.len() / sector_len).saturating_sub(1),
        fat: Vec::new(),
    };

    let mut fat_sectors: Vec<u32> = words(&header[76..76 + DIFAT_IN_HEADER * 4]).collect();
    let mut difat = u32_at(68);
    let sector_count = bytes.len() / sector_len;
    for _ in 0..(u32_at(72) as usize).min(sector_count) {
        let sector = raw.sector(difat)?;
        let (entries, next) = sector.split_at(sector_len - 4);
        fat_sectors.extend(words(entries));
        difat = words(next).next()?;
    }
    let fat_count = (u32_at(44) as usize).min(raw.sectors);
    let mut listed = vec![false; raw.sectors];
    for id in fat_sectors
        .into_iter()
        .filter(|id| *id != FREE)
        .take(fat_count)
    {
        if std::mem::replace(listed.get_mut(id as usize)?, true) {
            return None;
        }
        let fat: Vec<u32> = words(raw.sector(id)?).collect();
        raw.fat.extend(fat);
    }

    let directory = raw.chain(u32_at(48))?;
    let entries = directory.as_chunks::<ENTRY_LEN>().0;
    let root = entries.first()?;
    let cutoff = u64::from(u32_at(56));
    let mini_stream = raw.chain(entry_u32(root, 116))?;
    let mini_fat: Vec<u32> = match u32_at(64) {
        0 => Vec::new(),
        _ => words(&raw.chain(u32_at(60))?).collect(),
    };
    let mini_len = 1usize << mini_shift;

    let mut streams = Vec::new();
    let mut total = 0usize;
    let linked = |id: u32| (id != NO_ENTRY).then_some(id);
    let mut pending: Vec<(u32, String, usize)> = linked(entry_u32(root, 76))
        .map(|id| (id, String::new(), 0))
        .into_iter()
        .collect();
    let mut visited = vec![false; entries.len()];
    while let Some((index, parent, depth)) = pending.pop() {
        let entry = entries.get(index as usize)?;
        if std::mem::replace(visited.get_mut(index as usize)?, true) {
            return None;
        }
        for sibling in [68, 72]
            .into_iter()
            .filter_map(|offset| linked(entry_u32(entry, offset)))
        {
            pending.push((sibling, parent.clone(), depth));
        }
        let name = entry_name(entry)?;
        let path = if parent.is_empty() {
            name
        } else {
            format!("{parent}/{name}")
        };
        let size = match major {
            3 => u64::from(entry_u32(entry, 120)),
            _ => u64::from_le_bytes(entry[120..128].try_into().ok()?),
        };
        let start = entry_u32(entry, 116);
        match entry[66] {
            STORAGE => {
                if depth == MAX_STORAGE_DEPTH {
                    return None;
                }
                pending.extend(linked(entry_u32(entry, 76)).map(|id| (id, path, depth + 1)));
            }
            STREAM => {
                let mini = size < cutoff;
                let size = usize::try_from(size).ok()?;
                total = total.checked_add(size)?;
                if total > bytes.len() {
                    return None;
                }
                let (table, unit, available) = if mini {
                    (&mini_fat, mini_len, mini_stream.len() / mini_len)
                } else {
                    (&raw.fat, sector_len, raw.sectors)
                };
                let needed = size.div_ceil(unit);
                let ids = chain(start, table, available)?;
                if ids.len() < needed {
                    return None;
                }
                let sector_slice = |id: u32| -> Option<&[u8]> {
                    if mini {
                        let offset = (id as usize).checked_mul(unit)?;
                        mini_stream.get(offset..offset.checked_add(unit)?)
                    } else {
                        raw.sector(id)
                    }
                };
                for &slack in &ids[needed..] {
                    if sector_slice(slack)?.iter().any(|&byte| byte != 0) {
                        return None;
                    }
                }
                let mut data = Vec::with_capacity(size);
                for &id in &ids[..needed] {
                    let sector = sector_slice(id)?;
                    data.extend_from_slice(&sector[..unit.min(size - data.len())]);
                }
                streams.push((path, data));
            }
            _ => {}
        }
    }
    Some(streams)
}

fn entry_u32(entry: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        entry[offset],
        entry[offset + 1],
        entry[offset + 2],
        entry[offset + 3],
    ])
}

fn entry_name(entry: &[u8]) -> Option<String> {
    let len = usize::from(u16::from_le_bytes([entry[64], entry[65]]));
    let units = entry.get(..len.checked_sub(2)?)?;
    let units = units
        .as_chunks::<2>()
        .0
        .iter()
        .map(|unit| u16::from_le_bytes(*unit));
    char::decode_utf16(units)
        .collect::<Result<String, _>>()
        .ok()
}

pub(crate) fn write_standard(streams: &[(String, Vec<u8>)]) -> Option<Vec<u8>> {
    let mut file = cfb::OpenOptions::new()
        .create_with(Cursor::new(Vec::new()))
        .ok()?;
    for (path, data) in streams {
        let path = format!("/{path}");
        if let Some((parent, _)) = path
            .rsplit_once('/')
            .filter(|(parent, _)| !parent.is_empty())
        {
            file.create_storage_all(parent).ok()?;
        }
        file.create_stream(&path).ok()?.write_all(data).ok()?;
    }
    file.flush().ok()?;
    Some(file.into_inner().into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_rejects_chains_longer_or_shorter_than_declared() {
        for (size, smaller, larger) in [(3969, 1u64, 4033u64), (4097, 4096, 8193)] {
            let streams = vec![("Payload".to_string(), vec![7; size])];
            let mut bytes = write_standard(&streams).expect("container");
            assert_eq!(read_streams(&bytes), Some(streams));
            let name: Vec<_> = "Payload"
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect();
            let offset = bytes
                .as_chunks::<ENTRY_LEN>()
                .0
                .iter()
                .position(|entry| entry.starts_with(&name))
                .expect("stream entry")
                * ENTRY_LEN
                + 120;
            for declared in [smaller, larger] {
                bytes[offset..offset + 8].copy_from_slice(&declared.to_le_bytes());
                assert!(
                    read_streams(&bytes).is_none(),
                    "{size} declared as {declared}"
                );
            }
        }
    }

    #[test]
    fn chain_is_no_longer_than_the_sectors_it_can_visit() {
        let table = [1, 2, END_OF_CHAIN, FREE];
        assert_eq!(chain(0, &table, 4), Some(vec![0, 1, 2]));
        assert_eq!(chain(0, &table, 2), None);
        let cyclic = [1, 2, 1, FREE];
        assert_eq!(chain(0, &cyclic, 4), None);
        assert_eq!(chain(9, &table, 4), None);
    }

    fn repeated_fat_sector(repeat: u32) -> Vec<u8> {
        let mut file = vec![0u8; HEADER_LEN * 3];
        file[..8].copy_from_slice(&MAGIC);
        file[26..28].copy_from_slice(&3u16.to_le_bytes());
        file[30..32].copy_from_slice(&9u16.to_le_bytes());
        file[32..34].copy_from_slice(&6u16.to_le_bytes());
        file[44..48].copy_from_slice(&repeat.to_le_bytes());
        file[48..52].copy_from_slice(&1u32.to_le_bytes());
        file[60..64].copy_from_slice(&END_OF_CHAIN.to_le_bytes());
        file[68..72].copy_from_slice(&END_OF_CHAIN.to_le_bytes());
        for slot in 0..DIFAT_IN_HEADER {
            let id = if (slot as u32) < repeat { 0 } else { FREE };
            file[76 + slot * 4..80 + slot * 4].copy_from_slice(&id.to_le_bytes());
        }
        let fat = HEADER_LEN;
        file[fat..fat + HEADER_LEN].fill(0xFF);
        file[fat..fat + 4].copy_from_slice(&0xFFFF_FFFDu32.to_le_bytes());
        file[fat + 4..fat + 8].copy_from_slice(&END_OF_CHAIN.to_le_bytes());
        let root = HEADER_LEN * 2;
        for (index, unit) in "Root Entry".encode_utf16().chain([0]).enumerate() {
            file[root + index * 2..root + index * 2 + 2].copy_from_slice(&unit.to_le_bytes());
        }
        file[root + 64..root + 66].copy_from_slice(&22u16.to_le_bytes());
        file[root + 66] = 5;
        for offset in [68, 72, 76] {
            file[root + offset..root + offset + 4].copy_from_slice(&FREE.to_le_bytes());
        }
        file[root + 116..root + 120].copy_from_slice(&END_OF_CHAIN.to_le_bytes());
        file
    }

    fn nested_storages(depth: usize) -> Vec<u8> {
        let mut file = cfb::CompoundFile::create(Cursor::new(Vec::new())).expect("container");
        let path = "/s".repeat(depth);
        file.create_storage_all(&path).expect("storages");
        file.create_stream(format!("{path}/leaf")).expect("stream");
        file.flush().expect("flush");
        file.into_inner().into_inner()
    }

    #[test]
    fn storages_nested_past_the_limit_are_rejected() {
        let allowed = nested_storages(MAX_STORAGE_DEPTH);
        assert!(open(&allowed).is_ok());
        assert_eq!(read_streams(&allowed).map(|streams| streams.len()), Some(1));
        for depth in [MAX_STORAGE_DEPTH + 1, 1_000] {
            let bytes = nested_storages(depth);
            assert_eq!(
                open(&bytes).err().map(|fatal| fatal.kind()),
                Some("CorruptDocument")
            );
            assert_eq!(read_streams(&bytes), None);
        }
    }

    #[test]
    fn a_fat_sector_listed_twice_is_rejected() {
        assert_eq!(read_streams(&repeated_fat_sector(1)), Some(Vec::new()));
        assert_eq!(read_streams(&repeated_fat_sector(2)), None);
        assert_eq!(read_streams(&repeated_fat_sector(109)), None);
    }
}
