//! The dataset parts of a [`SessionCheckpoint`](super::SessionCheckpoint).
//!
//! The browser engine exports a checkpoint after every command, so the data must not be part of
//! it: a checkpoint names each dataset it covers, and the bytes behind a name are exported once.

use std::collections::BTreeMap;
use std::io::{self, Seek, SeekFrom, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::SessionError;
use crate::dataset::{StataDataset, StataStorageType, dta_io};

/// One dataset of a [`SessionCheckpoint`](super::SessionCheckpoint).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DatasetCheckpoint {
    /// Names the contents: the session's incarnation and the
    /// [`DatasetEpochs::data`](crate::dataset::DatasetEpochs::data) token. Every mutator renews
    /// that token and it is unique in the process, so one name never stands for two contents.
    pub part: String,
    /// Not in the part: `mark_clean` and `mark_dirty` do not renew the token.
    pub dirty: bool,
}

/// What a part holds that a `.dta` image cannot: `e(sample)` and the tri-state stored `_est_*`
/// masks.
#[derive(Serialize, Deserialize)]
struct PartTail {
    active_sample: Option<Vec<bool>>,
    stored_samples: BTreeMap<String, Vec<Option<bool>>>,
}

/// A growing byte buffer that reports exhausted memory as an error. `Vec` aborts instead, and in
/// a browser that ends the engine together with the session the checkpoint is there to protect.
#[derive(Default)]
struct PartBuffer {
    bytes: Vec<u8>,
    pos: usize,
}

impl PartBuffer {
    fn try_reserve(&mut self, additional: usize) -> io::Result<()> {
        self.bytes
            .try_reserve_exact(additional)
            .map_err(|_| io::ErrorKind::OutOfMemory.into())
    }
}

impl Write for PartBuffer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let (over, rest) = buf.split_at(buf.len().min(self.bytes.len() - self.pos));
        self.bytes[self.pos..self.pos + over.len()].copy_from_slice(over);
        if rest.len() > self.bytes.capacity() - self.bytes.len() {
            self.try_reserve(rest.len().max(self.bytes.len() / 2))?;
        }
        self.bytes.extend_from_slice(rest);
        self.pos += buf.len();
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for PartBuffer {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let target = match to {
            SeekFrom::Start(at) => i128::from(at),
            SeekFrom::End(by) => self.bytes.len() as i128 + i128::from(by),
            SeekFrom::Current(by) => self.pos as i128 + i128::from(by),
        };
        self.pos = usize::try_from(target)
            .ok()
            .filter(|&at| at <= self.bytes.len())
            .ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.pos as u64)
    }
}

/// Bytes the cells of `dataset` take in a `.dta` file, `strL` contents aside.
fn cell_bytes(dataset: &StataDataset) -> usize {
    let row: usize = dataset
        .variables()
        .iter()
        .map(|var| match var.storage_type() {
            StataStorageType::Byte => 1,
            StataStorageType::Int => 2,
            StataStorageType::Long | StataStorageType::Float => 4,
            StataStorageType::Double | StataStorageType::StrL => 8,
            StataStorageType::Str(width) => usize::from(width),
        })
        .sum();
    row.saturating_mul(dataset.n_obs())
}

fn dta_name() -> &'static Path {
    Path::new("__checkpoint.dta")
}

/// Encode a part: the `.dta` image, a [`PartTail`] as JSON, and the length of that JSON (`u64`,
/// little endian).
pub(super) fn encode_part(dataset: &StataDataset) -> Result<Vec<u8>, SessionError> {
    let failed = |err: io::Error| SessionError::IoError {
        message: format!("cannot save the session: {err}"),
        rc: 603,
    };
    let tail = serde_json::to_vec(&PartTail {
        active_sample: dataset.active_sample().map(<[bool]>::to_vec),
        stored_samples: dataset
            .stored_samples()
            .keys()
            .filter_map(|name| Some((name.clone(), dataset.stored_sample_tristate(name)?)))
            .collect(),
    })
    .map_err(|err| failed(err.into()))?;

    let mut out = PartBuffer::default();
    // One allocation for the cells and the usual metadata: a buffer that doubles as it grows holds
    // the data three times at its last step.
    let expected = cell_bytes(dataset).saturating_add(tail.len() + 64 * 1024);
    out.try_reserve(expected).map_err(failed)?;
    dta_io::write_dta_v118_to_writer(dataset, &mut out, dta_name(), 1)?;
    out.pos = out.bytes.len();
    out.write_all(&tail).map_err(failed)?;
    out.write_all(&(tail.len() as u64).to_le_bytes())
        .map_err(failed)?;
    Ok(out.bytes)
}

/// Rebuild the dataset [`encode_part`] encoded.
pub(super) fn decode_part(bytes: &[u8]) -> Result<StataDataset, SessionError> {
    let damaged = || SessionError::IoError {
        message: "the saved session is damaged".to_string(),
        rc: 603,
    };
    let (rest, tail_len) = bytes.split_last_chunk::<8>().ok_or_else(damaged)?;
    let dta_len = usize::try_from(u64::from_le_bytes(*tail_len))
        .ok()
        .and_then(|len| rest.len().checked_sub(len))
        .ok_or_else(damaged)?;
    let (dta, tail) = rest.split_at(dta_len);
    let tail: PartTail = serde_json::from_slice(tail).map_err(|_| damaged())?;
    let mut dataset = dta_io::read_dta_bytes(dta, dta_name())?;
    if let Some(sample) = tail.active_sample {
        dataset.set_active_sample(Some(sample))?;
    }
    for (name, mask) in tail.stored_samples {
        dataset.set_stored_sample_tristate(name, &mask)?;
    }
    Ok(dataset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_buffer_overwrites_and_grows_like_a_file() {
        let mut out = PartBuffer::default();
        out.write_all(b"<map>0000</map>").unwrap();
        out.seek(SeekFrom::Start(5)).unwrap();
        out.write_all(b"1234").unwrap();
        assert_eq!(out.stream_position().unwrap(), 9);
        out.seek(SeekFrom::End(-2)).unwrap();
        out.write_all(b"p>tail").unwrap();
        assert_eq!(out.bytes, b"<map>1234</map>tail");
        assert!(out.seek(SeekFrom::Current(1)).is_err());
        assert!(out.seek(SeekFrom::Start(20)).is_err());
    }

    #[test]
    fn damaged_parts_are_rejected() {
        let mut ds = StataDataset::with_obs(3);
        ds.set_active_sample(Some(vec![true, false, true])).unwrap();
        let bytes = encode_part(&ds).unwrap();
        assert_eq!(
            decode_part(&bytes).unwrap().active_sample().unwrap().len(),
            3
        );
        for cut in 0..bytes.len() {
            assert!(decode_part(&bytes[..cut]).is_err(), "cut at {cut}");
        }
        let mut long = bytes.clone();
        *long.last_mut().unwrap() = 0xff;
        assert!(decode_part(&long).is_err());
        assert!(decode_part(&[&b"no .dta image"[..], &bytes].concat()).is_err());
    }
}
