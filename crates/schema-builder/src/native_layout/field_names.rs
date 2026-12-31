use std::collections::BTreeSet;

use iced_x86::{Code, Instruction, Mnemonic, OpKind, Register};
use serde::Deserialize;
use soular_ids::Sha256;

use crate::code::CodeIndex;
use crate::error::{Anchor, SchemaBuilderError};
use crate::image::{LibraryImage, Rva};
use crate::source_family::fingerprint;

const SOURCE: &str = include_str!("../../data/network-field-name-source-family.json");
const BUILDER_DIAGNOSTIC: &str =
    "MNetworkVarTypeOverride is referring to an unknown class name %s in class %s\n";
const STRING_COMPARE_LIBRARY: &str = "tier0.dll";
const STRING_COMPARE_FUNCTION: &str = "V_stricmp_fast";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetworkFieldNames {
    pub network_name_offset_bytes: usize,
    pub builder: Rva,
    pub getter: Rva,
    pub alias_read: Rva,
    pub alias_lookup: Rva,
    pub name_compare: Rva,
}

impl NetworkFieldNames {
    pub fn find(image: &LibraryImage) -> Result<Self, SchemaBuilderError> {
        let family: Family = serde_json::from_str(SOURCE).map_err(|_| not_found(image, 0))?;
        let code = CodeIndex::build(image);
        let compare = image
            .import_slot(STRING_COMPARE_LIBRARY, STRING_COMPARE_FUNCTION)
            .ok_or_else(|| not_found(image, 0))?;
        let mut getters = Vec::new();
        for function in code.functions_referencing(compare) {
            let Some(instructions) = code.instructions(image, function) else {
                continue;
            };
            for profile in &family.getters {
                if profile.shape.accepts(function, &instructions)
                    && let Some(roles) = profile.roles(function, &instructions, compare)
                {
                    getters.push((function, roles));
                }
            }
        }
        let functions: BTreeSet<_> = image
            .find_c_strings(BUILDER_DIAGNOSTIC)
            .into_iter()
            .flat_map(|diagnostic| code.functions_referencing(diagnostic))
            .collect();
        let mut candidates = Vec::new();
        for function in functions {
            let Some(instructions) = code.instructions(image, function) else {
                continue;
            };
            for profile in &family.builders {
                if !profile.shape.accepts(function, &instructions) {
                    continue;
                }
                for (getter, roles) in &getters {
                    if let Some(network_name_offset_bytes) = profile.alias(&instructions, *roles) {
                        candidates.push(Self {
                            network_name_offset_bytes,
                            builder: function,
                            getter: *getter,
                            alias_read: Rva(u32::try_from(
                                instructions[profile.alias_load_index].ip(),
                            )
                            .map_err(|_| not_found(image, 0))?),
                            alias_lookup: roles.alias_read,
                            name_compare: roles.name_compare,
                        });
                    }
                }
            }
        }
        let Some(first) = candidates.first() else {
            return Err(not_found(image, 0));
        };
        if candidates
            .iter()
            .any(|candidate| candidate.network_name_offset_bytes != first.network_name_offset_bytes)
        {
            return Err(SchemaBuilderError::AnchorsDisagree {
                path: image.path().to_path_buf(),
                anchor: Anchor::CodegenFieldNetworkName,
            });
        }
        candidates
            .first()
            .copied()
            .ok_or_else(|| not_found(image, 0))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Family {
    builders: Vec<Builder>,
    getters: Vec<Getter>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Shape {
    #[serde(rename = "source_sha256")]
    _source_sha256: Sha256,
    sha256: Sha256,
    instruction_count: usize,
}

impl Shape {
    fn accepts(&self, function: Rva, instructions: &[Instruction]) -> bool {
        self.instruction_count == instructions.len()
            && fingerprint(function, instructions).ok() == Some(self.sha256)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Builder {
    #[serde(flatten)]
    shape: Shape,
    alias_load_index: usize,
    alias_store_index: usize,
    token_load_index: Option<usize>,
    token_store_index: Option<usize>,
    name_load_index: Option<usize>,
    name_store_index: Option<usize>,
}

impl Builder {
    fn alias(&self, instructions: &[Instruction], getter: GetterRoles) -> Option<usize> {
        let source = instructions.get(self.alias_load_index)?;
        let target = instructions.get(self.alias_store_index)?;
        if !pointer_load(source)
            || target.code() != Code::Mov_rm64_r64
            || target.op0_kind() != OpKind::Memory
            || source.op0_register() != target.op1_register()
            || target.memory_displacement64() != getter.alias_offset_bytes
        {
            return None;
        }
        if let (Some(load), Some(store), Some(token)) = (
            self.token_load_index,
            self.token_store_index,
            getter.token_offset_bytes,
        ) {
            let load = instructions.get(load)?;
            let store = instructions.get(store)?;
            if load.code() != Code::Mov_r32_rm32
                || load.op1_kind() != OpKind::Memory
                || load.memory_base() != source.memory_base()
                || store.code() != Code::Mov_rm32_r32
                || store.op0_kind() != OpKind::Memory
                || store.memory_base() != target.memory_base()
                || store.memory_displacement64() != token
                || load.op0_register() != store.op1_register()
            {
                return None;
            }
        } else if self.token_load_index.is_some() || getter.token_offset_bytes.is_some() {
            return None;
        }
        if let (Some(load), Some(store)) = (self.name_load_index, self.name_store_index) {
            let load = instructions.get(load)?;
            let store = instructions.get(store)?;
            if !pointer_load(load)
                || load.memory_base() != source.memory_base()
                || store.code() != Code::Mov_rm64_r64
                || store.op0_kind() != OpKind::Memory
                || store.memory_base() != target.memory_base()
                || store.memory_displacement64() != getter.name_offset_bytes
                || load.op0_register() != store.op1_register()
            {
                return None;
            }
        }
        usize::try_from(source.memory_displacement64()).ok()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Getter {
    #[serde(flatten)]
    shape: Shape,
    alias_load_index: usize,
    name_load_index: usize,
    token_test_index: Option<usize>,
    compare_call_index: usize,
    recursive_call_index: usize,
}

impl Getter {
    fn roles(
        &self,
        function: Rva,
        instructions: &[Instruction],
        compare: Rva,
    ) -> Option<GetterRoles> {
        let alias = instructions.get(self.alias_load_index)?;
        let name = instructions.get(self.name_load_index)?;
        let call = instructions.get(self.compare_call_index)?;
        let recursive = instructions.get(self.recursive_call_index)?;
        if !pointer_load(alias)
            || !pointer_load(name)
            || alias.memory_base() != name.memory_base()
            || call.mnemonic() != Mnemonic::Call
            || !call.is_ip_rel_memory_operand()
            || call.ip_rel_memory_address() != u64::from(compare.0)
            || recursive.mnemonic() != Mnemonic::Call
            || recursive.op0_kind() != OpKind::NearBranch64
            || recursive.near_branch_target() != u64::from(function.0)
        {
            return None;
        }
        let token_offset_bytes = if let Some(index) = self.token_test_index {
            let token = instructions.get(index)?;
            if !(token.mnemonic() == Mnemonic::Cmp
                && token.op0_kind() == OpKind::Memory
                && token.memory_base() == alias.memory_base()
                && token.immediate32() == 0)
            {
                return None;
            }
            Some(token.memory_displacement64())
        } else {
            None
        };
        Some(GetterRoles {
            alias_offset_bytes: alias.memory_displacement64(),
            name_offset_bytes: name.memory_displacement64(),
            token_offset_bytes,
            alias_read: Rva(u32::try_from(alias.ip()).ok()?),
            name_compare: Rva(u32::try_from(call.ip()).ok()?),
        })
    }
}

#[derive(Clone, Copy)]
struct GetterRoles {
    alias_offset_bytes: u64,
    name_offset_bytes: u64,
    token_offset_bytes: Option<u64>,
    alias_read: Rva,
    name_compare: Rva,
}

fn pointer_load(instruction: &Instruction) -> bool {
    instruction.code() == Code::Mov_r64_rm64
        && instruction.op1_kind() == OpKind::Memory
        && instruction.memory_index() == Register::None
        && !instruction.is_ip_rel_memory_operand()
}

fn not_found(image: &LibraryImage, match_count: usize) -> SchemaBuilderError {
    SchemaBuilderError::AnchorNotFound {
        path: image.path().to_path_buf(),
        anchor: Anchor::CodegenFieldNetworkName,
        match_count,
    }
}
