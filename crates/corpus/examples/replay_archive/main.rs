mod storage;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;
use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

use soular_corpus::{Corpus, CorpusDemo, DemoStatus};
use soular_ids::MatchId;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Parser)]
#[command(about = "Compress and verify demos in Soular's corpus manifest")]
struct Arguments {
    #[command(subcommand)]
    action: Action,
}

#[derive(Subcommand)]
enum Action {
    #[command(
        about = "Write one verified Zstandard 22 archive per demo without replacing any files"
    )]
    Pack {
        #[arg(help = "Destination directory")]
        directory: PathBuf,
        #[command(flatten)]
        selection: Selection,
    },
    #[command(about = "Restore one verified demo without replacing any files")]
    Restore {
        #[arg(help = "Archive named <match-id>.dem.zst")]
        archive: PathBuf,
        #[arg(help = "Destination directory")]
        directory: PathBuf,
    },
}

#[derive(Args)]
#[group(required = true, multiple = false)]
struct Selection {
    #[arg(long, value_delimiter = ',', help = "Comma-separated match IDs")]
    match_ids: Vec<u64>,
    #[arg(
        long = "all",
        help = "Process every demo in the manifest, one at a time"
    )]
    is_all: bool,
}

impl Selection {
    fn demos(&self, corpus: &Corpus) -> Result<Vec<CorpusDemo>> {
        let mut requested = BTreeSet::new();
        for &id in &self.match_ids {
            if !requested.insert(MatchId(id)) {
                return Err(format!("Duplicate match ID {id}").into());
            }
        }
        let demos =
            corpus.demos_matching(|entry| self.is_all || requested.contains(&entry.match_id))?;
        for demo in &demos {
            if demo.status != DemoStatus::Present {
                return Err(format!("{} is {}", demo.path.display(), demo.status).into());
            }
            requested.remove(&demo.manifest_entry.match_id);
        }
        if let Some(id) = requested.first() {
            return Err(format!("Match {id} is missing from the manifest").into());
        }
        Ok(demos)
    }
}

fn main() -> Result<()> {
    let arguments = Arguments::parse();
    let corpus = Corpus::open_workspace()?;
    match arguments.action {
        Action::Pack {
            directory,
            selection,
        } => {
            for demo in selection.demos(&corpus)? {
                storage::pack(&demo, &directory)?;
            }
        }
        Action::Restore { archive, directory } => {
            storage::restore(&archive, &directory, &corpus.manifest().demos)?;
        }
    }
    Ok(())
}
