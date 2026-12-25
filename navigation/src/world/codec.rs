//! Little-endian values. A list is its length as a `u32`, then its items.

use rapier3d::math::Vector;

use super::{ReadError, WriteError};

pub(crate) const POINT: usize = 12;

#[derive(Default)]
pub(crate) struct Writer(pub Vec<u8>);

impl Writer {
    pub(crate) fn u32(&mut self, value: u32) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    pub(crate) fn i32(&mut self, value: i32) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    pub(crate) fn f32(&mut self, value: f32) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    pub(crate) fn point(&mut self, point: Vector) {
        for coordinate in point.to_array() {
            self.f32(coordinate);
        }
    }

    pub(crate) fn length(&mut self, length: usize) -> Result<(), WriteError> {
        self.u32(u32::try_from(length).map_err(|_| WriteError::TooLarge)?);
        Ok(())
    }
}

/// What is left to read. No length read from it is trusted before it is checked against that.
pub(crate) struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    pub(crate) fn array<const N: usize>(&mut self) -> Result<[u8; N], ReadError> {
        let (head, rest) = self
            .0
            .split_first_chunk::<N>()
            .ok_or(ReadError::Invalid("a value goes past the end"))?;
        self.0 = rest;
        Ok(*head)
    }

    pub(crate) fn u8(&mut self) -> Result<u8, ReadError> {
        self.array::<1>().map(|[byte]| byte)
    }

    pub(crate) fn u32(&mut self) -> Result<u32, ReadError> {
        self.array().map(u32::from_le_bytes)
    }

    pub(crate) fn i32(&mut self) -> Result<i32, ReadError> {
        self.array().map(i32::from_le_bytes)
    }

    pub(crate) fn f32(&mut self) -> Result<f32, ReadError> {
        self.array().map(f32::from_le_bytes)
    }

    /// The length of a list whose items take `size` bytes or more, so that the items fit in what
    /// is left.
    pub(crate) fn length(&mut self, size: usize) -> Result<usize, ReadError> {
        let length = self.u32()? as usize;
        if length > self.0.len() / size {
            return Err(ReadError::Invalid("a list is longer than what is left"));
        }
        Ok(length)
    }

    /// The items of a list of items of `N` bytes each.
    pub(crate) fn records<const N: usize>(&mut self) -> Result<&'a [[u8; N]], ReadError> {
        let length = self.length(N)?;
        let (head, rest) = self.0.split_at(length * N);
        self.0 = rest;
        Ok(head.as_chunks().0)
    }
}

/// The `i`th group of 4 bytes of a record.
pub(crate) fn word<const N: usize>(record: &[u8; N], i: usize) -> [u8; 4] {
    std::array::from_fn(|byte| record[i * 4 + byte])
}

pub(crate) fn point<const N: usize>(record: &[u8; N], first_word: usize) -> Vector {
    Vector::from_array(std::array::from_fn(|axis| {
        f32::from_le_bytes(word(record, first_word + axis))
    }))
}
