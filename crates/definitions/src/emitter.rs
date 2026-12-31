use std::fmt::{self, Write as _};

#[derive(Debug, Default)]
pub struct Emitter {
    text: String,
}

impl Emitter {
    pub fn line(&mut self, line: impl fmt::Display) {
        self.text(line);
        self.text.push('\n');
    }

    pub fn text(&mut self, text: impl fmt::Display) {
        let _ = write!(self.text, "{text}");
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn into_string(self) -> String {
        self.text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_of_format_arguments_equals_the_line_of_its_text() {
        let name = "v6711";
        let mut formatted = Emitter::default();
        formatted.line(format_args!("pub mod {name} {{"));
        let mut written = Emitter::default();
        written.line("pub mod v6711 {");
        assert_eq!(formatted.as_str(), written.as_str());
        assert_eq!(formatted.into_string(), "pub mod v6711 {\n");
    }
}
