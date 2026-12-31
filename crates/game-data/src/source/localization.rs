use std::collections::BTreeMap;

use super::SourceError;

const INVALID_LOCALIZATION: SourceError = SourceError::Invalid("invalid English localization");

#[derive(Debug, PartialEq, Eq)]
enum Token {
    Quoted(String),
    Open,
    Close,
}

#[derive(Debug)]
struct Tokens<'text>(&'text str);

impl Tokens<'_> {
    fn next(&mut self) -> Result<Option<Token>, SourceError> {
        self.0 = self.0.trim_start();
        while let Some(comment) = self.0.strip_prefix("//") {
            self.0 = comment
                .split_once('\n')
                .map_or("", |(_, rest)| rest.trim_start());
        }
        let Some(first) = self.0.chars().next() else {
            return Ok(None);
        };
        self.0 = &self.0[first.len_utf8()..];
        Ok(Some(match first {
            '{' => Token::Open,
            '}' => Token::Close,
            '"' => Token::Quoted(self.quoted()?),
            _ => return Err(INVALID_LOCALIZATION),
        }))
    }

    fn quoted(&mut self) -> Result<String, SourceError> {
        let mut value = String::new();
        let mut characters = self.0.chars();
        while let Some(character) = characters.next() {
            match character {
                '"' => {
                    self.0 = characters.as_str();
                    return Ok(value);
                }
                '\\' => value.push(match characters.next() {
                    Some('\\') => '\\',
                    Some('"') => '"',
                    Some('n') => '\n',
                    Some('r') => '\r',
                    Some('t') => '\t',
                    _ => return Err(INVALID_LOCALIZATION),
                }),
                _ => value.push(character),
            }
        }
        Err(INVALID_LOCALIZATION)
    }

    fn english(&mut self) -> Result<(), SourceError> {
        match self.next()? {
            Some(Token::Quoted(language)) if language.eq_ignore_ascii_case("english") => Ok(()),
            _ => Err(INVALID_LOCALIZATION),
        }
    }

    fn expect(&mut self, token: Token) -> Result<(), SourceError> {
        if self.next()? == Some(token) {
            Ok(())
        } else {
            Err(INVALID_LOCALIZATION)
        }
    }
}

pub fn english_hero_names(text: &str) -> Result<BTreeMap<String, String>, SourceError> {
    selected_tokens(text, |key| key.strip_suffix(":n"))
}

pub fn english_localization(
    text: &str,
    include: impl Fn(&str) -> bool,
) -> Result<BTreeMap<String, String>, SourceError> {
    selected_tokens(text, |key| include(key).then_some(key))
}

fn selected_tokens(
    text: &str,
    select: impl Fn(&str) -> Option<&str>,
) -> Result<BTreeMap<String, String>, SourceError> {
    let mut tokens = Tokens(text.trim_start_matches('\u{feff}'));
    tokens.expect(Token::Quoted("lang".to_owned()))?;
    tokens.expect(Token::Open)?;
    tokens.expect(Token::Quoted("Language".to_owned()))?;
    tokens.english()?;
    match tokens.next()? {
        Some(Token::Quoted(key)) if key == "Tokens" => {}
        Some(Token::Quoted(key)) if key == "Language_search" => {
            tokens.english()?;
            tokens.expect(Token::Quoted("Tokens".to_owned()))?;
        }
        _ => return Err(INVALID_LOCALIZATION),
    }
    tokens.expect(Token::Open)?;
    let mut names = BTreeMap::new();
    loop {
        match tokens.next()? {
            Some(Token::Close) => break,
            Some(Token::Quoted(key)) => {
                let Some(Token::Quoted(value)) = tokens.next()? else {
                    return Err(INVALID_LOCALIZATION);
                };
                if let Some(name) = select(&key)
                    && names.insert(name.to_owned(), value).is_some()
                {
                    return Err(SourceError::Invalid("duplicate English localization token"));
                }
            }
            _ => return Err(INVALID_LOCALIZATION),
        }
    }
    tokens.expect(Token::Close)?;
    if tokens.next()?.is_some() {
        return Err(INVALID_LOCALIZATION);
    }
    Ok(names)
}
