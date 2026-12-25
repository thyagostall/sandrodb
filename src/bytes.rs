pub fn get_u16(bytes: &[u8]) -> u16 {
    u16::from_le_bytes([bytes[0], bytes[1]])
}

pub fn set_u16(bytes: &mut [u8], value: u16) {
    bytes[..2].copy_from_slice(&value.to_le_bytes());
}

pub fn get_u64(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes[..8].try_into().unwrap())
}

pub fn set_u64(bytes: &mut [u8], value: u64) {
    bytes[..8].copy_from_slice(&value.to_le_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn get_u16_should_read_max_value() {
        let max = [0xFF, 0xFF];

        assert_eq!(get_u16(&max), u16::MAX);
    }

    #[test]
    fn get_u16_should_read_little_endian() {
        let bytes = [0x34, 0x12];

        assert_eq!(get_u16(&bytes), 0x1234);
    }

    #[test]
    fn get_u64_should_read_max_value() {
        let max = [0xFF; 8];

        assert_eq!(get_u64(&max), u64::MAX);
    }

    #[test]
    fn get_u64_should_read_little_endian() {
        let bytes = [0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01];

        assert_eq!(get_u64(&bytes), 0x0102030405060708);
    }

    #[test]
    fn set_u16_should_write_little_endian() {
        let mut bytes = [0; 2];

        set_u16(&mut bytes, 0x1234);

        assert_eq!(bytes, [0x34, 0x12]);
    }

    #[test]
    fn set_u64_should_write_little_endian() {
        let mut bytes = [0; 8];

        set_u64(&mut bytes, 0x0102030405060708);

        assert_eq!(bytes, [0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01]);
    }
}
