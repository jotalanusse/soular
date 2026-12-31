use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use markdown::{ParseOptions, mdast::Node};

use crate::error::{CheckError, XtaskError};
use crate::files::{directory_entries, read_text, repository_files, write_line};
use crate::paths::CRATES_DIRECTORY;

const LOCAL_STORE_DIRECTORIES: [&str; 4] = [
    "stores/artwork",
    "stores/assets",
    "stores/libraries",
    "stores/presentation",
];
const PATH_PREFIXES: &[&str] = &[
    "crates/",
    "stores/",
    "corpus/",
    "tools/",
    "packaging/",
    ".github/",
    ".cargo/",
];
const ROOT_FILES: &[&str] = &[
    "README.md",
    "Cargo.toml",
    "Cargo.lock",
    "clippy.toml",
    "rust-toolchain.toml",
    ".gitattributes",
    ".gitignore",
    "LICENSE",
    "NOTICE",
];
const PLACEHOLDER_CHARACTERS: [char; 9] = ['<', '>', '*', '{', '}', '…', ' ', '|', '$'];
const REPOSITORY: &str = "https://github.com/jotalanusse/soular/";
const WIKI_HOME: &str = "Home";
const WIKI_SIDEBAR: &str = "_Sidebar";

#[derive(Debug, Default)]
struct Document {
    anchors: BTreeSet<String>,
    links: Vec<Link>,
    paths: Vec<String>,
}

impl Document {
    fn parse(file: &Path, text: &str, problems: &mut Vec<String>) -> Self {
        let mut document = Self::default();
        match markdown::to_mdast(text, &ParseOptions::gfm()) {
            Ok(root) => {
                let mut definitions = BTreeMap::new();
                collect_definitions(&root, &mut definitions);
                document.visit(&root, &definitions);
            }
            Err(error) => problems.push(format!("{}: {error}", file.display())),
        }
        document
    }

    fn visit(&mut self, node: &Node, definitions: &BTreeMap<&str, &str>) {
        if let Node::Heading(_) = node {
            let slug: String = node
                .to_string()
                .trim()
                .chars()
                .filter_map(|character| match character {
                    ' ' => Some('-'),
                    '-' | '_' => Some(character),
                    _ => character.is_alphanumeric().then_some(character),
                })
                .flat_map(char::to_lowercase)
                .collect();
            let mut anchor = slug.clone();
            let mut repeat = 0;
            while !self.anchors.insert(anchor.clone()) {
                repeat += 1;
                anchor = format!("{slug}-{repeat}");
            }
        }
        if let Node::InlineCode(code) = node
            && is_repository_path(&code.value)
        {
            self.paths
                .push(code.value.split(':').next().unwrap_or_default().to_owned());
        }
        let target = if let Node::Link(link) = node {
            Some(link.url.as_str())
        } else if let Node::Image(image) = node {
            Some(image.url.as_str())
        } else if let Node::LinkReference(link) = node {
            definitions.get(link.identifier.as_str()).copied()
        } else if let Node::ImageReference(image) = node {
            definitions.get(image.identifier.as_str()).copied()
        } else {
            None
        };
        if let Some(target) = target {
            self.links.push(Link {
                target: target.to_owned(),
                is_navigation: matches!(node, Node::Link(_) | Node::LinkReference(_)),
                line_number: node.position().map_or(1, |position| position.start.line),
            });
        }
        if let Some(children) = node.children() {
            for child in children {
                self.visit(child, definitions);
            }
        }
    }
}

#[derive(Debug)]
enum Destination<'link> {
    Relative(&'link str),
    Source(&'link str),
    Directory(&'link str),
    Wiki(&'link str),
    External,
}

#[derive(Debug)]
struct Link {
    target: String,
    is_navigation: bool,
    line_number: usize,
}

impl Link {
    fn destination(&self) -> (Destination<'_>, Option<&str>) {
        let (path, fragment) = match self.target.split_once('#') {
            Some((path, anchor)) => (path, Some(anchor)),
            None => (self.target.as_str(), None),
        };
        let path = path.split_once('?').map_or(path, |(path, _)| path);
        let destination = if let Some(route) = path.strip_prefix(REPOSITORY) {
            if matches!(route, "wiki" | "wiki/") {
                Destination::Wiki(WIKI_HOME)
            } else if let Some(page) = route.strip_prefix("wiki/") {
                Destination::Wiki(page)
            } else if let Some(path) = route.strip_prefix("blob/main/") {
                Destination::Source(path)
            } else if let Some(path) = route.strip_prefix("tree/main/") {
                Destination::Directory(path)
            } else {
                Destination::External
            }
        } else if path.contains("://") || path.starts_with("mailto:") {
            Destination::External
        } else {
            Destination::Relative(path)
        };
        (destination, fragment)
    }

    fn problem(&self, file: &Path) -> String {
        format!(
            "{}:{}: broken link to `{}`",
            file.display(),
            self.line_number,
            self.target
        )
    }
}

pub(crate) fn check(
    root: &Path,
    wiki: Option<&Path>,
    output: &mut impl Write,
) -> Result<(), XtaskError> {
    let problems = problems(root, wiki)?;
    for problem in &problems {
        write_line(output, &format!("problem: {problem}"))?;
    }
    write_line(output, &format!("docs check: {} problems", problems.len()))?;
    if problems.is_empty() {
        Ok(())
    } else {
        Err(CheckError::Docs {
            problem_count: problems.len(),
        }
        .into())
    }
}

fn collect_definitions<'a>(node: &'a Node, definitions: &mut BTreeMap<&'a str, &'a str>) {
    if let Node::Definition(definition) = node {
        definitions
            .entry(&definition.identifier)
            .or_insert(&definition.url);
    }
    if let Some(children) = node.children() {
        for child in children {
            collect_definitions(child, definitions);
        }
    }
}

fn problems(root: &Path, wiki: Option<&Path>) -> Result<Vec<String>, XtaskError> {
    let files: Vec<_> = repository_files(root)?
        .into_iter()
        .filter(|file| root.join(file).is_file())
        .collect();
    let mut problems = Vec::new();
    let mut documents = BTreeMap::new();
    for file in &files {
        if file.extension().is_some_and(|extension| extension == "md") {
            let text = read_text(&root.join(file))?;
            let document = Document::parse(file, &text, &mut problems);
            documents.insert(file.clone(), document);
        } else if file.starts_with(CRATES_DIRECTORY) && file.ends_with("Cargo.toml") {
            check_description_paths(file, &read_text(&root.join(file))?, &files, &mut problems);
        }
    }
    let pages = wiki
        .map(|root| read_wiki(root, &mut problems))
        .transpose()?;
    check_links(&documents, &files, pages.as_ref(), &mut problems);
    Ok(problems)
}

fn check_links(
    documents: &BTreeMap<PathBuf, Document>,
    files: &[PathBuf],
    wiki: Option<&BTreeMap<String, Document>>,
    problems: &mut Vec<String>,
) {
    let mut navigation = BTreeMap::<&str, Vec<&str>>::new();
    let repository = documents
        .iter()
        .map(|(file, page)| (file.clone(), None, page));
    let chapters = wiki.into_iter().flatten().map(|(name, page)| {
        (
            PathBuf::from(format!("{name}.md")),
            Some(name.as_str()),
            page,
        )
    });
    for (file, name, document) in repository.chain(chapters) {
        if name.is_none() {
            for path in &document.paths {
                if !files.iter().any(|entry| entry.starts_with(path)) {
                    problems.push(format!("{}: `{path}` does not exist", file.display()));
                }
            }
        }
        for link in &document.links {
            let (destination, fragment) = link.destination();
            let has_heading =
                |page: &Document| fragment.is_none_or(|anchor| page.anchors.contains(anchor));
            let found = match destination {
                Destination::External => continue,
                Destination::Source(path) => {
                    files.contains(&PathBuf::from(path))
                        && documents.get(Path::new(path)).is_none_or(has_heading)
                }
                Destination::Directory(path) => files
                    .iter()
                    .any(|entry| entry != Path::new(path) && entry.starts_with(path)),
                Destination::Relative(path) if name.is_none() => repository_target(&file, path)
                    .is_some_and(|target| {
                        if let Some(other) = documents.get(&target) {
                            has_heading(other)
                        } else {
                            files.iter().any(|entry| entry.starts_with(&target))
                        }
                    }),
                Destination::Wiki(path) | Destination::Relative(path) => {
                    let Some(pages) = wiki else { continue };
                    let target = if path.is_empty() {
                        name.unwrap_or_default()
                    } else {
                        path
                    };
                    let valid = path != WIKI_SIDEBAR && pages.get(target).is_some_and(has_heading);
                    if let Some(name) = name
                        && link.is_navigation
                        && valid
                        && !path.is_empty()
                    {
                        navigation.entry(name).or_default().push(path);
                    }
                    valid
                }
            };
            if !found || link.target.is_empty() {
                problems.push(link.problem(&file));
            }
        }
    }
    if let Some(pages) = wiki {
        check_navigation(pages, &navigation, problems);
    }
}

fn repository_target(file: &Path, path: &str) -> Option<PathBuf> {
    if path.is_empty() {
        return Some(file.to_path_buf());
    }
    let mut target = file.parent()?.to_path_buf();
    for part in Path::new(path).components() {
        match part {
            Component::Prefix(_) => return None,
            Component::RootDir => target.clear(),
            Component::CurDir => {}
            Component::ParentDir => {
                if !target.pop() {
                    return None;
                }
            }
            Component::Normal(name) => target.push(name),
        }
    }
    Some(target)
}

fn is_repository_path(quoted: &str) -> bool {
    let is_placeholder = quoted.contains(PLACEHOLDER_CHARACTERS) || quoted.contains("..");
    let looks_like_path = PATH_PREFIXES
        .iter()
        .any(|prefix| quoted.starts_with(prefix))
        || ROOT_FILES.contains(&quoted);
    looks_like_path
        && !is_placeholder
        && !LOCAL_STORE_DIRECTORIES
            .iter()
            .any(|archive| Path::new(quoted).starts_with(archive))
}

fn check_description_paths(
    manifest: &Path,
    text: &str,
    files: &[PathBuf],
    problems: &mut Vec<String>,
) {
    for (index, line) in text.lines().enumerate() {
        let Some(description) = line.strip_prefix("description = ") else {
            continue;
        };
        for word in description.split_whitespace() {
            let path = word.trim_matches(['"', '`', '(', ')', '.', ',', ';', ':']);
            if path.ends_with('/') && !files.iter().any(|file| file.starts_with(path)) {
                problems.push(format!(
                    "{}:{}: the description names {path}, which holds no file of the repository",
                    manifest.display(),
                    index + 1,
                ));
            }
        }
    }
}

fn read_wiki(
    root: &Path,
    problems: &mut Vec<String>,
) -> Result<BTreeMap<String, Document>, XtaskError> {
    let mut pages = BTreeMap::new();
    for file in directory_entries(root)? {
        if file.extension().is_none_or(|extension| extension != "md") {
            continue;
        }
        let Some(name) = file.file_stem().and_then(|name| name.to_str()) else {
            problems.push(format!("{}: invalid wiki page name", file.display()));
            continue;
        };
        if file.is_symlink() || !file.is_file() {
            problems.push(format!("{}: expected a regular wiki page", file.display()));
            continue;
        }
        let text = read_text(&file)?;
        if text.trim().is_empty() {
            problems.push(format!("{}: empty wiki page", file.display()));
        }
        pages.insert(name.to_owned(), Document::parse(&file, &text, problems));
    }
    for name in [WIKI_HOME, WIKI_SIDEBAR] {
        if !pages.contains_key(name) {
            problems.push(format!("{}: missing {name}.md", root.display()));
        }
    }
    Ok(pages)
}

fn check_navigation(
    pages: &BTreeMap<String, Document>,
    links: &BTreeMap<&str, Vec<&str>>,
    problems: &mut Vec<String>,
) {
    if pages.contains_key(WIKI_SIDEBAR) && !links.contains_key(WIKI_SIDEBAR) {
        problems.push(format!("{WIKI_SIDEBAR}.md: missing links to wiki pages"));
    }
    let mut pending = vec![WIKI_SIDEBAR, WIKI_HOME];
    let mut visited = BTreeSet::new();
    while let Some(name) = pending.pop() {
        if visited.insert(name)
            && let Some(targets) = links.get(name)
        {
            pending.extend(targets);
        }
    }
    for name in pages.keys() {
        if !visited.contains(name.as_str()) {
            problems.push(format!("{name}.md: unreachable from Home and the sidebar"));
        }
    }
}

#[cfg(test)]
mod tests {
    use soular_test_support::{TemporaryDirectory, TestResult};

    use super::*;
    use crate::paths::workspace_root;

    #[test]
    fn the_repository_docs_pass_the_check() {
        let mut output = Vec::new();
        let result = check(&workspace_root(), None, &mut output);
        assert!(result.is_ok(), "{}", String::from_utf8_lossy(&output));
    }

    #[test]
    fn links_paths_and_placeholders_are_told_apart() {
        let files = [
            "README.md",
            "tools/README.md",
            "tools/tool.rs",
            "Cargo.toml",
        ]
        .map(PathBuf::from);
        let mut problems = Vec::new();
        let source = "# Own\n\n[ok](../README.md#the-status-line-and-more) [duplicate](../README.md#twice-1) [bad](../README.md#missing) [local](#own) [outside](../../README.md)\n\n[relative](tool.rs) [root](/Cargo.toml) [external](https://example.com) ![image](missing.png)\n\n`crates/missing.rs` `tools/tool.rs` `stores/assets/catalog` `crates/<name>/Cargo.toml` `[example](missing.md)`\n\n~~~~\n```\n[ignored](missing.md)\n~~~~";
        let target = "# The `Status:` line, and [more](tools/)\n\n## Twice\n\n## Twice\n";
        let documents = BTreeMap::from([
            (
                files[0].clone(),
                Document::parse(&files[0], target, &mut problems),
            ),
            (
                files[1].clone(),
                Document::parse(&files[1], source, &mut problems),
            ),
        ]);
        check_links(&documents, &files, None, &mut problems);
        assert_eq!(
            problems,
            [
                "tools/README.md: `crates/missing.rs` does not exist",
                "tools/README.md:3: broken link to `../README.md#missing`",
                "tools/README.md:3: broken link to `../../README.md`",
                "tools/README.md:5: broken link to `missing.png`",
            ]
        );
    }

    #[test]
    fn wiki_pages_must_be_linked_and_every_fragment_must_exist() -> TestResult {
        let directory = TemporaryDirectory::new("wiki-links")?;
        let root = directory.path();
        std::fs::write(
            root.join("Home.md"),
            "[Read][guide]\n\n[guide]: Guide#the-first-step",
        )?;
        std::fs::write(root.join("_Sidebar.md"), "[Home](Home)")?;
        std::fs::write(root.join("Guide.md"), "## The *first* step\n\n[Next](Next)")?;
        std::fs::write(root.join("Next.md"), "[Back](Guide)")?;
        let mut problems = Vec::new();
        let pages = read_wiki(root, &mut problems)?;
        check_links(&BTreeMap::new(), &[], Some(&pages), &mut problems);
        assert!(problems.is_empty(), "{problems:?}");

        std::fs::write(
            root.join("Home.md"),
            "[Missing](Missing) [Outside](../Guide) ![Preview](Guide)\n\n[unused]: Next",
        )?;
        std::fs::write(root.join("_Sidebar.md"), "[Home](Home) [Wrong](Home#gone)")?;
        let pages = read_wiki(root, &mut problems)?;
        check_links(&BTreeMap::new(), &[], Some(&pages), &mut problems);
        assert_eq!(
            problems,
            [
                "Home.md:1: broken link to `Missing`",
                "Home.md:1: broken link to `../Guide`",
                "_Sidebar.md:1: broken link to `Home#gone`",
                "Guide.md: unreachable from Home and the sidebar",
                "Next.md: unreachable from Home and the sidebar",
            ]
        );
        Ok(())
    }

    #[test]
    fn canonical_links_are_checked_against_the_two_local_checkouts() {
        let mut problems = Vec::new();
        let files = ["README.md", "crates/a/src/lib.rs"].map(PathBuf::from);
        let source =
            format!("# Build\n\n[home]({REPOSITORY}wiki) [missing]({REPOSITORY}wiki/Guide#gone)");
        let documents = BTreeMap::from([(
            files[0].clone(),
            Document::parse(&files[0], &source, &mut problems),
        )]);
        let guide = format!(
            "[code]({REPOSITORY}blob/main/crates/a/src/lib.rs#L2) [tree]({REPOSITORY}tree/main/crates) [build]({REPOSITORY}blob/main/README.md#build) [missing]({REPOSITORY}blob/main/missing.rs)"
        );
        let pages = BTreeMap::from([
            (
                "Home".to_owned(),
                Document::parse(Path::new("Home.md"), "[Guide](Guide)", &mut problems),
            ),
            (
                "_Sidebar".to_owned(),
                Document::parse(Path::new("_Sidebar.md"), "[Home](Home)", &mut problems),
            ),
            (
                "Guide".to_owned(),
                Document::parse(Path::new("Guide.md"), &guide, &mut problems),
            ),
        ]);
        check_links(&documents, &files, None, &mut problems);
        assert!(problems.is_empty(), "{problems:?}");
        check_links(&documents, &files, Some(&pages), &mut problems);
        assert_eq!(
            problems,
            [
                format!("README.md:3: broken link to `{REPOSITORY}wiki/Guide#gone`"),
                format!("Guide.md:1: broken link to `{REPOSITORY}blob/main/missing.rs`"),
            ]
        );
    }

    #[test]
    fn a_crate_description_names_only_directories_that_hold_files() {
        let files = ["stores/definitions/replay/a.json", "crates/a/Cargo.toml"].map(PathBuf::from);
        let manifest = "[package]\nname = \"soular-a\"\ndescription = \"Types generated from game-data/ and stores/definitions/, read and/or written in stores/.\"\n";
        let mut problems = Vec::new();
        check_description_paths(
            Path::new("crates/a/Cargo.toml"),
            manifest,
            &files,
            &mut problems,
        );
        assert_eq!(
            problems,
            [
                "crates/a/Cargo.toml:3: the description names game-data/, which holds no file of the repository"
            ]
        );
    }
}
