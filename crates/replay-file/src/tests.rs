use std::fs;
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::ops::ControlFlow;
use std::path::Path;

use soular_test_support::TestResult;

use super::{
    archive_path, compress, decoded_size, import_reader, is_archive, is_replay, open,
    open_with_progress, read, reader, resolve,
};

#[test]
fn paths_distinguish_replays_from_unrelated_archives() {
    for name in ["match.dem", "match.DEM", "match.Dem.Zst", "match.dem.zst"] {
        assert!(is_replay(Path::new(name)));
    }
    for name in ["match.zst", "match.dem.bz2", "match.zst.dem.tmp", "dem.zst"] {
        assert!(!is_replay(Path::new(name)));
    }
    assert!(!is_archive(Path::new("match.dem")));
}

#[test]
fn saved_paths_follow_both_migrations_and_prefer_the_requested_file() -> TestResult {
    let directory = tempfile::tempdir()?;
    let raw = directory.path().join("fixture.dem");
    let archive = archive_path(&raw);
    assert_eq!(resolve(&raw), raw);
    fs::write(&archive, [])?;
    assert_eq!(resolve(&raw), archive);
    fs::write(&raw, [])?;
    assert_eq!(resolve(&raw), raw);
    assert_eq!(resolve(&archive), archive);
    fs::remove_file(&archive)?;
    assert_eq!(resolve(&archive), raw);
    let unrelated = raw.with_extension("dem.zip");
    assert_eq!(resolve(&unrelated), unrelated);
    fs::remove_file(&raw)?;
    assert_eq!(resolve(&archive), archive);
    fs::create_dir(&raw)?;
    assert_eq!(resolve(&archive), archive);
    Ok(())
}

#[test]
fn sequential_and_seekable_access_agree_with_the_raw_bytes() -> TestResult {
    let directory = tempfile::tempdir()?;
    let raw = directory.path().join("fixture.dem");
    let archive = archive_path(&raw);
    let bytes = (0..=u16::MAX)
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>()
        .repeat(3);
    fs::write(&raw, &bytes)?;
    compress(fs::File::create(&archive)?, &bytes[..], bytes.len() as u64)?;
    for path in [&raw, &archive] {
        assert_eq!(decoded_size(path)?, bytes.len() as u64);
        assert_eq!(read(path)?, bytes);
        let mut stream = reader(path)?;
        let mut prefix = [0; 7];
        stream.read_exact(&mut prefix)?;
        assert_eq!(prefix, bytes[..7]);
        let mut file = open(path)?;
        assert_eq!(file.stream_position()?, 0);
        file.seek(SeekFrom::End(-7))?;
        let mut suffix = [0; 7];
        file.read_exact(&mut suffix)?;
        assert_eq!(suffix, bytes[bytes.len() - 7..]);
        file.rewind()?;
        file.read_exact(&mut prefix)?;
        assert_eq!(prefix, bytes[..7]);
    }
    assert_eq!(directory.path().read_dir()?.count(), 2);
    Ok(())
}

#[test]
fn canceling_decompression_stops_before_a_corrupt_tail() -> TestResult {
    let directory = tempfile::tempdir()?;
    let archive = directory.path().join("fixture.dem.zst");
    let block_bytes = zstd::zstd_safe::DCtx::out_size();
    let bytes = vec![0; block_bytes * 3];
    let mut compressed = Vec::new();
    compress(&mut compressed, &bytes[..], bytes.len() as u64)?;
    compressed.pop();
    fs::write(&archive, compressed)?;
    let mut progress = Vec::new();
    let error = open_with_progress(&archive, |decoded, total| {
        progress.push((decoded, total));
        if decoded == 0 {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        }
    })
    .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Interrupted);
    assert_eq!(progress.len(), 2);
    assert_eq!(progress[0], (0, bytes.len() as u64));
    assert!((1..=block_bytes as u64).contains(&progress[1].0));
    assert_eq!(progress[1].1, bytes.len() as u64);
    assert_ne!(open(&archive).unwrap_err().kind(), ErrorKind::Interrupted);
    Ok(())
}

#[test]
fn new_archives_are_self_contained_and_readable_with_standard_zstandard() -> TestResult {
    let bytes = b"replay bytes";
    let mut archive = Vec::new();
    compress(&mut archive, &bytes[..], bytes.len() as u64)?;
    assert_eq!(zstd::stream::decode_all(&archive[..])?, bytes);
    assert_eq!(
        zstd::zstd_safe::get_frame_content_size(&archive).ok(),
        Some(Some(bytes.len() as u64))
    );
    assert!(compress(Vec::new(), &bytes[..], 1).is_err());
    assert!(compress(Vec::new(), &bytes[..], u64::MAX).is_err());
    Ok(())
}

#[test]
fn download_import_uses_the_bytes_and_accepts_unpledged_streams() -> TestResult {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("match.dem.bz2");
    let bytes = b"sample demo";
    for input in [bytes.to_vec(), zstd::stream::encode_all(&bytes[..], 1)?] {
        fs::write(&path, input)?;
        let mut recovered = Vec::new();
        import_reader(&path)?.read_to_end(&mut recovered)?;
        assert_eq!(recovered, bytes);
    }
    Ok(())
}

#[test]
fn corrupt_truncated_or_concatenated_archives_never_produce_a_seekable_demo() -> TestResult {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("fixture.dem.zst");
    let mut valid = Vec::new();
    compress(&mut valid, &b"replay"[..], 6)?;
    let mut damaged = valid.clone();
    *damaged.last_mut().ok_or("missing checksum")? ^= 1;
    for invalid in [
        valid[..3].to_vec(),
        valid[..valid.len() - 1].to_vec(),
        damaged,
        [valid.as_slice(), b"trailing"].concat(),
        valid.repeat(2),
        zstd::stream::encode_all(&b"no size"[..], 1)?,
    ] {
        fs::write(&path, invalid)?;
        assert!(open(&path).is_err());
        assert!(read(&path).is_err());
    }
    Ok(())
}
