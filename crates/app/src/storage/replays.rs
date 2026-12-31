use std::path::Path;
use std::sync::atomic::AtomicBool;

use gpui_kit::AsyncApp;

use super::request;
use crate::database::{
    Result,
    replays::{self, Recording},
};
use crate::library::model::ReplayFile;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReplayAction {
    Play,
    Reveal,
}

impl Recording {
    pub(crate) fn is_present(&self) -> bool {
        self.current_file().is_some()
    }

    fn current_file(&self) -> Option<ReplayFile> {
        self.candidate()
            .filter(|file| file.modified_ns == self.modified_ns)
    }

    pub(super) fn candidate(&self) -> Option<ReplayFile> {
        let path = Path::new(&self.path);
        if !path.is_absolute()
            || !soular_replay_file::is_replay(path)
            || path.canonicalize().ok()? != path
        {
            return None;
        }
        let file = ReplayFile::read(path.to_owned())?;
        (file.path_key == self.path_key && file.size_bytes == self.size_bytes).then_some(file)
    }

    fn verified(&self) -> Option<ReplayFile> {
        let file = self
            .current_file()?
            .hashed(&AtomicBool::new(false))
            .ok()??;
        (file.sha256?.as_slice() == self.sha256).then_some(file)
    }
}

pub(crate) async fn verified(
    cx: &AsyncApp,
    file: Recording,
    action: ReplayAction,
) -> Result<Option<ReplayFile>> {
    let selected = cx
        .update(|cx| {
            request(cx, "verify_replay", move |db, profile| {
                Ok(replays::is_current(&mut db.connection, profile, &file)?.then_some(file))
            })
        })
        .await?;
    let Some(file) = selected else {
        return Ok(None);
    };
    Ok(cx
        .background_executor()
        .spawn(async move {
            match action {
                ReplayAction::Play => file.verified(),
                ReplayAction::Reveal => file.current_file(),
            }
        })
        .await)
}
