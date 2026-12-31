use std::io::{Cursor, Read};
use std::sync::OnceLock;

use proptest::collection::vec;
use proptest::prelude::*;
use soular_corpus::Corpus;
use soular_demo::Demo;
use soular_demo::frames::ContainerLimits;
use soular_demo_audit::{AuditOptions, AuditReadError, AuditReader};

const BYTES_PER_MEBIBYTE: usize = 1 << 20;
const PREFIX_SIZE_BYTES: usize = 2 * BYTES_PER_MEBIBYTE;
const CORRUPTION_LIMITS: ContainerLimits = ContainerLimits {
    max_encoded_body_size_bytes: 4 * BYTES_PER_MEBIBYTE,
    max_decoded_body_size_bytes: 16 * BYTES_PER_MEBIBYTE,
};

fn real_prefix() -> Result<Option<&'static [u8]>, String> {
    static PREFIX: OnceLock<Result<Option<Vec<u8>>, String>> = OnceLock::new();
    PREFIX
        .get_or_init(|| {
            let Some(demo) = Corpus::open_workspace()
                .and_then(|corpus| corpus.regression_demo())
                .map_err(|error| format!("the corpus does not open: {error}"))?
            else {
                return Ok(None);
            };
            let mut prefix = Vec::new();
            soular_replay_file::reader(&demo.path)
                .and_then(|file| file.take(PREFIX_SIZE_BYTES as u64).read_to_end(&mut prefix))
                .map(|_| Some(prefix))
                .map_err(|error| format!("the fixed regression demo is unreadable: {error}"))
        })
        .as_ref()
        .map(Option::as_deref)
        .map_err(Clone::clone)
}

fn corrupt(prefix: &[u8], corruptions: Vec<(prop::sample::Index, u8)>) -> Vec<u8> {
    let mut corrupted = prefix.to_vec();
    for (position, byte) in corruptions {
        let index = position.index(corrupted.len());
        corrupted[index] = byte;
    }
    corrupted
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn corrupted_real_demos_never_panic_in_the_audit_reader(
        corruptions in vec((any::<prop::sample::Index>(), any::<u8>()), 1..16),
    ) {
        let Some(prefix) = real_prefix().map_err(TestCaseError::fail)? else { return Ok(()) };
        let corrupted = corrupt(prefix, corruptions);
        let Ok(demo) = Demo::with_limits(Cursor::new(corrupted), CORRUPTION_LIMITS) else { return Ok(()) };
        let Ok(mut audit_reader) = AuditReader::from_demo(demo, AuditOptions::default()) else { return Ok(()) };
        loop {
            match audit_reader.next_batch() {
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(_) => {
                    prop_assert!(
                        matches!(audit_reader.next_batch(), Err(AuditReadError::AfterError)),
                        "a read after an audit error"
                    );
                    break;
                }
            }
        }
    }
}
