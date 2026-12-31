use crate::SchemaError;

const VECTOR_TEMPLATES: [&str; 3] = [
    "CNetworkUtlVectorBase",
    "CUtlVector",
    "CUtlVectorEmbeddedNetworkVar",
];
const STRING_ELEMENT: &str = "char";
const NETWORK_VARIABLE_PREFIX: &str = "NetworkVar_";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FieldType {
    pub(crate) text: String,
    pub(crate) name: String,
    pub(crate) template_argument: Option<Box<FieldType>>,
    pub(crate) network_variable: Option<String>,
    pub(crate) element_count: Option<usize>,
}

impl FieldType {
    pub(crate) fn parse(text: &str) -> Result<Self, SchemaError> {
        let mut parser = TypeParser {
            text,
            position_bytes: 0,
        };
        let field_type = parser.parse_type()?;
        parser.skip_spaces();
        if parser.position_bytes != text.len() {
            return Err(parser.invalid_type_error());
        }
        Ok(field_type)
    }

    pub(crate) fn without_repeated_declaration(self, field_name: &str) -> Self {
        let is_repeated_declaration = self.is_vector()
            && self
                .template_argument
                .as_deref()
                .is_some_and(|element_type| {
                    element_type.is_vector()
                        && element_type.network_variable.as_deref() == Some(field_name)
                });
        match self.template_argument {
            Some(element_type) if is_repeated_declaration => *element_type,
            template_argument => Self {
                template_argument,
                ..self
            },
        }
    }

    pub(crate) fn is_vector(&self) -> bool {
        self.element_count.is_none() && VECTOR_TEMPLATES.contains(&self.name.as_str())
    }

    pub(crate) fn is_fixed_string(&self) -> bool {
        self.element_count.is_some() && self.name == STRING_ELEMENT
    }

    pub(crate) fn without_element_count(&self) -> Self {
        Self {
            element_count: None,
            ..self.clone()
        }
    }
}

struct TypeParser<'text> {
    text: &'text str,
    position_bytes: usize,
}

impl TypeParser<'_> {
    fn parse_type(&mut self) -> Result<FieldType, SchemaError> {
        self.skip_spaces();
        let start_position_bytes = self.position_bytes;
        let name = self.parse_name()?;
        self.skip_spaces();
        let (template_argument, network_variable) = if self.consume('<') {
            let argument = self.parse_type()?;
            let network_variable = self.parse_other_template_arguments()?;
            (Some(Box::new(argument)), network_variable)
        } else {
            (None, None)
        };
        self.skip_spaces();
        self.consume('*');
        self.skip_spaces();
        let element_count = if self.consume('[') {
            let element_count = self.parse_element_count()?;
            self.skip_spaces();
            if !self.consume(']') {
                return Err(self.invalid_type_error());
            }
            Some(element_count)
        } else {
            None
        };
        Ok(FieldType {
            text: self.text[start_position_bytes..self.position_bytes]
                .trim_end()
                .to_string(),
            name,
            template_argument,
            network_variable,
            element_count,
        })
    }

    fn parse_name(&mut self) -> Result<String, SchemaError> {
        let start_position_bytes = self.position_bytes;
        while let Some(character) = self.peek() {
            let is_scope = character == ':' && self.text[self.position_bytes..].starts_with("::");
            if is_scope {
                self.position_bytes += 2;
            } else if character.is_ascii_alphanumeric() || character == '_' {
                self.position_bytes += 1;
            } else {
                break;
            }
        }
        if self.position_bytes == start_position_bytes {
            return Err(self.invalid_type_error());
        }
        Ok(self.text[start_position_bytes..self.position_bytes].to_string())
    }

    fn parse_element_count(&mut self) -> Result<usize, SchemaError> {
        self.skip_spaces();
        let start_position_bytes = self.position_bytes;
        while self
            .peek()
            .is_some_and(|character| character.is_ascii_digit())
        {
            self.position_bytes += 1;
        }
        self.text[start_position_bytes..self.position_bytes]
            .parse()
            .map_err(|_| self.invalid_type_error())
    }

    fn parse_other_template_arguments(&mut self) -> Result<Option<String>, SchemaError> {
        let mut network_variable = None;
        let mut argument_start_position_bytes = self.position_bytes;
        let mut depth = 1_usize;
        while let Some(character) = self.peek() {
            let argument = self.text[argument_start_position_bytes..self.position_bytes].trim();
            self.position_bytes += character.len_utf8();
            let is_argument_end = depth == 1 && (character == ',' || character == '>');
            if is_argument_end {
                if let Some(variable) = argument.strip_prefix(NETWORK_VARIABLE_PREFIX) {
                    network_variable = Some(variable.to_string());
                }
                argument_start_position_bytes = self.position_bytes;
            }
            match character {
                '<' => depth += 1,
                '>' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(network_variable);
                    }
                }
                _ => {}
            }
        }
        Err(self.invalid_type_error())
    }

    fn skip_spaces(&mut self) {
        while self.peek() == Some(' ') {
            self.position_bytes += 1;
        }
    }

    fn consume(&mut self, expected: char) -> bool {
        if self.peek() == Some(expected) {
            self.position_bytes += 1;
            true
        } else {
            false
        }
    }

    fn peek(&self) -> Option<char> {
        self.text[self.position_bytes..].chars().next()
    }

    fn invalid_type_error(&self) -> SchemaError {
        SchemaError::InvalidFieldType {
            field_type: self.text.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use soular_test_support::TestResult;

    use super::*;

    const ACTIVE_EVENTS_TYPE: &str = "CNetworkUtlVectorBase< CNetworkUtlVectorBase< EEvent, NetworkVar_m_vecActiveEvents , -1, int > >";

    #[test]
    fn plain_pointer_and_array_types_parse() -> TestResult {
        let plain = FieldType::parse("uint16")?;
        assert_eq!(plain.name, "uint16");
        assert!(plain.element_count.is_none());
        assert_eq!(
            FieldType::parse("CPlayer_CameraServices*")?.name,
            "CPlayer_CameraServices"
        );
        let array = FieldType::parse("CHandle< CBaseEntity >[10]")?;
        assert_eq!(array.element_count, Some(10));
        assert_eq!(
            array.template_argument.ok_or("no template argument")?.name,
            "CBaseEntity"
        );
        Ok(())
    }

    #[test]
    fn nested_templates_with_extra_arguments_keep_the_first_argument() -> TestResult {
        let field_type = FieldType::parse(ACTIVE_EVENTS_TYPE)?;
        assert!(field_type.is_vector());
        let inner = field_type.template_argument.ok_or("no template argument")?;
        assert!(inner.is_vector());
        assert_eq!(
            inner.template_argument.ok_or("no template argument")?.name,
            "EEvent"
        );
        Ok(())
    }

    #[test]
    fn a_vector_of_the_fields_own_declaration_is_that_declaration() -> TestResult {
        let field_type =
            FieldType::parse(ACTIVE_EVENTS_TYPE)?.without_repeated_declaration("m_vecActiveEvents");
        assert_eq!(
            field_type.text,
            "CNetworkUtlVectorBase< EEvent, NetworkVar_m_vecActiveEvents , -1, int >"
        );
        assert!(field_type.is_vector());
        assert_eq!(
            field_type
                .template_argument
                .ok_or("no template argument")?
                .name,
            "EEvent"
        );
        Ok(())
    }

    #[test]
    fn a_vector_of_another_fields_declaration_stays_a_vector_of_vectors() -> TestResult {
        let field_type =
            FieldType::parse(ACTIVE_EVENTS_TYPE)?.without_repeated_declaration("m_vecOtherEvents");
        assert_eq!(field_type.text, ACTIVE_EVENTS_TYPE);
        assert!(
            field_type
                .template_argument
                .ok_or("no template argument")?
                .is_vector()
        );
        Ok(())
    }

    #[test]
    fn a_plain_vector_keeps_its_type() -> TestResult {
        let text = "CNetworkUtlVectorBase< CHandle< CBaseEntity > >";
        let field_type = FieldType::parse(text)?.without_repeated_declaration("m_hTargets");
        assert_eq!(field_type.text, text);
        assert_eq!(
            field_type
                .template_argument
                .ok_or("no template argument")?
                .name,
            "CHandle"
        );
        Ok(())
    }

    #[test]
    fn scoped_names_are_one_name() -> TestResult {
        let field_type = FieldType::parse("CCitadel_Ability_Baba_BubblingBrew::EState")?;
        assert_eq!(
            field_type.name,
            "CCitadel_Ability_Baba_BubblingBrew::EState"
        );
        Ok(())
    }

    #[test]
    fn char_arrays_are_strings_not_arrays() -> TestResult {
        assert!(FieldType::parse("char[128]")?.is_fixed_string());
        assert!(!FieldType::parse("uint8[4]")?.is_fixed_string());
        Ok(())
    }

    #[test]
    fn malformed_types_are_errors() {
        for text in [
            "",
            "CHandle< CBaseEntity",
            "uint8[",
            "uint8[N]",
            "a b",
            "<int>",
        ] {
            assert!(
                FieldType::parse(text).is_err(),
                "{text:?}: parsing should fail"
            );
        }
    }
}
