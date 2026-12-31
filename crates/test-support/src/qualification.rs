use std::io::Write;
use std::path::Path;

pub const QUALIFICATION_DIRECTORY_VARIABLE: &str = "SOULAR_QUALIFICATION_DIRECTORY";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QualificationComponent {
    SourceInventory,
    ProtobufDefinitions,
    ProtobufReplays,
    DemoAudit,
    NativeSources,
    NativeOracles,
}

impl QualificationComponent {
    pub const ALL: [Self; 6] = [
        Self::SourceInventory,
        Self::ProtobufDefinitions,
        Self::ProtobufReplays,
        Self::DemoAudit,
        Self::NativeSources,
        Self::NativeOracles,
    ];

    pub const fn file_name(self) -> &'static str {
        match self {
            Self::SourceInventory => "source-inventory.json",
            Self::ProtobufDefinitions => "protobuf-definitions.json",
            Self::ProtobufReplays => "protobuf-replays.json",
            Self::DemoAudit => "demo-audit.json",
            Self::NativeSources => "native-sources.json",
            Self::NativeOracles => "native-oracles.json",
        }
    }
}

/// Writes one component when the runner sets its qualification directory; refuses replacement.
pub fn write_qualification_report(
    component: QualificationComponent,
    document: &[u8],
) -> std::io::Result<()> {
    let Some(directory) = std::env::var_os(QUALIFICATION_DIRECTORY_VARIABLE) else {
        return Ok(());
    };
    write_component(Path::new(&directory), component, document)
}

fn write_component(
    directory: &Path,
    component: QualificationComponent,
    document: &[u8],
) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(directory.join(component.file_name()))?;
    file.write_all(document)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{TemporaryDirectory, TestResult};

    #[test]
    fn component_documents_are_exact_and_cannot_replace_an_earlier_result() -> TestResult {
        let scratch = TemporaryDirectory::new("qualification-component-document")?;
        let document = b"{\"checked_fields\":17}\n";
        write_component(
            scratch.path(),
            QualificationComponent::ProtobufDefinitions,
            document,
        )?;
        let result = write_component(
            scratch.path(),
            QualificationComponent::ProtobufDefinitions,
            b"{}",
        );
        assert_eq!(
            result.err().ok_or("replacement succeeded")?.kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert_eq!(
            std::fs::read(
                scratch
                    .path()
                    .join(QualificationComponent::ProtobufDefinitions.file_name())
            )?,
            document
        );
        Ok(())
    }
}
