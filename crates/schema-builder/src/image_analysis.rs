use std::collections::BTreeMap;
use std::sync::Arc;

use iced_x86::Instruction;

use crate::code::CodeIndex;
use crate::image::{LibraryImage, Rva};

pub(crate) struct ImageAnalysis<'image> {
    pub(crate) image: &'image LibraryImage,
    pub(crate) code: CodeIndex,
    instructions: BTreeMap<Rva, Option<Arc<[Instruction]>>>,
}

impl<'image> ImageAnalysis<'image> {
    pub(crate) fn new(image: &'image LibraryImage) -> Self {
        Self {
            image,
            code: CodeIndex::build(image),
            instructions: BTreeMap::new(),
        }
    }

    pub(crate) fn instructions(&mut self, function: Rva) -> Option<Arc<[Instruction]>> {
        self.instructions
            .entry(function)
            .or_insert_with(|| self.code.instructions(self.image, function).map(Arc::from))
            .clone()
    }
}
