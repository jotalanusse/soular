use std::io::Write;

use soular_definitions::GameDataStore;

use crate::error::{CheckError, FileError, XtaskError};
use crate::files::write_line;

#[derive(Clone, Copy)]
pub(crate) enum GcMode {
    Report,
    Apply,
}

pub(crate) fn remove_unreferenced(
    store: &GameDataStore,
    mode: GcMode,
    output: &mut impl Write,
) -> Result<(), XtaskError> {
    let mut unreferenced = match store.unreferenced_files()? {
        Ok(unreferenced) => unreferenced,
        Err(problems) => {
            if let Some(problem) = problems.first() {
                write_line(output, &format!("problem: {problem}"))?;
            }
            return Err(CheckError::GameData {
                problem_count: problems.len(),
            }
            .into());
        }
    };
    let assets = store.stores().assets();
    unreferenced.extend(soular_store::partial_files(&assets).map_err(|source| {
        FileError::FileUnreadable {
            path: assets,
            source,
        }
    })?);
    let apply = matches!(mode, GcMode::Apply);
    for path in &unreferenced {
        let action = if apply {
            soular_store::remove_object(path).map_err(|source| FileError::FileUnwritable {
                path: path.clone(),
                source,
            })?;
            "removed"
        } else {
            "unreferenced"
        };
        write_line(output, &format!("{action} {}", path.display()))?;
    }
    write_line(
        output,
        &format!(
            "{} {} files",
            unreferenced.len(),
            if apply { "removed" } else { "unreferenced" }
        ),
    )
}
