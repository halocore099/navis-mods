//! Minecraft's network encoding for the few types the voice protocol uses: big-endian
//! integers and floats, VarInt, 16-byte UUIDs, length-prefixed strings and byte arrays.
//! Written from the protocol's public description; tested against hand-made bytes.

/// A UUID as its 128 bits: the most significant half first on the wire.
pub type Uuid = u128;

/// Why bytes could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BufError {
    /// The bytes ended early.
    Short,
    /// A VarInt longer than five bytes.
    VarInt,
    /// A length that is negative or over its limit.
    Length,
    /// A string that is not UTF-8.
    Utf8,
}

/// Reads from a byte slice, front to back.
pub struct McReader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> McReader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    /// Bytes not read yet.
    pub fn remaining(&self) -> usize {
        self.bytes.len() - self.at
    }

    pub fn take(&mut self, n: usize) -> Result<&'a [u8], BufError> {
        if self.remaining() < n {
            return Err(BufError::Short);
        }
        let out = &self.bytes[self.at..self.at + n];
        self.at += n;
        Ok(out)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], BufError> {
        let mut out = [0; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    pub fn u8(&mut self) -> Result<u8, BufError> {
        Ok(self.take(1)?[0])
    }

    pub fn bool(&mut self) -> Result<bool, BufError> {
        Ok(self.u8()? != 0)
    }

    pub fn i32(&mut self) -> Result<i32, BufError> {
        Ok(i32::from_be_bytes(self.array()?))
    }

    pub fn i64(&mut self) -> Result<i64, BufError> {
        Ok(i64::from_be_bytes(self.array()?))
    }

    pub fn f32(&mut self) -> Result<f32, BufError> {
        Ok(f32::from_be_bytes(self.array()?))
    }

    pub fn f64(&mut self) -> Result<f64, BufError> {
        Ok(f64::from_be_bytes(self.array()?))
    }

    pub fn uuid(&mut self) -> Result<Uuid, BufError> {
        Ok(u128::from_be_bytes(self.array()?))
    }

    pub fn varint(&mut self) -> Result<i32, BufError> {
        let mut value: u32 = 0;
        for i in 0..5 {
            let byte = self.u8()?;
            value |= u32::from(byte & 0x7F) << (7 * i);
            if byte & 0x80 == 0 {
                return Ok(value as i32);
            }
        }
        Err(BufError::VarInt)
    }

    /// A VarInt length, checked against `max`.
    fn length(&mut self, max: usize) -> Result<usize, BufError> {
        let n = self.varint()?;
        let n = usize::try_from(n).map_err(|_| BufError::Length)?;
        if n > max {
            return Err(BufError::Length);
        }
        Ok(n)
    }

    /// A string of at most `max` characters (its byte length may be up to 3 times that).
    pub fn utf(&mut self, max: usize) -> Result<String, BufError> {
        let n = self.length(max.saturating_mul(3))?;
        let s = std::str::from_utf8(self.take(n)?).map_err(|_| BufError::Utf8)?;
        if s.chars().count() > max {
            return Err(BufError::Length);
        }
        Ok(s.to_owned())
    }

    /// A VarInt-length byte array of at most `max` bytes.
    pub fn byte_array(&mut self, max: usize) -> Result<Vec<u8>, BufError> {
        let n = self.length(max)?;
        Ok(self.take(n)?.to_vec())
    }
}

/// Appends to a byte vector.
#[derive(Default)]
pub struct McWriter {
    pub bytes: Vec<u8>,
}

impl McWriter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn u8(&mut self, v: u8) -> &mut Self {
        self.bytes.push(v);
        self
    }

    pub fn bool(&mut self, v: bool) -> &mut Self {
        self.u8(u8::from(v))
    }

    pub fn i32(&mut self, v: i32) -> &mut Self {
        self.bytes.extend_from_slice(&v.to_be_bytes());
        self
    }

    pub fn i64(&mut self, v: i64) -> &mut Self {
        self.bytes.extend_from_slice(&v.to_be_bytes());
        self
    }

    pub fn uuid(&mut self, v: Uuid) -> &mut Self {
        self.bytes.extend_from_slice(&v.to_be_bytes());
        self
    }

    pub fn varint(&mut self, v: i32) -> &mut Self {
        let mut v = v as u32;
        loop {
            if v & !0x7F == 0 {
                self.bytes.push(v as u8);
                return self;
            }
            self.bytes.push((v as u8 & 0x7F) | 0x80);
            v >>= 7;
        }
    }

    pub fn utf(&mut self, s: &str) -> &mut Self {
        self.varint(s.len() as i32);
        self.bytes.extend_from_slice(s.as_bytes());
        self
    }

    pub fn byte_array(&mut self, b: &[u8]) -> &mut Self {
        self.varint(b.len() as i32);
        self.bytes.extend_from_slice(b);
        self
    }

    pub fn raw(&mut self, b: &[u8]) -> &mut Self {
        self.bytes.extend_from_slice(b);
        self
    }

    pub fn finish(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varints_match_the_protocols_examples() {
        for (value, bytes) in [
            (0, vec![0x00]),
            (1, vec![0x01]),
            (127, vec![0x7F]),
            (128, vec![0x80, 0x01]),
            (255, vec![0xFF, 0x01]),
            (25565, vec![0xDD, 0xC7, 0x01]),
            (2097151, vec![0xFF, 0xFF, 0x7F]),
            (i32::MAX, vec![0xFF, 0xFF, 0xFF, 0xFF, 0x07]),
            (-1, vec![0xFF, 0xFF, 0xFF, 0xFF, 0x0F]),
        ] {
            assert_eq!(McWriter::new().varint(value).finish(), bytes, "{value}");
            assert_eq!(McReader::new(&bytes).varint(), Ok(value), "{value}");
        }
        assert_eq!(McReader::new(&[0xFF; 6]).varint(), Err(BufError::VarInt));
    }

    #[test]
    fn numbers_are_big_endian() {
        let bytes = McWriter::new()
            .i32(0x0102_0304)
            .i64(-2)
            .uuid(0x0011_2233_4455_6677_8899_AABB_CCDD_EEFF)
            .finish();
        assert_eq!(&bytes[..4], &[1, 2, 3, 4]);
        let mut r = McReader::new(&bytes);
        assert_eq!(r.i32(), Ok(0x0102_0304));
        assert_eq!(r.i64(), Ok(-2));
        assert_eq!(r.uuid(), Ok(0x0011_2233_4455_6677_8899_AABB_CCDD_EEFF));
        assert_eq!(bytes[12], 0x00);
        assert_eq!(bytes[27], 0xFF);
        assert_eq!(r.remaining(), 0);
    }

    #[test]
    fn strings_and_arrays_carry_a_varint_length() {
        let bytes = McWriter::new().utf("héllo").byte_array(&[9, 8]).finish();
        assert_eq!(bytes[0], 6);
        let mut r = McReader::new(&bytes);
        assert_eq!(r.utf(16).as_deref(), Ok("héllo"));
        assert_eq!(r.byte_array(4), Ok(vec![9, 8]));
        assert_eq!(McReader::new(&bytes).utf(3), Err(BufError::Length));
        assert_eq!(
            McReader::new(&[5, 1, 2]).byte_array(8),
            Err(BufError::Short)
        );
    }
}
