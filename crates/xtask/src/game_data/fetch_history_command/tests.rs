use super::*;

const LIST: &str = "11 November 2026 – 21:37:11 UTC    yesterday    4534104682050373067    \n6 November 2026 – 00:50:34 UTC    7 days ago    2693602205848239566    \nnot a manifest line\n1 January 2026 – 00:00:00 UTC    10 months ago    1\n";

fn commit(first_committed_at: i64) -> ForkCommit {
    ForkCommit {
        hash: String::new(),
        first_committed_at,
    }
}

#[test]
fn recorded_manifests_must_cover_the_entire_requested_range() {
    let version = GameVersion(6894);
    let manifest_id = "806741827768480158".parse().expect("valid manifest ID");
    let recorded = BTreeMap::from([(
        version,
        DepotManifest {
            manifest_id,
            files: Vec::new(),
        },
    )]);
    assert_eq!(
        recorded_versions([version].into_iter(), &recorded),
        Some(vec![(version, manifest_id)])
    );
    assert_eq!(
        recorded_versions([version, GameVersion(6895)].into_iter(), &recorded),
        None
    );
}

#[test]
fn the_list_is_read_oldest_first_with_utc_times() {
    let published = parse_steamdb_list(LIST);
    assert_eq!(published.len(), 3);
    assert_eq!(
        published[0],
        PublishedManifest {
            published_at: 1_767_225_600,
            manifest_id: DepotManifestId::new(std::num::NonZeroU64::MIN),
        }
    );
    assert_eq!(published[2].manifest_id.get(), 4_534_104_682_050_373_067);
    assert_eq!(published[2].published_at, 1_794_433_031);
}

#[test]
fn a_version_gets_the_newest_manifest_published_before_its_commit() {
    let published = parse_steamdb_list(LIST);
    let commits = BTreeMap::from([
        (GameVersion(1), commit(1_767_225_599)),
        (GameVersion(2), commit(1_767_225_600)),
        (GameVersion(3), commit(1_794_433_030)),
        (GameVersion(4), commit(1_794_433_031)),
    ]);
    let mapped = map_versions(&commits, &published);
    assert_eq!(mapped.get(&GameVersion(1)), None);
    assert_eq!(mapped.get(&GameVersion(2)).map(|id| id.get()), Some(1));
    assert_eq!(
        mapped.get(&GameVersion(3)).map(|id| id.get()),
        Some(2_693_602_205_848_239_566)
    );
    assert_eq!(
        mapped.get(&GameVersion(4)).map(|id| id.get()),
        Some(4_534_104_682_050_373_067)
    );
}
