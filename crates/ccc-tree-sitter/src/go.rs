//! Go syntax extraction (Step 5 T2).

use crate::{header_hash, text, ExtractedFile, ExtractedReference, ExtractedSymbol};
use ccc_domain::{RelationshipType, SymbolKind};
use tree_sitter::Node;

pub(crate) fn walk_go(
    source: &[u8],
    node: Node,
    module_path: &str,
    enclosing: Option<String>,
    out: &mut ExtractedFile,
) {
    let kind = node.kind();

    match kind {
        "function_declaration" => {
            if let Some(name_node) = node.child_by_field_name("name") {
                let name = text(source, name_node).to_string();
                let qualified = format!("{module_path}::{name}");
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
        "method_declaration" => {
            if let Some(name_node) = node.child_by_field_name("name") {
                let name = text(source, name_node).to_string();
                let recv_type = node
                    .child_by_field_name("receiver")
                    .and_then(|r| extract_receiver_type(source, r));
                let qualified = match recv_type {
                    Some(ty) => format!("{module_path}::{ty}::{name}"),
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
        "type_spec" => {
            if let Some(name_node) = node.child_by_field_name("name") {
                let name = text(source, name_node).to_string();
                let qualified = format!("{module_path}::{name}");
                let sym_kind = match node.child_by_field_name("type").map(|t| t.kind()) {
                    Some("struct_type") => SymbolKind::Struct,
                    Some("interface_type") => SymbolKind::Trait,
                    _ => SymbolKind::TypeAlias,
                };
                out.symbols.push(ExtractedSymbol {
                    name,
                    qualified_name: qualified,
                    kind: sym_kind,
                    start_line: node.start_position().row as u32 + 1,
                    start_column: node.start_position().column as u32,
                    end_line: node.end_position().row as u32 + 1,
                    end_column: node.end_position().column as u32,
                    signature_hash: header_hash(source, node),
                });
                return;
            }
        }
        "const_spec" => {
            if let Some(name_node) = node.child_by_field_name("name") {
                let name = text(source, name_node).to_string();
                let qualified = format!("{module_path}::{name}");
                out.symbols.push(ExtractedSymbol {
                    name,
                    qualified_name: qualified,
                    kind: SymbolKind::Const,
                    start_line: node.start_position().row as u32 + 1,
                    start_column: node.start_position().column as u32,
                    end_line: node.end_position().row as u32 + 1,
                    end_column: node.end_position().column as u32,
                    signature_hash: header_hash(source, node),
                });
                return;
            }
        }
        "import_spec" => {
            if let Some(path_node) = node.child_by_field_name("path") {
                let target = text(source, path_node).trim_matches('"').to_string();
                if !target.is_empty() {
                    out.references.push(ExtractedReference {
                        relationship: RelationshipType::Imports,
                        target_name: target,
                        from_qualified: enclosing.clone(),
                        start_line: path_node.start_position().row as u32 + 1,
                        start_column: path_node.start_position().column as u32,
                        end_line: path_node.end_position().row as u32 + 1,
                        end_column: path_node.end_position().column as u32,
                    });
                }
            }
            return;
        }
        "call_expression" => {
            if let Some(func) = node.child_by_field_name("function") {
                let target = match func.kind() {
                    "identifier" => text(source, func).to_string(),
                    "selector_expression" => func
                        .child_by_field_name("field")
                        .map(|f| text(source, f).to_string())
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
        walk_go(source, child, module_path, enclosing.clone(), out);
    }
}

fn extract_receiver_type(source: &[u8], param_list: Node) -> Option<String> {
    let mut stack = vec![param_list];
    while let Some(n) = stack.pop() {
        if n.kind() == "type_identifier" {
            let s = text(source, n).to_string();
            if !s.is_empty() {
                return Some(s);
            }
        }
        let mut c = n.walk();
        for child in n.children(&mut c) {
            stack.push(child);
        }
    }
    None
}
