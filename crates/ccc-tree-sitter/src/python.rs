//! Python syntax extraction (Step 5 T2).

use crate::{header_hash, text, ExtractedFile, ExtractedReference, ExtractedSymbol};
use ccc_domain::{RelationshipType, SymbolKind};
use tree_sitter::Node;

pub(crate) fn walk_python(
    source: &[u8],
    node: Node,
    module_path: &str,
    enclosing: Option<String>,
    out: &mut ExtractedFile,
) {
    let kind = node.kind();

    match kind {
        "function_definition" => {
            if let Some(name_node) = node.child_by_field_name("name") {
                let name = text(source, name_node).to_string();
                let qualified = match &enclosing {
                    Some(e) => format!("{e}::{name}"),
                    None => format!("{module_path}::{name}"),
                };
                out.symbols.push(ExtractedSymbol {
                    name,
                    qualified_name: qualified.clone(),
                    kind: SymbolKind::Function,
                    start_line: node.start_position().row as u32 + 1,
                    start_column: node.start_position().column as u32,
                    end_line: node.end_position().row as u32 + 1,
                    end_column: node.end_position().column as u32,
                    signature_hash: header_hash(source, node),
                });
                walk_children(source, node, module_path, Some(qualified), out);
                return;
            }
        }
        "class_definition" => {
            if let Some(name_node) = node.child_by_field_name("name") {
                let name = text(source, name_node).to_string();
                let qualified = match &enclosing {
                    Some(e) => format!("{e}::{name}"),
                    None => format!("{module_path}::{name}"),
                };
                out.symbols.push(ExtractedSymbol {
                    name,
                    qualified_name: qualified.clone(),
                    kind: SymbolKind::Struct,
                    start_line: node.start_position().row as u32 + 1,
                    start_column: node.start_position().column as u32,
                    end_line: node.end_position().row as u32 + 1,
                    end_column: node.end_position().column as u32,
                    signature_hash: header_hash(source, node),
                });
                if let Some(supers) = node.child_by_field_name("superclasses") {
                    let mut sc = supers.walk();
                    for base in supers.children(&mut sc) {
                        if matches!(base.kind(), "identifier" | "attribute") {
                            let target = text(source, base).to_string();
                            if !target.is_empty() {
                                out.references.push(ExtractedReference {
                                    relationship: RelationshipType::Implements,
                                    target_name: target,
                                    from_qualified: Some(qualified.clone()),
                                    start_line: base.start_position().row as u32 + 1,
                                    start_column: base.start_position().column as u32,
                                    end_line: base.end_position().row as u32 + 1,
                                    end_column: base.end_position().column as u32,
                                });
                            }
                        }
                    }
                }
                walk_children(source, node, module_path, Some(qualified), out);
                return;
            }
        }
        "import_statement" => {
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                if matches!(child.kind(), "dotted_name" | "aliased_import") {
                    let target = child
                        .child_by_field_name("name")
                        .map(|n| text(source, n).to_string())
                        .unwrap_or_else(|| text(source, child).to_string());
                    if !target.is_empty() {
                        out.references.push(ExtractedReference {
                            relationship: RelationshipType::Imports,
                            target_name: target,
                            from_qualified: enclosing.clone(),
                            start_line: child.start_position().row as u32 + 1,
                            start_column: child.start_position().column as u32,
                            end_line: child.end_position().row as u32 + 1,
                            end_column: child.end_position().column as u32,
                        });
                    }
                }
            }
            return;
        }
        "import_from_statement" => {
            if let Some(module_node) = node.child_by_field_name("module_name") {
                let target = text(source, module_node).to_string();
                if !target.is_empty() {
                    out.references.push(ExtractedReference {
                        relationship: RelationshipType::Imports,
                        target_name: target,
                        from_qualified: enclosing.clone(),
                        start_line: module_node.start_position().row as u32 + 1,
                        start_column: module_node.start_position().column as u32,
                        end_line: module_node.end_position().row as u32 + 1,
                        end_column: module_node.end_position().column as u32,
                    });
                }
            }
            return;
        }
        "call" => {
            if let Some(func) = node.child_by_field_name("function") {
                let target = match func.kind() {
                    "identifier" => text(source, func).to_string(),
                    "attribute" => func
                        .child_by_field_name("attribute")
                        .map(|a| text(source, a).to_string())
                        .unwrap_or_else(|| text(source, func).to_string()),
                    _ => String::new(),
                };
                if !target.is_empty() {
                    out.references.push(ExtractedReference {
                        relationship: RelationshipType::Calls,
                        target_name: target,
                        from_qualified: enclosing.clone(),
                        start_line: func.start_position().row as u32 + 1,
                        start_column: func.start_position().column as u32,
                        end_line: func.end_position().row as u32 + 1,
                        end_column: func.end_position().column as u32,
                    });
                }
            }
        }
        _ => {}
    }

    walk_children(source, node, module_path, enclosing, out);
}

fn walk_children(
    source: &[u8],
    node: Node,
    module_path: &str,
    enclosing: Option<String>,
    out: &mut ExtractedFile,
) {
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk_python(source, child, module_path, enclosing.clone(), out);
    }
}
