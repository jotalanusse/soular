use std::collections::{BTreeMap, BTreeSet};

use soular_codegen::rust_identifier;
use soular_definitions::Emitter;

use super::names::decimal;
use super::read::{Place, Reads};
use crate::catalog::Catalog;
use crate::collect::narrow;
use crate::error::{GeneratedNumber, SchemasCodegenError};
use crate::model::{Block, FieldName, Nested, Value};

const BLOCK_MODULE: &str = "<P::Class as crate::ViewClass>::Module";
const NESTED_MODULE: &str = "S";

struct Node<'fields, T> {
    fields: Vec<&'fields T>,
    children: BTreeSet<String>,
}

#[derive(Debug, Clone, Copy)]
struct AccessedField<'field> {
    field_name: &'field str,
    value: &'field Value,
}

pub(crate) fn render_shared(
    catalog: &Catalog,
    code: &mut Emitter,
) -> Result<(), SchemasCodegenError> {
    code.line(
        "#[doc(hidden)]
pub mod shared {",
    );
    render_families(catalog, code);
    render_kinds(catalog, code);
    render_numbers(catalog, code);
    for (_, block, name) in catalog.blocks.iter() {
        render_block(catalog, block, name, code)?;
    }
    for (_, nested, name) in catalog.nested.iter() {
        render_nested(catalog, nested, name, code);
    }
    code.line("}");
    Ok(())
}

fn render_families(catalog: &Catalog, code: &mut Emitter) {
    code.line("pub mod family {");
    for (name, index) in catalog.family_indices() {
        let index = decimal(index);
        code.line(format_args!(
            "#[derive(Debug, Clone, Copy)]
pub struct {name};
impl crate::Family for {name} {{
    const NAME: &'static str = \"{name}\";
    const INDEX: u32 = {index};
}}"
        ));
    }
    code.line("}");
}

fn render_kinds(catalog: &Catalog, code: &mut Emitter) {
    code.line("pub mod kinds {");
    for kind in &catalog.resource_kinds {
        let name = rust_identifier(kind);
        code.line(format_args!(
            "#[derive(Debug, Clone, Copy)]
pub struct {name};"
        ));
    }
    code.line("}");
}

fn render_numbers(catalog: &Catalog, code: &mut Emitter) {
    code.line("pub mod numbers {");
    for (_, number, name) in catalog.numbers.iter() {
        let scalar = number.scalar.rust_name();
        code.line(format_args!(
            "#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct {name}(pub {scalar});"
        ));
    }
    code.line("}");
}

fn nodes<'fields, T>(
    fields: &'fields [T],
    name_of: impl Fn(&T) -> &FieldName,
) -> BTreeMap<Option<String>, Node<'fields, T>> {
    let mut nodes: BTreeMap<Option<String>, Node<'fields, T>> = BTreeMap::new();
    let empty = || Node {
        fields: Vec::new(),
        children: BTreeSet::new(),
    };
    nodes.entry(None).or_insert_with(empty);
    for field in fields {
        let send_node = name_of(field).send_node.clone();
        if let Some(path) = &send_node {
            let parts: Vec<&str> = path.split('.').collect();
            for part_count in 1..=parts.len() {
                let parent = (part_count > 1).then(|| parts[..part_count - 1].join("."));
                let child = parts[..part_count].join(".");
                nodes
                    .entry(parent)
                    .or_insert_with(empty)
                    .children
                    .insert(child.clone());
                nodes.entry(Some(child)).or_insert_with(empty);
            }
        }
        nodes
            .entry(send_node)
            .or_insert_with(empty)
            .fields
            .push(field);
    }
    nodes
}

fn node_type_name(view_name: &str, path: &str) -> String {
    format!("{view_name}__{}", path.replace('.', "__"))
}

fn leaf_name(path: &str) -> &str {
    path.rsplit('.').next().unwrap_or(path)
}

fn render_block(
    catalog: &Catalog,
    block: &Block,
    name: &str,
    code: &mut Emitter,
) -> Result<(), SchemasCodegenError> {
    let reads = Reads {
        catalog,
        schema: BLOCK_MODULE,
    };
    let field_count = decimal(narrow(
        block.fields.len(),
        GeneratedNumber::BlockFieldCount,
    )?);
    render_block_type(&field_count, name, code);
    let columns: BTreeMap<&FieldName, u32> = block
        .fields
        .iter()
        .zip(0..)
        .map(|(field, column)| (&field.name, column))
        .collect();
    let nodes = nodes(&block.fields, |field| &field.name);
    for (path, node) in &nodes {
        let (type_name, parent) = match path {
            None => (name.to_owned(), "self.parent"),
            Some(path) => {
                let type_name = node_type_name(name, path);
                code.line(format_args!(
                    "#[derive(Debug, Clone, Copy)]
pub struct {type_name}<P> {{
    block: {name}<P>,
}}"
                ));
                (type_name, "self.block.parent")
            }
        };
        let block_expression = if path.is_some() {
            "self.block"
        } else {
            "*self"
        };
        code.line(format_args!(
            "impl<'e, P: crate::Level<'e>> {type_name}<P> {{"
        ));
        if path.is_none() {
            code.line(
                "    /// The view of an entity of the class; `None` when it is of another class or
    /// schema, or its fields are not decoded.
    #[inline]
    pub fn from_entity(entity: soular_entities::EntityView<'e>) -> Option<Self> {
        <Self as crate::Level<'e>>::build(entity)
    }",
            );
        }
        for child in &node.children {
            let child_type = node_type_name(name, child);
            let leaf = leaf_name(child);
            let method = rust_identifier(leaf);
            code.line(format_args!(
                "    #[inline]
    pub fn {method}(&self) -> {child_type}<P> {{
        {child_type} {{ block: {block_expression} }}
    }}"
            ));
        }
        for field in &node.fields {
            let column = column_expression(columns[&field.name]);
            render_accessor(
                &reads,
                AccessedField {
                    field_name: &field.name.name,
                    value: &field.value,
                },
                &[
                    &format!(
                        "let location = const {{ crate::location(crate::TABLES, <P::Class as crate::ViewClass>::ROW, {column}) }};"
                    ),
                    &format!("let cursor = crate::Level::root(&{parent}).cursor();"),
                ],
                "cursor",
                &Place::Row,
                code,
            );
        }
        code.line("}");
    }
    Ok(())
}

fn render_block_type(field_count: &str, name: &str, code: &mut Emitter) {
    code.line(format_args!(
        "#[derive(Debug, Clone, Copy)]
pub struct {name}<P> {{
    parent: P,
}}
impl<'e, P: crate::Level<'e>> crate::Level<'e> for {name}<P> {{
    type Class = P::Class;
    const END: u32 = P::END + {field_count};
    #[inline]
    fn root(&self) -> crate::Root<'e, P::Class> {{
        crate::Level::root(&self.parent)
    }}
    #[inline]
    fn build(entity: soular_entities::EntityView<'e>) -> Option<Self> {{
        Some(Self {{ parent: P::build(entity)? }})
    }}
}}
impl<P> core::ops::Deref for {name}<P> {{
    type Target = P;
    #[inline]
    fn deref(&self) -> &P {{
        &self.parent
    }}
}}"
    ));
}

fn render_nested(catalog: &Catalog, nested: &Nested, name: &str, code: &mut Emitter) {
    let reads = Reads {
        catalog,
        schema: NESTED_MODULE,
    };
    if nested.fields.is_empty() {
        code.line(format_args!(
            "#[derive(Debug, Clone, Copy)]
pub struct {name}<'e, S> {{
    marker: core::marker::PhantomData<(&'e (), S)>,
}}
impl<'e, S: crate::ViewSetModule> {name}<'e, S> {{
    #[doc(hidden)]
    #[inline]
    pub fn at(_cursor: soular_entities::ValueCursor<'e>) -> Self {{
        Self {{ marker: core::marker::PhantomData }}
    }}
}}"
        ));
        return;
    }
    let nodes = nodes(&nested.fields, |field| &field.name);
    for (path, node) in &nodes {
        let type_name = match path {
            None => name.to_owned(),
            Some(path) => node_type_name(name, path),
        };
        code.line(format_args!(
            "#[derive(Debug, Clone, Copy)]
pub struct {type_name}<'e, S> {{
    cursor: soular_entities::ValueCursor<'e>,
    schema: core::marker::PhantomData<S>,
}}"
        ));
        let mut body = Emitter::default();
        if path.is_none() {
            body.line(
                "    #[doc(hidden)]
    #[inline]
    pub fn at(cursor: soular_entities::ValueCursor<'e>) -> Self {
        Self { cursor, schema: core::marker::PhantomData }
    }",
            );
        }
        for child in &node.children {
            let child_type = node_type_name(name, child);
            let leaf = leaf_name(child);
            let method = rust_identifier(leaf);
            body.line(format_args!(
                "    #[inline]
    pub fn {method}(&self) -> {child_type}<'e, S> {{
        {child_type} {{ cursor: self.cursor, schema: core::marker::PhantomData }}
    }}"
            ));
        }
        for field in &node.fields {
            render_accessor(
                &reads,
                AccessedField {
                    field_name: &field.name.name,
                    value: &field.value,
                },
                &[],
                "self.cursor",
                &Place::Literal(&field.location),
                &mut body,
            );
        }
        let borrows_entity = path.is_none()
            || !node.children.is_empty()
            || node.fields.iter().any(|field| field.value.borrows_entity());
        let (generics, lifetime) = if borrows_entity {
            ("<'e, S: crate::ViewSetModule>", "'e")
        } else {
            ("<S: crate::ViewSetModule>", "'_")
        };
        code.line(format_args!("impl{generics} {type_name}<{lifetime}, S> {{"));
        code.text(body.as_str());
        code.line("}");
    }
}

fn column_expression(column: u32) -> String {
    if column == 0 {
        "P::END".to_owned()
    } else {
        format!("P::END + {}", decimal(column))
    }
}

fn render_accessor(
    reads: &Reads<'_>,
    field: AccessedField<'_>,
    preamble: &[&str],
    cursor: &str,
    place: &Place<'_>,
    code: &mut Emitter,
) {
    let AccessedField { field_name, value } = field;
    let method = rust_identifier(field_name);
    let rust_type = reads.rust_type(value);
    code.line(format_args!(
        "    #[inline]
    pub fn {method}(&self) -> {rust_type} {{"
    ));
    for line in preamble {
        code.line(format_args!("        {line}"));
    }
    let expression = reads.expression(value, cursor, place);
    code.line(format_args!(
        "        {expression}
    }}"
    ));
}
