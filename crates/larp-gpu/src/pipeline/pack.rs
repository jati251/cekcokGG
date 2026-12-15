//! Sharded append-only packfiles for compiled host pipeline blobs.
//!
//! Replaces tens of thousands of individual NTFS files + temp-file renames
//! with 16 sharded append-only packfiles (`pack-00.bin`..`pack-0f.bin`) inside
//! the blobs folder, while remaining 100% backward-compatible with legacy
//! loose files (`blobs/00..ff/<hash>`) on read.
//!
//! Record layout (48-byte fixed header followed by raw blob payload):
//! - `[0..8]`   : `MAGIC` (`b"VICPKR01"`)
//! - `[8..24]`  : 16-byte pipeline blob key (32 hex digits)
//! - `[24..32]` : `payload_len` (`u64`, little-endian)
//! - `[32..48]` : first 16 bytes of `blake3::hash(payload)`
//! - `[48..]`   : `payload` bytes
//!
//! Crash safety: startup scans headers sequentially (seeking over payloads)
//! and stops at the first truncated/corrupt tail record. The first append
//! truncates the shard to `valid_end` before writing. Later records for the
//! same key override earlier ones in the in-memory index.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

pub(super) const SHARDS: usize = 16;
const MAGIC: &[u8; 8] = b"VICPKR01";
pub(super) const RECORD_HEADER: usize = 8 + 16 + 8 + 16;

#[derive(Clone, Copy, Debug)]
struct PackEntry {
    payload_offset: u64,
    payload_len: u64,
    payload_hash: [u8; 16],
}

pub(super) enum PackRead {
    Found(Arc<[u8]>),
    Absent,
    Damaged,
}

struct PackWriter {
    file: File,
    pos: u64,
}

struct PackShard {
    path: PathBuf,
    entries: RwLock<HashMap<[u8; 16], PackEntry>>,
    /// Separate read-only handle so concurrent positioned reads never contend
    /// with the per-shard append writer.
    reader: RwLock<Option<Arc<File>>>,
    writer: Mutex<Option<PackWriter>>,
    valid_end: AtomicU64,
}

pub(super) struct PackStore {
    shards: [PackShard; SHARDS],
}

fn shard_index(key: &[u8; 16]) -> usize {
    usize::from(key[0] & 0x0f)
}

fn pack_path(dir: &Path, shard: usize) -> PathBuf {
    dir.join(format!("pack-{shard:02x}.bin"))
}

fn read_exact_at(file: &File, mut offset: u64, mut buf: &mut [u8]) -> io::Result<()> {
    while !buf.is_empty() {
        #[cfg(windows)]
        let n = {
            use std::os::windows::fs::FileExt;
            file.seek_read(buf, offset)?
        };
        #[cfg(unix)]
        let n = {
            use std::os::unix::fs::FileExt;
            file.read_at(buf, offset)?
        };
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "unexpected EOF reading packfile record",
            ));
        }
        offset += n as u64;
        buf = &mut buf[n..];
    }
    Ok(())
}

/// Minimum shard file size (4 MiB) before startup compaction reclaims dead
/// bytes from overwritten or truncated records.
const COMPACT_MIN_BYTES: u64 = 4 << 20;

fn scan_shard_with_min(
    path: &Path,
    compact_min_bytes: u64,
) -> (HashMap<[u8; 16], PackEntry>, Option<Arc<File>>, u64) {
    let mut entries = HashMap::new();
    let Ok(mut file) = File::open(path) else {
        return (entries, None, 0);
    };
    let Ok(meta) = file.metadata() else {
        return (entries, None, 0);
    };
    let file_len = meta.len();
    let mut pos: u64 = 0;
    let mut hdr = [0u8; RECORD_HEADER];
    while pos + (RECORD_HEADER as u64) <= file_len {
        if file.read_exact(&mut hdr).is_err() {
            break;
        }
        if &hdr[..8] != MAGIC {
            break;
        }
        let mut key = [0u8; 16];
        key.copy_from_slice(&hdr[8..24]);
        let payload_len = u64::from_le_bytes(hdr[24..32].try_into().unwrap());
        let mut payload_hash = [0u8; 16];
        payload_hash.copy_from_slice(&hdr[32..48]);
        let payload_offset = pos + (RECORD_HEADER as u64);
        let Some(next_pos) = payload_offset.checked_add(payload_len) else {
            break;
        };
        if payload_len == 0 || next_pos > file_len {
            break;
        }
        if file.seek(SeekFrom::Start(next_pos)).is_err() {
            break;
        }
        entries.insert(
            key,
            PackEntry {
                payload_offset,
                payload_len,
                payload_hash,
            },
        );
        pos = next_pos;
    }

    // Reclaim dead space (overwritten records or truncated tail) when > 25% of
    // the shard file is dead and the file is large enough to be worth rewriting.
    let live_bytes: u64 = entries
        .values()
        .map(|e| (RECORD_HEADER as u64).saturating_add(e.payload_len))
        .sum();
    let dead_bytes = file_len.saturating_sub(live_bytes);
    if file_len >= compact_min_bytes && dead_bytes.saturating_mul(4) > file_len {
        if let Some((compacted_entries, compacted_pos)) = compact_shard(path, file, &entries) {
            let reader = File::open(path).ok().map(Arc::new);
            tracing::info!(
                path = %path.display(),
                before_bytes = file_len,
                after_bytes = compacted_pos,
                entries = compacted_entries.len(),
                "pipeline packfiles: compacted shard with >25% dead bytes"
            );
            return (compacted_entries, reader, compacted_pos);
        }
        let reader = File::open(path).ok().map(Arc::new);
        return (entries, reader, pos);
    }

    drop(file);
    let reader = File::open(path).ok().map(Arc::new);
    (entries, reader, pos)
}

fn compact_shard(
    path: &Path,
    src: File,
    entries: &HashMap<[u8; 16], PackEntry>,
) -> Option<(HashMap<[u8; 16], PackEntry>, u64)> {
    let tmp = path.with_file_name(format!(
        "{}.{}.compact.tmp",
        path.file_name()?.to_string_lossy(),
        std::process::id()
    ));
    let mut ordered: Vec<([u8; 16], PackEntry)> = entries.iter().map(|(&k, &e)| (k, e)).collect();
    ordered.sort_unstable_by_key(|(_, e)| e.payload_offset);

    let mut new_entries = HashMap::with_capacity(ordered.len());
    let mut new_pos = 0u64;
    let write_res: io::Result<()> = (|| {
        let mut out = File::create(&tmp)?;
        let mut payload = Vec::new();
        let mut hdr = [0u8; RECORD_HEADER];
        for (key, entry) in ordered {
            let Ok(len) = usize::try_from(entry.payload_len) else {
                continue;
            };
            payload.resize(len, 0);
            read_exact_at(&src, entry.payload_offset, &mut payload)?;
            if blake3::hash(&payload).as_bytes()[..16] != entry.payload_hash {
                continue;
            }
            hdr[0..8].copy_from_slice(MAGIC);
            hdr[8..24].copy_from_slice(&key);
            hdr[24..32].copy_from_slice(&entry.payload_len.to_le_bytes());
            hdr[32..48].copy_from_slice(&entry.payload_hash);
            out.write_all(&hdr)?;
            out.write_all(&payload)?;
            let payload_offset = new_pos + (RECORD_HEADER as u64);
            new_pos = payload_offset + entry.payload_len;
            new_entries.insert(
                key,
                PackEntry {
                    payload_offset,
                    payload_len: entry.payload_len,
                    payload_hash: entry.payload_hash,
                },
            );
        }
        out.sync_data()?;
        Ok(())
    })();

    // Close source handle before replacing `path` on Windows.
    drop(src);

    if let Err(e) = write_res {
        tracing::warn!(error = %e, path = %path.display(), "pipeline packfiles: shard compaction write failed");
        let _ = std::fs::remove_file(&tmp);
        return None;
    }

    if let Err(e) = std::fs::rename(&tmp, path) {
        tracing::warn!(error = %e, path = %path.display(), "pipeline packfiles: shard compaction rename failed");
        let _ = std::fs::remove_file(&tmp);
        return None;
    }

    Some((new_entries, new_pos))
}

fn scan_shard(path: &Path) -> (HashMap<[u8; 16], PackEntry>, Option<Arc<File>>, u64) {
    scan_shard_with_min(path, COMPACT_MIN_BYTES)
}

impl PackStore {
    pub(super) fn open(dir: &Path) -> Self {
        let mut results: [Option<(PathBuf, HashMap<[u8; 16], PackEntry>, Option<Arc<File>>, u64)>; SHARDS] =
            std::array::from_fn(|_| None);
        let next = AtomicUsize::new(0);
        let slots: Vec<Mutex<Option<(PathBuf, HashMap<[u8; 16], PackEntry>, Option<Arc<File>>, u64)>>> =
            (0..SHARDS).map(|_| Mutex::new(None)).collect();
        let scan_worker = || {
            loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                if i >= SHARDS {
                    break;
                }
                let path = pack_path(dir, i);
                let (entries, reader, valid_end) = scan_shard(&path);
                *slots[i].lock().unwrap_or_else(|e| e.into_inner()) =
                    Some((path, entries, reader, valid_end));
            }
        };
        std::thread::scope(|scope| {
            for _ in 1..SHARDS.min(8) {
                let _ = std::thread::Builder::new().spawn_scoped(scope, scan_worker);
            }
            scan_worker();
        });
        for (i, slot) in slots.into_iter().enumerate() {
            results[i] = slot.into_inner().unwrap_or_else(|e| e.into_inner());
        }
        let mut total_entries = 0usize;
        let shards = std::array::from_fn(|i| {
            let (path, entries, reader, valid_end) =
                results[i].take().expect("every shard scanned");
            total_entries += entries.len();
            PackShard {
                path,
                entries: RwLock::new(entries),
                reader: RwLock::new(reader),
                writer: Mutex::new(None),
                valid_end: AtomicU64::new(valid_end),
            }
        });
        if total_entries > 0 {
            tracing::debug!(
                entries = total_entries,
                shards = SHARDS,
                "pipeline packfiles: indexed cached blobs"
            );
        }
        Self { shards }
    }

    pub(super) fn contains(&self, key: &[u8; 16]) -> bool {
        self.shards[shard_index(key)]
            .entries
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(key)
    }

    pub(super) fn remove(&self, key: &[u8; 16]) {
        self.shards[shard_index(key)]
            .entries
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(key);
    }

    pub(super) fn read(&self, key: &[u8; 16]) -> PackRead {
        let shard = &self.shards[shard_index(key)];
        let entry = match shard
            .entries
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(key)
            .copied()
        {
            Some(e) => e,
            None => return PackRead::Absent,
        };
        let reader = shard
            .reader
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let Some(file) = reader else {
            return PackRead::Absent;
        };
        let Ok(len) = usize::try_from(entry.payload_len) else {
            return PackRead::Damaged;
        };
        let mut buf = vec![0u8; len];
        if read_exact_at(&file, entry.payload_offset, &mut buf).is_err() {
            shard
                .entries
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .remove(key);
            return PackRead::Damaged;
        }
        if blake3::hash(&buf).as_bytes()[..16] != entry.payload_hash {
            shard
                .entries
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .remove(key);
            return PackRead::Damaged;
        }
        PackRead::Found(Arc::from(buf))
    }

    /// Appends `blob` under `key` into its shard packfile.
    /// Returns `Ok(true)` if written, `Ok(false)` if already present and `!replace`.
    pub(super) fn append(&self, key: [u8; 16], blob: &[u8], replace: bool) -> io::Result<bool> {
        if blob.is_empty() {
            return Ok(false);
        }
        let shard = &self.shards[shard_index(&key)];
        if !replace && self.contains(&key) {
            return Ok(false);
        }
        let mut writer_guard = shard.writer.lock().unwrap_or_else(|e| e.into_inner());
        if !replace && self.contains(&key) {
            return Ok(false);
        }
        let writer = match writer_guard.as_mut() {
            Some(w) => w,
            None => {
                if let Some(parent) = shard.path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let mut file = OpenOptions::new()
                    .create(true)
                    .truncate(false)
                    .write(true)
                    .open(&shard.path)?;
                let pos = shard.valid_end.load(Ordering::Acquire);
                file.set_len(pos)?;
                file.seek(SeekFrom::Start(pos))?;
                // Ensure a read-only handle exists for concurrent `seek_read`s.
                let mut reader_guard = shard.reader.write().unwrap_or_else(|e| e.into_inner());
                if reader_guard.is_none() {
                    *reader_guard = Some(Arc::new(File::open(&shard.path)?));
                }
                drop(reader_guard);
                writer_guard.insert(PackWriter { file, pos })
            }
        };

        let mut payload_hash = [0u8; 16];
        payload_hash.copy_from_slice(&blake3::hash(blob).as_bytes()[..16]);
        let payload_len = blob.len() as u64;
        let payload_offset = writer.pos + (RECORD_HEADER as u64);

        thread_local! {
            static PACK_WRITE_BUF: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
        }
        PACK_WRITE_BUF.with(|buf| {
            let mut buf = buf.borrow_mut();
            buf.clear();
            buf.reserve(RECORD_HEADER + blob.len());
            buf.extend_from_slice(MAGIC);
            buf.extend_from_slice(&key);
            buf.extend_from_slice(&payload_len.to_le_bytes());
            buf.extend_from_slice(&payload_hash);
            buf.extend_from_slice(blob);
            let res = writer.file.write_all(&buf);
            buf.clear();
            if buf.capacity() > (4 << 20) {
                buf.shrink_to(1 << 20);
            }
            res
        })?;

        writer.pos = payload_offset + payload_len;
        shard.valid_end.store(writer.pos, Ordering::Release);
        shard
            .entries
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(
                key,
                PackEntry {
                    payload_offset,
                    payload_len,
                    payload_hash,
                },
            );
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let nonce = std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_nanos();
        let dir = std::env::temp_dir().join(format!("larp-pack-{tag}-{}-{nonce}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn pack_store_round_trip_replace_and_reopen() {
        let dir = temp_dir("roundtrip");
        let k1 = [0x11u8; 16];
        let k2 = [0x22u8; 16];
        {
            let store = PackStore::open(&dir);
            assert!(!store.contains(&k1));
            assert!(store.append(k1, b"first blob payload", false).unwrap());
            assert!(!store.append(k1, b"ignored duplicate", false).unwrap());
            assert!(store.append(k2, b"second blob payload", false).unwrap());
            assert!(store.append(k1, b"replaced blob payload", true).unwrap());

            assert!(store.contains(&k1));
            assert!(store.contains(&k2));
            match store.read(&k1) {
                PackRead::Found(b) => assert_eq!(&*b, b"replaced blob payload"),
                _ => panic!("expected replaced payload"),
            }
            match store.read(&k2) {
                PackRead::Found(b) => assert_eq!(&*b, b"second blob payload"),
                _ => panic!("expected second payload"),
            }
        }
        // Reopen from disk: latest record wins and both survive restart.
        let reopened = PackStore::open(&dir);
        match reopened.read(&k1) {
            PackRead::Found(b) => assert_eq!(&*b, b"replaced blob payload"),
            _ => panic!("expected replaced payload after reopen"),
        }
        match reopened.read(&k2) {
            PackRead::Found(b) => assert_eq!(&*b, b"second blob payload"),
            _ => panic!("expected second payload after reopen"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pack_store_recovers_from_torn_tail_and_detects_corruption() {
        let dir = temp_dir("torn");
        let k1 = [0x05u8; 16];
        let k2 = [0x15u8; 16]; // same shard (0x05)
        {
            let store = PackStore::open(&dir);
            assert!(store.append(k1, b"healthy record", false).unwrap());
        }
        // Append a torn/truncated tail to shard 5.
        let shard_file = pack_path(&dir, 5);
        {
            let mut f = OpenOptions::new().append(true).open(&shard_file).unwrap();
            f.write_all(MAGIC).unwrap();
            f.write_all(&k2).unwrap();
            f.write_all(&100u64.to_le_bytes()).unwrap(); // claims 100 bytes but EOF follows
        }
        // Reopening recovers k1 cleanly and truncates torn tail on next append.
        let store = PackStore::open(&dir);
        assert!(store.contains(&k1));
        assert!(!store.contains(&k2));
        assert!(store.append(k2, b"clean after recovery", false).unwrap());
        drop(store);

        let reopened = PackStore::open(&dir);
        match reopened.read(&k2) {
            PackRead::Found(b) => assert_eq!(&*b, b"clean after recovery"),
            _ => panic!("expected k2 after torn-tail recovery"),
        }
        // Corrupt a payload byte inside shard 5 and verify checksum catches it.
        {
            let mut bytes = std::fs::read(&shard_file).unwrap();
            bytes[RECORD_HEADER] ^= 0xff;
            std::fs::write(&shard_file, &bytes).unwrap();
        }
        let corrupted = PackStore::open(&dir);
        assert!(matches!(corrupted.read(&k1), PackRead::Damaged));
        assert!(!corrupted.contains(&k1), "damaged key removed from index");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pack_shard_compacts_when_dead_bytes_exceed_threshold() {
        let dir = temp_dir("compact");
        let k1 = [0x03u8; 16];
        let k2 = [0x13u8; 16]; // same shard (0x03)
        {
            let store = PackStore::open(&dir);
            let old = vec![0xAAu8; 2048];
            let newer = vec![0xBBu8; 1024];
            let live_k2 = vec![0xCCu8; 512];
            assert!(store.append(k1, &old, false).unwrap());
            assert!(store.append(k2, &live_k2, false).unwrap());
            // Overwrite k1 twice so dead bytes >> 25% of shard file.
            assert!(store.append(k1, &old, true).unwrap());
            assert!(store.append(k1, &newer, true).unwrap());
        }
        let shard_file = pack_path(&dir, 3);
        let before = std::fs::metadata(&shard_file).unwrap().len();
        let (entries, reader, valid_end) = scan_shard_with_min(&shard_file, 1);
        assert!(reader.is_some());
        assert_eq!(entries.len(), 2);
        let after = std::fs::metadata(&shard_file).unwrap().len();
        assert_eq!(after, valid_end);
        assert!(after < before, "compaction must shrink shard ({before} -> {after})");
        drop(reader);

        let reopened = PackStore::open(&dir);
        match reopened.read(&k1) {
            PackRead::Found(b) => assert_eq!(&*b, &vec![0xBBu8; 1024][..]),
            _ => panic!("expected latest k1 payload after compaction"),
        }
        match reopened.read(&k2) {
            PackRead::Found(b) => assert_eq!(&*b, &vec![0xCCu8; 512][..]),
            _ => panic!("expected k2 payload after compaction"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
