use std::io::Write;

use soular_definitions::GameDataStore;

use crate::error::{CheckError, XtaskError};
use crate::files::write_line;

pub(crate) fn verify(store: &GameDataStore, output: &mut impl Write) -> Result<(), XtaskError> {
    let check = store.check()?;
    for problem in &check.problems {
        write_line(output, &format!("problem: {problem}"))?;
    }
    write_line(
        output,
        &format!(
            "{} game versions, {} stored files: {} problems",
            check.game_version_count,
            check.stored_file_count,
            check.problems.len()
        ),
    )?;
    if check.problems.is_empty() {
        Ok(())
    } else {
        Err(CheckError::GameData {
            problem_count: check.problems.len(),
        }
        .into())
    }
}
