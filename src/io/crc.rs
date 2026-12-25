//! CRC-32C (Castagnoli), the checksum of every page and log unit.

/// CRC-32C of `data`, continuing from `crc` (0 to start).
///
/// The `crc32c` crate uses the CRC instructions of the CPU where it has them (x86-64 with SSE 4.2, aarch64 with
/// the CRC extension) and a table otherwise.
#[cfg_attr(feature = "verify", vstd::prelude::verus_spec(r => ensures super::trusted::crc_post(crc, data, r)))]
pub fn crc32c(crc: u32, data: &[u8]) -> u32 {
    crc32c::crc32c_append(crc, data)
}

#[cfg(test)]
mod tests {
    use super::crc32c;

    #[test]
    fn known_values() {
        assert_eq!(crc32c(0, b""), 0);
        assert_eq!(crc32c(0, b"123456789"), 0xe306_9283);
        assert_eq!(crc32c(0, &[0u8; 32]), 0x8a91_36aa);
    }

    #[test]
    fn can_be_computed_in_parts() {
        let whole = crc32c(0, b"hello world");
        assert_eq!(crc32c(crc32c(0, b"hello "), b"world"), whole);
    }
}
