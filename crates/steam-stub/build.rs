use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::PathBuf;

const EXPORTS_PATH: &str = "exports.txt";
const OUTPUT_FILE_NAME: &str = "exports.rs";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo::rerun-if-changed={EXPORTS_PATH}");
    let exports = std::fs::read_to_string(EXPORTS_PATH)?;
    let mut function_names = BTreeSet::new();
    for (index, line) in exports.lines().enumerate() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let [_, function_name] = words.as_slice() else {
            return Err(format!(
                "{EXPORTS_PATH} line {}: expected `library function`, found {line:?}",
                index + 1
            )
            .into());
        };
        function_names.insert(*function_name);
    }
    let mut source = String::new();
    for function_name in function_names {
        writeln!(
            source,
            "#[unsafe(no_mangle)]\nextern \"C\" fn {function_name}() -> usize {{\n    0\n}}"
        )?;
    }
    let output_directory = PathBuf::from(std::env::var("OUT_DIR")?);
    std::fs::write(output_directory.join(OUTPUT_FILE_NAME), source)?;
    Ok(())
}
