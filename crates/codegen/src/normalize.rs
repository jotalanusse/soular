use std::collections::{BTreeMap, BTreeSet, HashMap};

use prost::Message;
use prost_types::{DescriptorProto, EnumDescriptorProto, FileDescriptorProto};

use soular_ids::{Sha256, Sha256Hasher};

use crate::{CodegenError, ProtoRenderProblem};

const SELF_REFERENCE: &str = "self";
const CYCLE_REFERENCE: &str = "cycle:";

#[derive(Debug, Clone)]
pub(crate) enum TopLevelType {
    Message(DescriptorProto),
    Enum(EnumDescriptorProto),
}

pub(crate) fn top_level_hashes(
    files: &[FileDescriptorProto],
) -> Result<BTreeMap<String, String>, CodegenError> {
    let types = top_level_types(files)?;
    let mut references_by_type = BTreeMap::new();
    for (type_name, top_level_type) in &types {
        references_by_type.insert(type_name.as_str(), type_references(top_level_type, &types)?);
    }
    let mut hashes = HashMap::new();
    for cycle in reference_cycles(&references_by_type) {
        hash_cycle(&cycle, &types, &mut hashes)?;
    }
    Ok(types
        .keys()
        .map(|type_name| (type_name.clone(), hashes[type_name.as_str()].clone()))
        .collect())
}

pub(crate) fn top_level_types(
    files: &[FileDescriptorProto],
) -> Result<BTreeMap<String, TopLevelType>, CodegenError> {
    let mut types = BTreeMap::new();
    for file in files {
        if !file.package().is_empty() {
            return Err(CodegenError::from(ProtoRenderProblem::InvalidPackage {
                file_name: file.name().to_owned(),
                package: file.package().to_owned(),
            }));
        }
        for message in &file.message_type {
            types.insert(
                message.name().to_owned(),
                TopLevelType::Message(message.clone()),
            );
        }
        for enumeration in &file.enum_type {
            types.insert(
                enumeration.name().to_owned(),
                TopLevelType::Enum(enumeration.clone()),
            );
        }
    }
    Ok(types)
}

pub(crate) fn split_reference<'reference>(
    reference: &'reference str,
    types: &BTreeMap<String, TopLevelType>,
) -> Result<(&'reference str, &'reference str), CodegenError> {
    let full_name = reference.trim_start_matches('.');
    let top_level_name = full_name.split('.').next().unwrap_or_default();
    if !types.contains_key(top_level_name) {
        return Err(CodegenError::from(ProtoRenderProblem::UnknownReference {
            reference: reference.to_owned(),
        }));
    }
    Ok((top_level_name, &full_name[top_level_name.len()..]))
}

pub(crate) fn rewrite_references(
    message: &mut DescriptorProto,
    rewrite: &mut dyn FnMut(&str) -> Result<String, CodegenError>,
) -> Result<(), CodegenError> {
    for field in &mut message.field {
        if let Some(type_name) = field.type_name.as_mut()
            && !type_name.is_empty()
        {
            *type_name = rewrite(type_name)?;
        }
    }
    for nested in &mut message.nested_type {
        rewrite_references(nested, rewrite)?;
    }
    Ok(())
}

fn type_references<'types>(
    top_level_type: &TopLevelType,
    types: &'types BTreeMap<String, TopLevelType>,
) -> Result<BTreeSet<&'types str>, CodegenError> {
    let TopLevelType::Message(message) = top_level_type else {
        return Ok(BTreeSet::new());
    };
    let mut references = Vec::new();
    collect_references(message, &mut references);
    references
        .iter()
        .map(|reference| {
            let (top_level_name, _) = split_reference(reference, types)?;
            types
                .get_key_value(top_level_name)
                .map(|(name, _)| name.as_str())
                .ok_or_else(|| {
                    CodegenError::from(ProtoRenderProblem::UnknownReference {
                        reference: reference.clone(),
                    })
                })
        })
        .collect()
}

fn reference_cycles<'types>(
    references_by_type: &BTreeMap<&'types str, BTreeSet<&'types str>>,
) -> Vec<Vec<&'types str>> {
    struct Search<'graph, 'types> {
        references_by_type: &'graph BTreeMap<&'types str, BTreeSet<&'types str>>,
        next_index: usize,
        indexes: HashMap<&'types str, usize>,
        lowest_reachable: HashMap<&'types str, usize>,
        stack: Vec<&'types str>,
        on_stack: BTreeSet<&'types str>,
        components: Vec<Vec<&'types str>>,
    }

    impl<'types> Search<'_, 'types> {
        fn visit(&mut self, type_name: &'types str) {
            self.indexes.insert(type_name, self.next_index);
            self.lowest_reachable.insert(type_name, self.next_index);
            self.next_index += 1;
            self.stack.push(type_name);
            self.on_stack.insert(type_name);
            let references = self.references_by_type.get(type_name).into_iter().flatten();
            for &referenced in references {
                if !self.indexes.contains_key(referenced) {
                    self.visit(referenced);
                    let lowest =
                        self.lowest_reachable[type_name].min(self.lowest_reachable[referenced]);
                    self.lowest_reachable.insert(type_name, lowest);
                } else if self.on_stack.contains(referenced) {
                    let lowest = self.lowest_reachable[type_name].min(self.indexes[referenced]);
                    self.lowest_reachable.insert(type_name, lowest);
                }
            }
            if self.lowest_reachable[type_name] == self.indexes[type_name] {
                let mut component = Vec::new();
                while let Some(member) = self.stack.pop() {
                    self.on_stack.remove(member);
                    component.push(member);
                    if member == type_name {
                        break;
                    }
                }
                component.sort_unstable();
                self.components.push(component);
            }
        }
    }

    let mut search = Search {
        references_by_type,
        next_index: 0,
        indexes: HashMap::new(),
        lowest_reachable: HashMap::new(),
        stack: Vec::new(),
        on_stack: BTreeSet::new(),
        components: Vec::new(),
    };
    for &type_name in references_by_type.keys() {
        if !search.indexes.contains_key(type_name) {
            search.visit(type_name);
        }
    }
    search.components
}

fn hash_cycle<'types>(
    cycle: &[&'types str],
    types: &BTreeMap<String, TopLevelType>,
    hashes: &mut HashMap<&'types str, String>,
) -> Result<(), CodegenError> {
    let mut hashed_bytes_by_member = Vec::with_capacity(cycle.len());
    for &type_name in cycle {
        let hashed_bytes = match &types[type_name] {
            TopLevelType::Enum(enumeration) => {
                [b"E".as_slice(), &enumeration.encode_to_vec()].concat()
            }
            TopLevelType::Message(message) => {
                let mut resolved = message.clone();
                rewrite_references(&mut resolved, &mut |reference| {
                    let (top_level_name, rest) = split_reference(reference, types)?;
                    let referenced_hash = if top_level_name == type_name {
                        SELF_REFERENCE.to_owned()
                    } else if cycle.contains(&top_level_name) {
                        format!("{CYCLE_REFERENCE}{top_level_name}")
                    } else {
                        hashes[top_level_name].clone()
                    };
                    Ok(format!("{top_level_name}#{referenced_hash}{rest}"))
                })?;
                [b"M".as_slice(), &resolved.encode_to_vec()].concat()
            }
        };
        hashed_bytes_by_member.push(hashed_bytes);
    }
    if let ([type_name], [hashed_bytes]) = (cycle, hashed_bytes_by_member.as_slice()) {
        hashes.insert(type_name, Sha256::from_content(hashed_bytes).to_string());
        return Ok(());
    }
    let mut cycle_hasher = Sha256Hasher::default();
    for (type_name, hashed_bytes) in cycle.iter().zip(&hashed_bytes_by_member) {
        cycle_hasher.update(type_name.as_bytes());
        cycle_hasher.update(hashed_bytes);
    }
    let cycle_hash = cycle_hasher.into_sha256();
    for &type_name in cycle {
        let member_hash = Sha256::from_content(format!("{cycle_hash}{type_name}").as_bytes());
        hashes.insert(type_name, member_hash.to_string());
    }
    Ok(())
}

fn collect_references(message: &DescriptorProto, references: &mut Vec<String>) {
    for field in &message.field {
        if let Some(type_name) = &field.type_name
            && !type_name.is_empty()
        {
            references.push(type_name.clone());
        }
    }
    for nested in &message.nested_type {
        collect_references(nested, references);
    }
}

#[cfg(test)]
mod tests {
    use soular_definitions::normalize;
    use soular_test_support::{TemporaryDirectory, TestResult};

    use super::*;
    use crate::compile_set;

    const HEADER: &str = "syntax = \"proto2\";\n\n";

    fn proto_set(name: &str, demo_proto: &str) -> Result<TemporaryDirectory, std::io::Error> {
        let directory = TemporaryDirectory::new(&format!("codegen-{name}"))?;
        std::fs::write(
            directory.path().join("demo.proto"),
            format!("{HEADER}{demo_proto}"),
        )?;
        Ok(directory)
    }

    fn normalized(
        directory: &TemporaryDirectory,
    ) -> Result<Vec<FileDescriptorProto>, protox::Error> {
        Ok(normalize(&compile_set(directory.path())?))
    }

    #[test]
    fn a_changed_type_changes_the_hash_of_every_type_that_contains_it() -> TestResult {
        let before = proto_set(
            "before",
            "message CMsgVector { optional float x = 1; }\nmessage CMsgKill { optional CMsgVector origin = 1; }\nmessage CMsgChat { optional string text = 1; }\n",
        )?;
        let after = proto_set(
            "after",
            "message CMsgVector { optional float x = 1; optional float y = 2; }\nmessage CMsgKill { optional CMsgVector origin = 1; }\nmessage CMsgChat { optional string text = 1; }\n",
        )?;
        let before_hashes = top_level_hashes(&normalized(&before)?)?;
        let after_hashes = top_level_hashes(&normalized(&after)?)?;
        assert_ne!(before_hashes["CMsgVector"], after_hashes["CMsgVector"]);
        assert_ne!(before_hashes["CMsgKill"], after_hashes["CMsgKill"]);
        assert_eq!(before_hashes["CMsgChat"], after_hashes["CMsgChat"]);
        Ok(())
    }

    #[test]
    fn a_changed_type_changes_the_hash_of_every_type_in_its_cycle() -> TestResult {
        let before = proto_set(
            "cycle-before",
            "message CMsgA { optional CMsgB b = 1; }\nmessage CMsgB { optional CMsgA a = 1; }\nmessage CMsgC { optional CMsgB b = 1; }\n",
        )?;
        let a_changed = proto_set(
            "cycle-a-changed",
            "message CMsgA { optional CMsgB b = 1; optional int32 x = 2; }\nmessage CMsgB { optional CMsgA a = 1; }\nmessage CMsgC { optional CMsgB b = 1; }\n",
        )?;
        let b_changed = proto_set(
            "cycle-b-changed",
            "message CMsgA { optional CMsgB b = 1; }\nmessage CMsgB { optional CMsgA a = 1; optional int32 x = 2; }\nmessage CMsgC { optional CMsgB b = 1; }\n",
        )?;
        let before_hashes = top_level_hashes(&normalized(&before)?)?;
        for changed in [a_changed, b_changed] {
            let changed_hashes = top_level_hashes(&normalized(&changed)?)?;
            for type_name in ["CMsgA", "CMsgB", "CMsgC"] {
                assert_ne!(
                    before_hashes[type_name], changed_hashes[type_name],
                    "{type_name} after a change in its cycle"
                );
            }
        }
        assert_eq!(before_hashes, top_level_hashes(&normalized(&before)?)?);
        Ok(())
    }
}
