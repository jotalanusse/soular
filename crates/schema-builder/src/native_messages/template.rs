use soular_definitions::NativeTemplateArgument;

const MAX_DEPTH: usize = 16;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct MessageTemplate {
    pub(super) id: u32,
    pub(super) payload: String,
    pub(super) arguments: Vec<NativeTemplateArgument>,
}

struct Parser<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl Parser<'_> {
    fn take(&mut self, byte: u8) -> Option<()> {
        if self.bytes.get(self.position) != Some(&byte) {
            return None;
        }
        self.position += 1;
        Some(())
    }

    fn literal(&mut self, bytes: &[u8]) -> Option<()> {
        if self
            .bytes
            .get(self.position..self.position.checked_add(bytes.len())?)?
            != bytes
        {
            return None;
        }
        self.position += bytes.len();
        Some(())
    }

    fn component(&mut self) -> Option<String> {
        let start = self.position;
        while self
            .bytes
            .get(self.position)
            .is_some_and(|byte| *byte != b'@')
        {
            self.position += 1;
        }
        if start == self.position {
            return None;
        }
        let name = std::str::from_utf8(self.bytes.get(start..self.position)?)
            .ok()?
            .to_owned();
        self.take(b'@')?;
        Some(name)
    }

    fn arguments(&mut self, depth: usize) -> Option<Vec<NativeTemplateArgument>> {
        if depth > MAX_DEPTH {
            return None;
        }
        let mut arguments = Vec::new();
        while self.bytes.get(self.position) != Some(&b'@') {
            if self.bytes.get(self.position..self.position.checked_add(2)?) == Some(b"$0") {
                self.position += 2;
                arguments.push(NativeTemplateArgument::Integer(self.integer()?));
            } else {
                if !matches!(self.bytes.get(self.position), Some(b'V' | b'U')) {
                    return None;
                }
                self.position += 1;
                arguments.push(NativeTemplateArgument::Type(self.name(depth + 1)?));
            }
        }
        self.take(b'@')?;
        Some(arguments)
    }

    fn integer(&mut self) -> Option<i64> {
        let negative = self.bytes.get(self.position) == Some(&b'?');
        if negative {
            self.position += 1;
        }
        let first = *self.bytes.get(self.position)?;
        let value = if first.is_ascii_digit() {
            self.position += 1;
            i64::from(first - b'0' + 1)
        } else {
            let mut value = 0_i64;
            let mut digit_count = 0;
            while let Some(byte @ b'A'..=b'P') = self.bytes.get(self.position).copied() {
                value = value.checked_mul(16)?.checked_add(i64::from(byte - b'A'))?;
                self.position += 1;
                digit_count += 1;
            }
            if digit_count == 0 {
                return None;
            }
            self.take(b'@')?;
            value
        };
        if negative {
            value.checked_neg()
        } else {
            Some(value)
        }
    }

    fn name(&mut self, depth: usize) -> Option<String> {
        if depth > MAX_DEPTH {
            return None;
        }
        let mut components = Vec::new();
        while self.bytes.get(self.position) != Some(&b'@') {
            let component =
                if self.bytes.get(self.position..self.position.checked_add(2)?) == Some(b"?$") {
                    self.position += 2;
                    let base = self.component()?;
                    let arguments = self.arguments(depth + 1)?;
                    let arguments: Vec<String> = arguments
                        .into_iter()
                        .map(|argument| match argument {
                            NativeTemplateArgument::Integer(number) => number.to_string(),
                            NativeTemplateArgument::Type(name) => name,
                        })
                        .collect();
                    format!("{base}<{}>", arguments.join(","))
                } else {
                    self.component()?
                };
            components.push(component);
        }
        self.take(b'@')?;
        if components.is_empty() {
            return None;
        }
        components.reverse();
        Some(components.join("::"))
    }
}

pub(super) fn parse(name: &str) -> Option<MessageTemplate> {
    let mut parser = Parser {
        bytes: name.as_bytes(),
        position: 3,
    };
    if !name.starts_with(".?AV?$CNetMessagePB@") {
        return None;
    }
    parser.take(b'V')?;
    parser.literal(b"?$CNetMessagePB@")?;
    let arguments = parser.arguments(0)?;
    parser.take(b'@')?;
    if parser.position != parser.bytes.len() {
        return None;
    }
    let [
        NativeTemplateArgument::Integer(id),
        NativeTemplateArgument::Type(payload),
        ..,
    ] = arguments.as_slice()
    else {
        return None;
    };
    Some(MessageTemplate {
        id: u32::try_from(*id)
            .ok()
            .or_else(|| i32::try_from(*id).ok().map(i32::cast_unsigned))?,
        payload: payload.clone(),
        arguments,
    })
}

pub(super) fn type_name(name: &str) -> Option<String> {
    if !name.starts_with(".?A") {
        return None;
    }
    let mut parser = Parser {
        bytes: name.as_bytes(),
        position: 3,
    };
    if !matches!(parser.bytes.get(parser.position), Some(b'V' | b'U')) {
        return None;
    }
    parser.position += 1;
    let name = parser.name(0)?;
    (parser.position == parser.bytes.len()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ids_names_and_nested_adapters_without_interpreting_other_integers() {
        let message =
            parse(".?AV?$CNetMessagePB@$0BDI@VCCitadelUserMsg_PingWheel@@$0N@$00$00@@").unwrap();
        assert_eq!(message.id, 312);
        assert_eq!(message.payload, "CCitadelUserMsg_PingWheel");
        assert_eq!(message.arguments.len(), 5);
        let adapter = parse(
            ".?AV?$CNetMessagePB@$0JE@V?$CBaseCmdKeyValues@VCUserMsg_CustomGameEvent@@@@$0N@$00$00@@",
        );
        assert_eq!(
            adapter.unwrap().payload,
            "CBaseCmdKeyValues<CUserMsg_CustomGameEvent>"
        );
        assert!(
            parse(".?AV?$CNetMessagePB@$0BDI@VCCitadelUserMsg_PingWheel@@$0N@$00$00@@suffix")
                .is_none()
        );
    }
}
