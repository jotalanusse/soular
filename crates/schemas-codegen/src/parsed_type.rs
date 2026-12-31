pub(crate) struct ParsedType {
    pub(crate) name: String,
    pub(crate) template_argument: Option<String>,
    pub(crate) is_pointer: bool,
}

impl ParsedType {
    pub(crate) fn parse(text: &str) -> Self {
        let text = text.trim();
        let body = match text.rfind('[') {
            Some(start) if text.ends_with(']') && !text[start..].contains('>') => {
                text[..start].trim()
            }
            _ => text,
        };
        let is_pointer = body.ends_with('*');
        let body = body.trim_end_matches('*').trim();
        let (name, template_argument) = match body.find('<') {
            Some(start) => {
                let inner = &body[start + 1..body.rfind('>').unwrap_or(body.len())];
                (
                    body[..start].trim().to_owned(),
                    Some(first_template_argument(inner).trim().to_owned()),
                )
            }
            None => (body.to_owned(), None),
        };
        Self {
            name,
            template_argument,
            is_pointer,
        }
    }

    pub(crate) fn without_array(&self) -> String {
        let mut text = self.name.clone();
        if let Some(argument) = &self.template_argument {
            text = format!("{text}< {argument} >");
        }
        if self.is_pointer {
            text.push('*');
        }
        text
    }
}

fn first_template_argument(arguments: &str) -> &str {
    let mut depth = 0_usize;
    for (position, character) in arguments.char_indices() {
        match character {
            '<' => depth += 1,
            '>' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => return &arguments[..position],
            _ => {}
        }
    }
    arguments
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fixed_array_of_handles_parses_to_its_element_type() {
        let parsed = ParsedType::parse("CHandle< CBaseEntity >[12]");
        assert_eq!(parsed.name, "CHandle");
        assert_eq!(parsed.template_argument.as_deref(), Some("CBaseEntity"));
        assert!(!parsed.is_pointer);
        assert_eq!(parsed.without_array(), "CHandle< CBaseEntity >");
    }

    #[test]
    fn a_template_with_several_arguments_keeps_the_first() {
        let parsed = ParsedType::parse("CUtlVectorEmbeddedNetworkVar< CFoo<int, 3>, Bar >");
        assert_eq!(parsed.template_argument.as_deref(), Some("CFoo<int, 3>"));
    }

    #[test]
    fn a_pointer_is_recognised_after_its_name() {
        let parsed = ParsedType::parse("CBodyComponent*");
        assert_eq!(parsed.name, "CBodyComponent");
        assert!(parsed.is_pointer);
    }
}
