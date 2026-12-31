pub(crate) fn decimal(value: u32) -> String {
    let digits = value.to_string();
    if digits.len() <= 4 {
        return digits;
    }
    let mut grouped = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push('_');
        }
        grouped.push(digit);
    }
    grouped
}

pub(crate) fn byte_array(bytes: &[u8]) -> String {
    let bytes: Vec<String> = bytes.iter().map(|byte| format!("0x{byte:02x}")).collect();
    format!("[{}]", bytes.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literals_are_grouped() {
        assert_eq!(decimal(7), "7");
        assert_eq!(decimal(1234), "1234");
        assert_eq!(decimal(123_456), "123_456");
        assert_eq!(byte_array(&[0xda, 0x07]), "[0xda, 0x07]");
    }
}
