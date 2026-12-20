//! Compare independent size buckets with bounded I/O. The review is only a
//! proposal: recycling still pins both paths and compares their full contents.

use super::{contains_auth_or_session_path, is_reparse_or_cloud_only, normalize_key, queue};
use crate::model::{Category, CleanItem, CleanTarget};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ};

pub(super) type Candidate = (u64, String, Category);

const MAX_STREAMS: usize = 8;
const BLOCK_BYTES: usize = 128 * 1024;
pub(super) const DUP_BUFFER_BYTES: usize = 2 * BLOCK_BYTES;
const SAMPLE_BYTES: usize = 4096;

#[inline]
fn fnv1a_128_step(mut hash: u128, data: &[u8]) -> u128 {
    const PRIME: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013B;
    let (chunks, rem) = data.as_chunks::<8>();
    for &chunk in chunks {
        let word = u64::from_le_bytes(chunk);
        hash ^= word as u128;
        hash = hash.wrapping_mul(PRIME);
        hash ^= hash >> 61;
    }
    if !rem.is_empty() {
        let mut tail = [0u8; 8];
        tail[..rem.len()].copy_from_slice(rem);
        let word = u64::from_le_bytes(tail);
        hash ^= (word as u128) | ((rem.len() as u128) << 64);
        hash = hash.wrapping_mul(PRIME);
        hash ^= hash >> 61;
    }
    hash
}

fn quick_head_tail_hash(path: &str, len: u64, buf: &mut [u8]) -> Option<u128> {
    let (mut file, _) = open_duplicate_candidate(path, len)?;
    let sample = &mut buf[..len.min(SAMPLE_BYTES as u64) as usize];
    let mut hash = 0x6C62_272E_07BB_0142_62B8_2175_6295_C58D ^ u128::from(len);
    file.read_exact(sample).ok()?;
    hash = fnv1a_128_step(hash, sample);
    if len > sample.len() as u64 {
        file.seek(SeekFrom::Start(len - sample.len() as u64)).ok()?;
        file.read_exact(sample).ok()?;
        hash = fnv1a_128_step(hash, sample);
    }
    Some(hash)
}

/// Compare the entire pair, stopping on the first mismatch. Both streams must
/// end at the expected length, including when a file changes during the read.
pub(super) fn same_file_contents(
    a: &mut File,
    b: &mut File,
    len: u64,
    buf: &mut [u8],
    cancel: &AtomicBool,
) -> std::io::Result<bool> {
    if cancel.load(Ordering::Relaxed) {
        return Ok(false);
    }
    let (left, right) = buf.split_at_mut(buf.len() / 2);
    let mut remaining = len;
    // Same-sized pairs are common. Compare their first page directly and only
    // seek to the tail if it matches. A matching pair reads each byte once.
    let sampled = left.len() >= SAMPLE_BYTES && len > (2 * left.len()) as u64;
    if sampled {
        a.read_exact(&mut left[..SAMPLE_BYTES])?;
        b.read_exact(&mut right[..SAMPLE_BYTES])?;
        if left[..SAMPLE_BYTES] != right[..SAMPLE_BYTES] {
            return Ok(false);
        }
        let tail = SeekFrom::Start(len - SAMPLE_BYTES as u64);
        a.seek(tail)?;
        b.seek(tail)?;
        a.read_exact(&mut left[..SAMPLE_BYTES])?;
        b.read_exact(&mut right[..SAMPLE_BYTES])?;
        if left[..SAMPLE_BYTES] != right[..SAMPLE_BYTES]
            || a.read(&mut left[..1])? != 0
            || b.read(&mut right[..1])? != 0
        {
            return Ok(false);
        }
        a.seek(SeekFrom::Start(SAMPLE_BYTES as u64))?;
        b.seek(SeekFrom::Start(SAMPLE_BYTES as u64))?;
        remaining -= (2 * SAMPLE_BYTES) as u64;
    }
    while remaining > 0 {
        if cancel.load(Ordering::Relaxed) {
            return Ok(false);
        }
        let n = remaining.min(left.len() as u64) as usize;
        a.read_exact(&mut left[..n])?;
        b.read_exact(&mut right[..n])?;
        if left[..n] != right[..n] {
            return Ok(false);
        }
        remaining -= n as u64;
    }
    Ok(
        (sampled || (a.read(&mut left[..1])? == 0 && b.read(&mut right[..1])? == 0))
            && !cancel.load(Ordering::Relaxed),
    )
}

fn full_file_hash(
    file: &mut File,
    mut len: u64,
    buf: &mut [u8],
    cancel: &AtomicBool,
) -> Option<u128> {
    let mut hash: u128 = 0x6C62_272E_07BB_0142_62B8_2175_6295_C58D;
    // A short OS read must not change the mixer's word boundaries.
    while len > 0 {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let bytes = len.min(buf.len() as u64) as usize;
        file.read_exact(&mut buf[..bytes]).ok()?;
        hash = fnv1a_128_step(hash, &buf[..bytes]);
        len -= bytes as u64;
    }
    (file.read(&mut buf[..1]).ok()? == 0).then_some(hash)
}

fn open_duplicate_candidate(path: &str, len: u64) -> Option<(File, u64)> {
    if contains_auth_or_session_path(Path::new(path)) {
        return None;
    }
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    (meta.is_file() && meta.len() == len && !is_reparse_or_cloud_only(meta.file_attributes()))
        .then(|| (file, meta.last_write_time()))
}

struct Stream {
    file: File,
    written: u64,
    index: usize,
    slot: usize,
    class: usize,
}

/// Equal files stay in the same class. Once a block differs the two classes
/// can never merge again, even if the rest of both files is identical.
fn split_by_block(streams: &mut Vec<Stream>, buf: &[u8], bytes: usize) {
    let data = |s: &Stream| &buf[s.slot * BLOCK_BYTES..][..bytes];
    for class in streams.chunk_by_mut(|a, b| a.class == b.class) {
        if class.len() == 1 {
            class[0].class = 0;
            continue;
        }
        // The common case for actual copies is one memcmp per extra file.
        if class[1..].iter().all(|s| data(s) == data(&class[0])) {
            continue;
        }
        class.sort_unstable_by(|a, b| data(a).cmp(data(b)));
        for equal in class.chunk_by_mut(|a, b| data(a) == data(b)) {
            let id = if equal.len() > 1 {
                equal[0].slot + 1
            } else {
                0
            };
            for stream in equal {
                stream.class = id;
            }
        }
    }
    streams.retain(|s| s.class != 0);
}

#[derive(Default)]
struct Comparer {
    buf: Vec<u8>,
    streams: Vec<Stream>,
    // Equivalence class, last write time, candidate index.
    matches: Vec<(u128, u64, usize)>,
}

impl Comparer {
    fn compare_streams(&mut self, len: u64, cancel: &AtomicBool) {
        let streams = &mut self.streams;
        if streams.len() < 2 {
            return;
        }
        let needed = streams.len() * BLOCK_BYTES;
        if self.buf.len() < needed {
            self.buf.resize(needed, 0);
        }
        if let [a, b] = streams.as_mut_slice() {
            let pair = &mut self.buf[..DUP_BUFFER_BYTES];
            if same_file_contents(&mut a.file, &mut b.file, len, pair, cancel).unwrap_or(false) {
                self.matches.push((0, a.written, a.index));
                self.matches.push((0, b.written, b.index));
            }
            return;
        }

        // Probe the ends first, then read only unresolved interiors. Ranges
        // never overlap. The first range starts at the fresh handle's offset.
        let page = (len / 2).min(SAMPLE_BYTES as u64);
        for range in [0..page, len - page..len, page..len - page] {
            let mut remaining = range.end - range.start;
            if range.start != 0 && remaining != 0 {
                streams.retain_mut(|s| s.file.seek(SeekFrom::Start(range.start)).is_ok());
            }
            while remaining > 0 {
                if streams.len() < 2 || cancel.load(Ordering::Relaxed) {
                    return;
                }
                let bytes = remaining.min(BLOCK_BYTES as u64) as usize;
                streams.retain_mut(|s| {
                    let block = &mut self.buf[s.slot * BLOCK_BYTES..][..bytes];
                    s.file.read_exact(block).is_ok()
                });
                if remaining == bytes as u64 && range.end == len {
                    streams.retain_mut(|s| matches!(s.file.read(&mut [0]), Ok(0)));
                }
                split_by_block(streams, &self.buf, bytes);
                remaining -= bytes as u64;
            }
        }
        for stream in streams.iter() {
            self.matches
                .push((stream.class as u128, stream.written, stream.index));
        }
    }

    fn compare(
        &mut self,
        group: &mut [Candidate],
        samples: &mut Vec<(u128, usize)>,
        cancel: &AtomicBool,
        items: &mut Vec<CleanItem>,
    ) {
        let len = group[0].0;
        samples.clear();
        if group.len() <= MAX_STREAMS {
            samples.extend((0..group.len()).map(|i| (0, i)));
        } else {
            // Cap open handles even for thousands of files of one size.
            let mut sample = [0; SAMPLE_BYTES];
            for (index, candidate) in group.iter().enumerate() {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                if let Some(key) = quick_head_tail_hash(&candidate.1, len, &mut sample) {
                    samples.push((key, index));
                }
            }
            samples.sort_unstable_by_key(|entry| entry.0);
        }

        for matching in samples.chunk_by(|a, b| a.0 == b.0) {
            if matching.len() < 2 {
                continue;
            }
            self.matches.clear();
            for &(_, index) in matching {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let Some((mut file, written)) = open_duplicate_candidate(&group[index].1, len)
                else {
                    continue;
                };
                if matching.len() <= MAX_STREAMS {
                    self.streams.push(Stream {
                        file,
                        written,
                        index,
                        slot: self.streams.len(),
                        class: 1,
                    });
                } else {
                    if self.buf.is_empty() {
                        self.buf.resize(DUP_BUFFER_BYTES, 0);
                    }
                    if let Some(hash) = full_file_hash(&mut file, len, &mut self.buf, cancel) {
                        self.matches.push((hash, written, index));
                    }
                }
            }
            if matching.len() <= MAX_STREAMS {
                self.compare_streams(len, cancel);
                self.streams.clear();
            }
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            // Equal timestamps are common. Use a path tie-breaker regardless
            // of which directory worker discovered the file first.
            self.matches.sort_unstable_by(|a, b| {
                (a.0, a.1)
                    .cmp(&(b.0, b.1))
                    .then_with(|| group[a.2].1.cmp(&group[b.2].1))
            });
            for copies in self.matches.chunk_by(|a, b| a.0 == b.0) {
                if copies.len() < 2 {
                    continue;
                }
                let original = PathBuf::from(&group[copies[0].2].1);
                for &(_, written, index) in &copies[1..] {
                    let path = PathBuf::from(std::mem::take(&mut group[index].1));
                    items.push(CleanItem {
                        id: format!("dup:{}", normalize_key(&path)),
                        category: group[index].2,
                        bytes: len,
                        requires_admin: false,
                        target: CleanTarget::Duplicate {
                            path,
                            original: original.clone(),
                            written,
                        },
                    });
                }
            }
        }
    }
}

pub(super) fn find_duplicate_files(
    mut candidates: Vec<Candidate>,
    cancel: &AtomicBool,
) -> Vec<CleanItem> {
    if candidates.len() < 2 || cancel.load(Ordering::Relaxed) {
        return Vec::new();
    }
    candidates.sort_unstable_by_key(|c| c.0);
    let mut jobs: Vec<_> = candidates
        .chunk_by_mut(|a, b| a.0 == b.0)
        .filter(|group| group.len() > 1)
        .map(|group| (group, Vec::new()))
        .collect();
    if jobs.is_empty() {
        return Vec::new();
    }

    // Start large buckets first, but collect results in size order. Limit
    // concurrent readers so a scan leaves room for the UI and other disk users.
    let workers = (queue::worker_count() / 2).min(jobs.len());
    let pending = Mutex::new(jobs.iter_mut().rev());
    let work = || {
        let mut comparer = Comparer::default();
        let mut samples = Vec::new();
        while !cancel.load(Ordering::Relaxed) {
            let Some((group, items)) = pending.lock().unwrap().next() else {
                break;
            };
            comparer.compare(group, &mut samples, cancel, items);
        }
    };
    std::thread::scope(|scope| {
        for _ in 1..workers {
            scope.spawn(&work);
        }
        work();
    });

    if cancel.load(Ordering::Relaxed) {
        return Vec::new();
    }
    jobs.into_iter().flat_map(|(_, items)| items).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_ends_do_not_merge_independent_sets_or_late_mismatches() {
        use std::fs;

        let root = std::env::temp_dir().join(format!(
            "dopamine-compare-{}-{}",
            std::process::id(),
            super::super::filetime_now()
        ));
        fs::create_dir(&root).unwrap();
        let mut candidates = Vec::new();
        // Both size buckets have identical sampled ends. Split the candidates
        // on two different interior blocks, with a singleton in each split.
        for count in [6, MAX_STREAMS + 1] {
            let mut data = vec![0; 2 * BLOCK_BYTES + 2 * SAMPLE_BYTES + count];
            for index in 0..count {
                data[SAMPLE_BYTES + 10] = match index {
                    0 | 2 => 1,
                    1 | 3 | 4 => 2,
                    _ => index as u8,
                };
                data[SAMPLE_BYTES + BLOCK_BYTES + 17] = u8::from(index == 4);
                let path = root.join(format!("{count}-{index}.bin"));
                fs::write(&path, &data).unwrap();
                candidates.push((
                    data.len() as u64,
                    path.to_str().unwrap().to_owned(),
                    Category::Media,
                ));
            }
        }
        candidates.reverse();
        let copies = find_duplicate_files(candidates, &AtomicBool::new(false));
        assert_eq!(copies.len(), 4);
        for count in [6, MAX_STREAMS + 1] {
            for (kept, extra) in [(0, 2), (1, 3)] {
                let keep = root.join(format!("{count}-{kept}.bin"));
                let copy = root.join(format!("{count}-{extra}.bin"));
                assert!(copies.iter().any(|item| matches!(
                    &item.target,
                    CleanTarget::Duplicate { path, original, .. } if path == &copy && original == &keep
                )));
            }
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn fnv1a_128_word_mixer_detects_bit_flips_and_tail_lengths() {
        let seed = 0x6C62_272E_07BB_0142_62B8_2175_6295_C58Du128;
        let a = vec![0xAAu8; 64];
        let mut b = a.clone();
        b[0] ^= 1;
        let mut c = a.clone();
        c[63] ^= 1;
        assert_ne!(fnv1a_128_step(seed, &a), fnv1a_128_step(seed, &b));
        assert_ne!(fnv1a_128_step(seed, &a), fnv1a_128_step(seed, &c));
        assert_ne!(fnv1a_128_step(seed, &b), fnv1a_128_step(seed, &c));
        assert_ne!(
            fnv1a_128_step(seed, &[0u8; 4]),
            fnv1a_128_step(seed, &[0u8; 8])
        );
    }
}
